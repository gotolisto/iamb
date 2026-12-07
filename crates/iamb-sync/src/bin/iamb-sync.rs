//! `iamb-sync`: the sync agent the supervisor starts (architecture §3). A thin binary over the
//! library: it connects to the service's endpoint with the role `sync`, reads the account's tokens
//! from the OS keychain (a private file on Linux), and runs the loop of §6.7 with the schedule of
//! §6.6 and §6.8 and the live channel.
//!
//! Configuration: `--data-dir` or `IAMB_DATA_DIR` (the service's data root); the project's URL and
//! public key in `IAMB_PROJECT_URL` and `IAMB_PROJECT_KEY` at run time, or in
//! `<data>/sync/project.json` as `{ "url": …, "public_key": … }`, or built in from the same two
//! variables at build time (release builds). Without a project it exits with status 0, and the
//! supervisor does not start it again.
//!
//! `--lifeline-stdin` (the supervisor passes it): the agent exits when its standard input ends,
//! which happens when the supervisor ends, however it ends.
//!
//! From start-up it serves the account endpoint ([`iamb_sync::account`], §6.4), where the UI host
//! signs in (ADR-0020) and out. Until tokens are there the agent waits, with no network
//! connection; after a sign-out it waits again.
//!
//! The log (standard error) carries message names, counts, durations and codes, never a token or
//! a row's content.

// A background program, like the service: on Windows the supervisor starts it with no console of
// its own, so a release build must not open one (closing it would also end the agent, which the
// supervisor then starts again). Standard error is then not attached; the log writes to it and
// ignores the failure. Standard input stays the supervisor's pipe (`--lifeline-stdin`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iamb_ipc::{Client, EventBody, Role, SyncStatus, native_endpoint};
use iamb_platform::{EndpointKind, EndpointName, PeerPolicy};
use iamb_sync::account::{Account, SESSION_ENDED, Wake};
use iamb_sync::auth::{TokenStore, Tokens, platform_store};
use iamb_sync::device::Device;
use iamb_sync::http::{AuthClient, HttpTransport, Project, Refresh, http_agent, rustls_config};
use iamb_sync::realtime::{Event, LiveChannel};
use iamb_sync::schedule::{Schedule, SplitMix};
use iamb_sync::{Agent, AgentConfig, IpcDevice, RoundError};

fn log(what: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    eprintln!("{secs} iamb-sync: {what}");
}

/// The platform's token store; in a debug build with `IAMB_TOKENS_IN_DATA_DIR` set, the file in
/// the data directory instead, so tests never touch the user's keychain.
fn token_store(dir: &Path) -> std::io::Result<Box<dyn TokenStore>> {
    if cfg!(debug_assertions) && std::env::var_os("IAMB_TOKENS_IN_DATA_DIR").is_some() {
        return Ok(Box::new(iamb_sync::auth::FileStore::in_data_dir(dir)));
    }
    platform_store(dir)
}

/// The exit status of a usage error (`EX_USAGE`): the supervisor does not start it again.
const EXIT_USAGE: i32 = 64;

/// Exits when standard input ends (`--lifeline-stdin`).
fn watch_lifeline() {
    if !std::env::args().any(|a| a == "--lifeline-stdin") {
        return;
    }
    std::thread::spawn(|| {
        let mut sink = [0_u8; 64];
        let mut stdin = std::io::stdin();
        loop {
            match std::io::Read::read(&mut stdin, &mut sink) {
                Ok(0) | Err(_) => {
                    log("the supervisor is gone; exiting");
                    std::process::exit(0);
                }
                Ok(_) => {}
            }
        }
    });
}

fn data_dir() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--data-dir" {
            return args.next().map(PathBuf::from);
        }
    }
    std::env::var_os("IAMB_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn project(dir: &Path) -> Option<Project> {
    if let (Ok(url), Ok(key)) = (
        std::env::var("IAMB_PROJECT_URL"),
        std::env::var("IAMB_PROJECT_KEY"),
    ) {
        return Some(Project {
            url,
            public_key: key,
        });
    }
    let from_file = || {
        let text = std::fs::read_to_string(dir.join("sync").join("project.json")).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        Some(Project {
            url: v.get("url")?.as_str()?.to_owned(),
            public_key: v.get("public_key")?.as_str()?.to_owned(),
        })
    };
    from_file().or_else(|| match (BUILT_IN_URL, BUILT_IN_KEY) {
        (Some(url), Some(key)) if !url.is_empty() && !key.is_empty() => Some(Project {
            url: url.to_owned(),
            public_key: key.to_owned(),
        }),
        _ => None,
    })
}

/// The project built in by a release build (`IAMB_PROJECT_URL` and `IAMB_PROJECT_KEY` at build
/// time). The key is the project's public (publishable) key, meant to ship in clients.
const BUILT_IN_URL: Option<&str> = option_env!("IAMB_PROJECT_URL");
const BUILT_IN_KEY: Option<&str> = option_env!("IAMB_PROJECT_KEY");

fn connect(dir: &Path) -> Option<Client> {
    let name = EndpointName::new(EndpointKind::Service, dir.join("run"));
    Client::connect(
        native_endpoint().as_ref(),
        &name,
        PeerPolicy::for_build(),
        Role::Sync,
        iamb_sync::VERSION,
        Duration::from_secs(5),
    )
    .ok()
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// The live channel in a thread of its own, reporting to the loop, until `stop` is set.
fn live_channel(
    project: Project,
    tokens: Arc<Mutex<Option<Tokens>>>,
    user: String,
    stop: Arc<AtomicBool>,
) -> Receiver<Event> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let Ok(tls) = rustls_config() else {
            return;
        };
        let mut jitter = SplitMix(u64::try_from(now_secs()).unwrap_or(1));
        let mut sched = Schedule::new();
        let start = Instant::now();
        let ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        while !stop.load(Ordering::SeqCst) {
            let token = tokens
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .map(|t| t.access_token.clone());
            let Some(token) = token else {
                std::thread::sleep(Duration::from_secs(5));
                continue;
            };
            #[allow(
                clippy::single_match_else,
                reason = "a loop per connection reads best as a match"
            )]
            match LiveChannel::connect(&project, tls.clone(), &token, &user) {
                Ok(mut ch) => loop {
                    let e = ch.next(Duration::from_secs(1));
                    match e {
                        Event::Idle if stop.load(Ordering::SeqCst) => return,
                        Event::Idle => {}
                        Event::Down | Event::Full => {
                            let full = e == Event::Full;
                            if tx.send(e).is_err() {
                                return;
                            }
                            sched.channel_down(ms(), full, &mut jitter);
                            break;
                        }
                        other => {
                            if tx.send(other).is_err() {
                                return;
                            }
                        }
                    }
                },
                Err(_) => {
                    if tx.send(Event::Down).is_err() {
                        return;
                    }
                    sched.channel_down(ms(), false, &mut jitter);
                }
            }
            let wait = sched.reconnect_at.unwrap_or(0).saturating_sub(ms());
            std::thread::sleep(Duration::from_millis(wait));
        }
    });
    rx
}

fn main() {
    watch_lifeline();
    let Some(dir) = data_dir() else {
        log("no data directory (pass --data-dir or set IAMB_DATA_DIR)");
        std::process::exit(EXIT_USAGE);
    };
    let Some(project) = project(&dir) else {
        log("no project configured; not syncing");
        std::process::exit(0);
    };
    let store: Box<dyn TokenStore> = match token_store(&dir) {
        Ok(s) => s,
        Err(e) => {
            log(&format!("the token store is not available: {}", e.kind()));
            std::process::exit(1);
        }
    };
    let Ok(agent_http) = http_agent() else {
        log("no trusted root certificates");
        std::process::exit(1);
    };
    let tokens: Arc<Mutex<Option<Tokens>>> = Arc::new(Mutex::new(None));
    let (wake_tx, wake_rx) = channel();
    let account = Account::new(
        AuthClient::new(agent_http.clone(), project.clone()),
        store,
        tokens.clone(),
        wake_tx,
        now_secs,
    );
    let name = EndpointName::new(EndpointKind::Sync, dir.join("run"));
    match native_endpoint().bind(&name, PeerPolicy::for_build()) {
        Ok(listener) => {
            let account = Arc::clone(&account);
            std::thread::spawn(move || account.serve(listener.as_ref(), PeerPolicy::for_build()));
        }
        // Another agent serves it: this one has nothing to do.
        Err(e) => {
            log(&format!("the account endpoint is not available: {e}"));
            std::process::exit(1);
        }
    }
    let signed_in = Signed {
        dir: &dir,
        project: &project,
        agent_http: &agent_http,
        tokens: &tokens,
        account: &account,
        wake: &wake_rx,
    };
    loop {
        // Signed out: no network connection until a sign-in (ADR-0020).
        while !account.signed_in() {
            if wake_rx.recv().is_err() {
                return;
            }
        }
        signed_in.run();
    }
}

/// What the signed-in loop works with.
struct Signed<'a> {
    dir: &'a Path,
    project: &'a Project,
    agent_http: &'a ureq::Agent,
    tokens: &'a Arc<Mutex<Option<Tokens>>>,
    account: &'a Arc<Account>,
    wake: &'a Receiver<Wake>,
}

impl Signed<'_> {
    /// Syncs until this computer is signed out.
    #[allow(clippy::too_many_lines, reason = "the signed-in life in one place")]
    fn run(&self) {
        let client = loop {
            if let Some(c) = connect(self.dir) {
                break c;
            }
            if !self.account.signed_in() {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        };
        let auth = AuthClient::new(self.agent_http.clone(), self.project.clone());
        let transport = HttpTransport::new(
            self.agent_http.clone(),
            self.project.clone(),
            self.tokens.clone(),
        );
        let mut agent = Agent::new(
            transport,
            IpcDevice::new(client),
            AgentConfig::default(),
            Box::new(iamb_sync::new_v7),
        );
        let start = Instant::now();
        let ms = || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut sched = Schedule::new();
        let mut jitter = SplitMix(u64::try_from(now_secs()).unwrap_or(7));
        let mut channel: Option<Receiver<Event>> = None;
        let stop = Arc::new(AtomicBool::new(false));
        // The live channel ends with this loop, however it ends.
        let _stop = StopOnDrop(Arc::clone(&stop));
        let mut stopped_until: Option<u64> = None;
        loop {
            // Events: the outbox changed, a poke, the channel's state, the account.
            let wait = sched.next_round(ms()).saturating_sub(ms()).min(1_000);
            if let Ok(Some(EventBody::OutboxChanged { .. })) =
                agent.device.next_event(Some(Duration::from_millis(wait)))
            {
                sched.outbox_changed(ms());
            }
            while let Ok(w) = self.wake.try_recv() {
                match w {
                    Wake::SyncNow => {
                        stopped_until = None;
                        agent.clear_stop();
                        sched.wait(ms(), 0);
                    }
                    Wake::SignedOut => {
                        // The user's word: purge what came from others' folders, keep the
                        // unsent changes (D14).
                        log("signed out");
                        let _ = agent.device.signed_out(true, true);
                        let _ = agent.device.set_status(&SyncStatus {
                            signed_in: false,
                            last_sync: None,
                            error: None,
                        });
                        return;
                    }
                    Wake::SignedIn => {}
                }
            }
            if !self.account.signed_in() {
                return;
            }
            if let Some(rx) = &channel {
                while let Ok(e) = rx.try_recv() {
                    match e {
                        Event::Up => sched.channel_up(ms()),
                        Event::Poke { .. } => sched.poked(ms()),
                        Event::Down => sched.channel_down(ms(), false, &mut jitter),
                        Event::Full => sched.channel_down(ms(), true, &mut jitter),
                        Event::Idle => {}
                    }
                }
            }
            if let Some(until) = stopped_until {
                if ms() < until {
                    continue;
                }
                stopped_until = None;
                agent.clear_stop();
            }
            if sched.next_round(ms()) > ms() {
                continue;
            }
            let began = Instant::now();
            match agent.sync() {
                Ok(r) => {
                    sched.synced(ms());
                    log(&format!(
                        "round: {} pages, {} rows, {} pushed in {} ms",
                        r.pages,
                        r.rows,
                        r.pushed,
                        began.elapsed().as_millis()
                    ));
                    let at = iamb_core::model::Timestamp(now_secs() * 1_000);
                    let _ = agent.device.set_status(&SyncStatus {
                        signed_in: true,
                        last_sync: Some(at),
                        error: None,
                    });
                    self.account.synced(at);
                    if channel.is_none()
                        && let Some(h) = agent.hello_info()
                    {
                        channel = Some(live_channel(
                            self.project.clone(),
                            self.tokens.clone(),
                            h.user.to_string(),
                            Arc::clone(&stop),
                        ));
                    }
                }
                Err(RoundError::Unauthorized) => {
                    let refresh = self
                        .tokens
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                        .map(|t| t.refresh_token.clone());
                    match refresh.map(|r| auth.refresh(&r, now_secs())) {
                        Some(Refresh::Renewed(t)) => {
                            self.account.renewed(t);
                            sched.wait(ms(), 0);
                        }
                        Some(Refresh::Failed(_)) => {
                            self.account.round_failed("network");
                            sched.failed(ms(), &mut jitter);
                        }
                        Some(Refresh::Refused) | None => {
                            // The session ended without Iamb's word: set aside, keep what is
                            // the user's own (§6.1, D14).
                            log("the session ended; signed out");
                            let _ = agent.device.signed_out(false, true);
                            self.account.session_ended(SESSION_ENDED);
                            return;
                        }
                    }
                }
                Err(RoundError::Retry(e)) => {
                    log(&format!("no answer ({}); retrying", short(&e.to_string())));
                    self.account.round_failed("network");
                    sched.failed(ms(), &mut jitter);
                }
                Err(RoundError::RateLimited(wait)) => {
                    self.account.round_failed("rate_limited");
                    sched.wait(ms(), wait);
                }
                Err(RoundError::SignedOut { reason, .. }) => {
                    log(&format!("signed out: {reason}"));
                    self.account.session_ended(SESSION_ENDED);
                    return;
                }
                Err(RoundError::Stopped(s)) => {
                    log(&format!("stopped: {s:?}"));
                    self.account.round_failed("stopped");
                    stopped_until = Some(ms() + 3_600_000);
                }
                Err(e) => {
                    log(&format!("round failed: {}", short(&e.to_string())));
                    self.account.round_failed("failed");
                    sched.failed(ms(), &mut jitter);
                }
            }
        }
    }
}

/// Sets the flag when dropped.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The first words of an error, without anything that could be content.
fn short(s: &str) -> String {
    s.split(':')
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect()
}
