//! Sync for the Android app ([ADR-0036](../../../docs/decisions/0036-android-sync.md)): what the
//! app's `:sync` process loads as `libiamb_sync_ffi.so`. The keyboard's process loads only
//! `iamb-ffi`, which has no network code; this crate is the other half.
//!
//! [`SyncAgent`] signs in with an emailed link that comes back to `com.gotolisto.iamb:/sign-in`
//! (point 7), keeps the tokens through the app's [`TokenVault`] (point 8, Android Keystore), and
//! runs sync rounds against the library through `iamb-sync`'s agent, opening the store for each of
//! the agent's calls (point 3). Kotlin decides when a round runs (point 4): when a push wakes the
//! phone ([`SyncAgent::set_push_token`], point 5), while a screen of the app is open and the live
//! channel says something changed ([`LiveLink`]), after a change on the phone, and every 15 minutes.
//!
//! Nothing here logs a token, a code, a verifier, an address or a snippet.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iamb_sync::account::email_of;
use iamb_sync::auth::{TokenStore, Tokens};
use iamb_sync::http::{AuthClient, HttpTransport, Project, Refresh, http_agent};
use iamb_sync::signin::{self, Pkce, SIGN_IN_WINDOW, SignInError};
use iamb_sync::{Agent, AgentConfig, CallError, Device as _, RoundError, Stop};
use serde_json::json;

mod device;
mod live;
mod play;
mod state;

pub use live::{LiveEvent, LiveLink};
pub use play::PlayClaim;

use device::PhoneDevice;
use state::{PendingSignIn, StateDir};

uniffi::setup_scaffolding!();

/// Where a sign-in link brings the person back: an address only this app opens (RFC 8252 §7.1).
/// The project must allow it as a redirect address.
pub const RETURN_ADDRESS: &str = "com.gotolisto.iamb:/sign-in";

/// How long a call waits for the other process to release the library (as `iamb-ffi`).
pub const LOCK_WAIT: Duration = Duration::from_secs(3);

/// Where the app keeps the account's tokens: encrypted with a key Android Keystore holds (ADR-0036
/// point 8). The tokens cross as one opaque string; the vault never reads it.
#[uniffi::export(with_foreign)]
pub trait TokenVault: Send + Sync {
    /// The string last saved, or nothing (none saved, or it could no longer be decrypted).
    fn load(&self) -> Option<String>;
    /// Replaces the string; false when it could not be written.
    fn save(&self, secret: String) -> bool;
    /// Removes the string; false when it could not be removed.
    fn clear(&self) -> bool;
}

/// What the sync process is set up with.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SyncConfig {
    /// The library's folder (the same one `iamb-ffi` opens).
    pub library_dir: String,
    /// The sync process's own private folder.
    pub state_dir: String,
    /// The project's URL; empty in a build without sync.
    pub project_url: String,
    /// The project's public key; empty in a build without sync.
    pub project_key: String,
    /// The name other devices see ("Pixel 8").
    pub device_name: String,
    /// The app's version.
    pub app_version: String,
}

/// The account as the account screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountStatus {
    /// Whether this build can sync at all.
    pub configured: bool,
    /// Whether an account is signed in.
    pub signed_in: bool,
    /// The signed-in account's address, or the one a link was sent to.
    pub email: Option<String>,
    /// Whether a sign-in waits for its link.
    pub waiting_for_link: bool,
    /// When the last round finished, Unix milliseconds.
    pub last_sync_ms: Option<i64>,
    /// Why the last round did not finish: `network`, `rate_limited`, `session_ended`,
    /// `upgrade_required`, `stopped`, `library` or `failed`.
    pub problem: Option<String>,
}

/// What a round did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct RoundOutcome {
    /// Whether the round wrote to the library (the app reads it again and tells the keyboard).
    pub library_changed: bool,
    /// Local changes sent.
    pub pushed: u32,
}

/// Why a call did not do what it was asked.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum SyncError {
    /// This build has no project to sync with.
    NotConfigured,
    /// An account is signed in already.
    SignedIn,
    /// No account is signed in.
    SignedOut,
    /// Not an email address.
    InvalidEmail,
    /// Too many sign-in emails or calls lately; try again later.
    RateLimited,
    /// The authentication service refused to send a link to this address.
    Refused,
    /// No sign-in waits for a link (none was asked for, or its 15 minutes have passed).
    NoSignIn,
    /// The link had expired or was used already.
    LinkRefused,
    /// The link's code was not accepted (a link from an older request, for one).
    CodeRefused,
    /// The session ended without the person signing out here; they sign in again.
    SessionEnded,
    /// The server does not take this version's protocol; the app needs an update.
    UpgradeRequired,
    /// The server stopped this device from syncing for now (the message says why).
    Stopped(String),
    /// The service could not be reached (the message is a short reason, no content).
    Network(String),
    /// The library could not be opened (busy, or damaged).
    Library(String),
    /// Anything else (a short reason).
    Failed(String),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => f.write_str("sync is not set up in this build"),
            Self::SignedIn => f.write_str("signed in already"),
            Self::SignedOut => f.write_str("not signed in"),
            Self::InvalidEmail => f.write_str("not an email address"),
            Self::RateLimited => f.write_str("too many requests; try again later"),
            Self::Refused => f.write_str("the sign-in email was refused"),
            Self::NoSignIn => f.write_str("no sign-in is waiting for a link"),
            Self::LinkRefused => f.write_str("the link had expired or was used already"),
            Self::CodeRefused => f.write_str("the link was not accepted"),
            Self::SessionEnded => f.write_str("the session ended"),
            Self::UpgradeRequired => f.write_str("the app needs an update to sync"),
            Self::Stopped(m) => write!(f, "stopped: {m}"),
            Self::Network(m) => write!(f, "no answer: {m}"),
            Self::Library(m) => write!(f, "library: {m}"),
            Self::Failed(m) => write!(f, "failed: {m}"),
        }
    }
}

impl From<SignInError> for SyncError {
    fn from(e: SignInError) -> Self {
        match e {
            SignInError::InvalidEmail => Self::InvalidEmail,
            SignInError::RateLimited => Self::RateLimited,
            SignInError::Refused => Self::Refused,
            SignInError::Network(e) => Self::Network(short(&e)),
            SignInError::LinkRefused => Self::LinkRefused,
            SignInError::CodeRefused => Self::CodeRefused,
            SignInError::Cancelled | SignInError::Expired => Self::NoSignIn,
            SignInError::Listener(m) => Self::Failed(m),
        }
    }
}

/// The tokens in the app's vault, as `iamb-sync`'s token store.
struct Vault(Arc<dyn TokenVault>);

impl TokenStore for Vault {
    fn load(&self) -> std::io::Result<Option<Tokens>> {
        // A string that no longer parses is as good as none: the person signs in again.
        Ok(self.0.load().and_then(|s| serde_json::from_str(&s).ok()))
    }

    fn save(&self, tokens: &Tokens) -> std::io::Result<()> {
        let text = serde_json::to_string(tokens).map_err(std::io::Error::other)?;
        if self.0.save(text) {
            Ok(())
        } else {
            Err(std::io::Error::other("the vault refused the tokens"))
        }
    }

    fn clear(&self) -> std::io::Result<()> {
        if self.0.clear() {
            Ok(())
        } else {
            Err(std::io::Error::other(
                "the vault could not remove the tokens",
            ))
        }
    }
}

/// Sign-in, sign-out and sync rounds for the app's sync process. One call runs at a time; a
/// second waits for the first.
#[derive(uniffi::Object)]
pub struct SyncAgent {
    library_dir: PathBuf,
    state: StateDir,
    project: Option<Project>,
    agent_config: AgentConfig,
    vault: Vault,
    busy: Mutex<()>,
}

impl std::fmt::Debug for SyncAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncAgent")
            .field("configured", &self.project.is_some())
            .finish_non_exhaustive()
    }
}

// The generated bindings hand every argument over by value; that is the contract, not a choice.
#[allow(clippy::needless_pass_by_value)]
#[uniffi::export]
impl SyncAgent {
    /// The agent for `config`, keeping tokens in `vault`. Opens nothing yet.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(config: SyncConfig, vault: Arc<dyn TokenVault>) -> Arc<Self> {
        // Tests talk to a server on the loopback address without TLS; the app only to HTTPS.
        let allowed = config.project_url.starts_with("https://")
            || (cfg!(test) && config.project_url.starts_with("http://127.0.0.1:"));
        let project = (allowed && !config.project_key.is_empty()).then(|| Project {
            url: config.project_url.clone(),
            public_key: config.project_key.clone(),
        });
        Arc::new(Self {
            library_dir: PathBuf::from(&config.library_dir),
            state: StateDir::new(PathBuf::from(&config.state_dir)),
            project,
            agent_config: AgentConfig {
                device_name: config.device_name.clone(),
                platform: "android".to_owned(),
                app_version: config.app_version,
                ..AgentConfig::default()
            },
            vault: Vault(vault),
            busy: Mutex::new(()),
        })
    }

    /// The account as it stands.
    pub fn status(&self) -> AccountStatus {
        let tokens = self.vault.load().ok().flatten();
        let pending = self.state.pending(now_ms());
        let round = self.state.last_round();
        AccountStatus {
            configured: self.project.is_some(),
            signed_in: tokens.is_some(),
            email: tokens
                .as_ref()
                .and_then(|t| email_of(&t.access_token))
                .or_else(|| pending.as_ref().map(|p| p.email.clone())),
            waiting_for_link: tokens.is_none() && pending.is_some(),
            last_sync_ms: round.last_sync_ms.filter(|_| tokens.is_some()),
            problem: round.problem.filter(|_| tokens.is_some()),
        }
    }

    /// Emails a sign-in link to `email`. The link comes back to [`RETURN_ADDRESS`], which the app
    /// hands to [`Self::finish_sign_in`]. A new request replaces a waiting one.
    ///
    /// # Errors
    /// [`SyncError::NotConfigured`], [`SyncError::SignedIn`], [`SyncError::InvalidEmail`],
    /// [`SyncError::RateLimited`], [`SyncError::Refused`], [`SyncError::Network`].
    pub fn request_link(&self, email: String) -> Result<AccountStatus, SyncError> {
        let _busy = self.lock();
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        if self.signed_in() {
            return Err(SyncError::SignedIn);
        }
        let auth = AuthClient::new(http()?, project);
        let pkce = signin::request_link(&auth, &email, RETURN_ADDRESS)?;
        let window = i64::try_from(SIGN_IN_WINDOW.as_millis()).unwrap_or(i64::MAX);
        self.state
            .set_pending(Some(&PendingSignIn {
                verifier: pkce.verifier().to_owned(),
                email: email.trim().to_owned(),
                expires_at_ms: now_ms().saturating_add(window),
            }))
            .map_err(|e| SyncError::Failed(e.kind().to_string()))?;
        Ok(self.status())
    }

    /// Finishes the waiting sign-in with the address its link came back to, and keeps the
    /// session's tokens in the vault.
    ///
    /// # Errors
    /// [`SyncError::NoSignIn`], [`SyncError::LinkRefused`], [`SyncError::CodeRefused`],
    /// [`SyncError::Network`], [`SyncError::Failed`] when the vault refused the tokens.
    pub fn finish_sign_in(&self, url: String) -> Result<AccountStatus, SyncError> {
        let _busy = self.lock();
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        let pending = self.state.pending(now_ms()).ok_or(SyncError::NoSignIn)?;
        let code = signin::code_in(&url)?;
        let pkce = Pkce::from_verifier(pending.verifier);
        let auth = AuthClient::new(http()?, project);
        let tokens = auth.exchange_code(&code, pkce.verifier(), now_secs())?;
        self.vault
            .save(&tokens)
            .map_err(|_| SyncError::Failed("the tokens could not be kept".into()))?;
        let _ = self.state.set_pending(None);
        let _ = self.state.clear_last_round();
        Ok(self.status())
    }

    /// Forgets a sign-in that waits for its link.
    pub fn cancel_sign_in(&self) -> AccountStatus {
        let _busy = self.lock();
        let _ = self.state.set_pending(None);
        self.status()
    }

    /// Signs this phone out: ends the session at the service when it answers, forgets the tokens,
    /// and removes from the library what came from other people's folders, keeping the person's
    /// own snippets and their unsent changes (D14).
    ///
    /// # Errors
    /// [`SyncError::Library`] when the library could not be opened to do so; the tokens are
    /// forgotten all the same.
    pub fn sign_out(&self) -> Result<AccountStatus, SyncError> {
        let _busy = self.lock();
        let held = self.vault.load().ok().flatten();
        if let (Some(t), Some(project)) = (held.clone(), self.project.clone()) {
            // No more pushes to this phone. Without an answer the token stays until Firebase
            // reports it unregistered (the app deletes it) or the session's end is swept.
            let _ = self.with_agent(&project, t, |agent| {
                agent.raw_call("set_push_token", json!({ "token": null }))
            });
        }
        let held = self.vault.load().ok().flatten().or(held);
        let _ = self.vault.clear();
        let _ = self.state.clear_last_round();
        let _ = self.state.set_pending(None);
        if let Some(t) = held {
            if let (Some(project), Ok(http)) = (self.project.clone(), http()) {
                // Without an answer the session still ends here; it runs out at the service.
                let _ = AuthClient::new(http, project).sign_out(&t.access_token, "local");
            }
            PhoneDevice::new(self.library_dir.clone())
                .signed_out(true, true)
                .map_err(|e| SyncError::Library(e.0))?;
        }
        Ok(self.status())
    }

    /// Runs one sync round: sends local changes, fetches the others', renewing the access token
    /// once when the server no longer takes it.
    ///
    /// # Errors
    /// [`SyncError::SignedOut`], [`SyncError::SessionEnded`] (the tokens are forgotten), and the
    /// round's failures: [`SyncError::Network`], [`SyncError::RateLimited`],
    /// [`SyncError::UpgradeRequired`], [`SyncError::Stopped`], [`SyncError::Library`],
    /// [`SyncError::Failed`].
    pub fn sync_now(&self) -> Result<RoundOutcome, SyncError> {
        let _busy = self.lock();
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        let tokens = self
            .vault
            .load()
            .ok()
            .flatten()
            .ok_or(SyncError::SignedOut)?;
        let result = self.round(&project, tokens);
        let mut last = self.state.last_round();
        match &result {
            Ok(_) => {
                last.last_sync_ms = Some(now_ms());
                last.problem = None;
            }
            Err(e) => last.problem = Some(problem_code(e).to_owned()),
        }
        if self.signed_in() {
            let _ = self.state.set_last_round(&last);
        }
        result
    }

    /// Registers this phone's Firebase Cloud Messaging token with the service, so that a change
    /// the account can read wakes the phone with an empty message (ADR-0036 point 5); `None`
    /// removes it. The token goes to the service only, never into a log.
    ///
    /// # Errors
    /// [`SyncError::NotConfigured`], [`SyncError::SignedOut`], [`SyncError::SessionEnded`], and
    /// a call's failures: [`SyncError::Network`], [`SyncError::RateLimited`],
    /// [`SyncError::Stopped`] (`invalid`: a token the service does not take), [`SyncError::Failed`].
    pub fn set_push_token(&self, token: Option<String>) -> Result<(), SyncError> {
        let _busy = self.lock();
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        let tokens = self
            .vault
            .load()
            .ok()
            .flatten()
            .ok_or(SyncError::SignedOut)?;
        let token = token.filter(|t| !t.is_empty());
        self.with_agent(&project, tokens, |agent| {
            agent.raw_call("set_push_token", json!({ "token": token }))
        })
        .map(|_| ())
    }

    /// A live link to the account's feed, for while a screen of the app is open: the app calls
    /// [`LiveLink::next`] in a loop on a thread of its own, and runs a round when it says
    /// [`LiveEvent::Up`] or [`LiveEvent::Changed`]. Connects at the first `next`.
    ///
    /// # Errors
    /// [`SyncError::NotConfigured`], [`SyncError::SignedOut`], [`SyncError::Failed`] (no roots
    /// for TLS).
    pub fn live(self: Arc<Self>) -> Result<Arc<LiveLink>, SyncError> {
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        if !self.signed_in() {
            return Err(SyncError::SignedOut);
        }
        Ok(Arc::new(LiveLink::new(self, project)?))
    }
}

impl SyncAgent {
    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn signed_in(&self) -> bool {
        matches!(self.vault.load(), Ok(Some(_)))
    }

    /// A round, and a second one after renewing the access token if the first was refused it.
    fn round(&self, project: &Project, tokens: Tokens) -> Result<RoundOutcome, SyncError> {
        self.with_agent(project, tokens, |agent| {
            agent.sync().map(|r| RoundOutcome {
                library_changed: r.rows > 0 || r.resynced || r.new_epoch,
                pushed: r.pushed,
            })
        })
    }

    /// Runs `call` with an agent over the network and the library, and once more after renewing
    /// the access token if the server no longer took it. A session that ended is set aside (D14).
    fn with_agent<T>(
        &self,
        project: &Project,
        tokens: Tokens,
        mut call: impl FnMut(&mut Agent<HttpTransport, PhoneDevice>) -> Result<T, RoundError>,
    ) -> Result<T, SyncError> {
        let http = http()?;
        let shared = Arc::new(Mutex::new(Some(tokens)));
        for renewed in [false, true] {
            let mut agent = Agent::new(
                HttpTransport::new(http.clone(), project.clone(), Arc::clone(&shared)),
                PhoneDevice::new(self.library_dir.clone()),
                self.agent_config.clone(),
                Box::new(iamb_sync::new_v7),
            );
            match call(&mut agent) {
                Ok(v) => return Ok(v),
                Err(RoundError::Unauthorized) if !renewed => {
                    let refresh = shared
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                        .map(|t| t.refresh_token.clone())
                        .unwrap_or_default();
                    match AuthClient::new(http.clone(), project.clone())
                        .refresh(&refresh, now_secs())
                    {
                        Refresh::Renewed(t) => {
                            let _ = self.vault.save(&t);
                            *shared.lock().unwrap_or_else(PoisonError::into_inner) = Some(t);
                        }
                        Refresh::Failed(e) => return Err(SyncError::Network(short(&e))),
                        Refresh::Refused => {
                            // The session ended without the person's word: set aside, keep
                            // what is their own (§6.1, D14).
                            let _ = self.vault.clear();
                            let _ = agent.device.signed_out(false, true);
                            return Err(SyncError::SessionEnded);
                        }
                    }
                }
                Err(e) => return Err(self.failed(e)),
            }
        }
        Err(SyncError::SessionEnded)
    }

    /// Tokens whose access token is good for at least `margin_secs` more, renewed if needed.
    /// For the live channel, which joins with the access token and has no round to renew it.
    pub(crate) fn fresh_tokens(&self, margin_secs: i64) -> Result<Tokens, SyncError> {
        let _busy = self.lock();
        let project = self.project.clone().ok_or(SyncError::NotConfigured)?;
        let tokens = self
            .vault
            .load()
            .ok()
            .flatten()
            .ok_or(SyncError::SignedOut)?;
        if tokens.expires_at > now_secs().saturating_add(margin_secs) {
            return Ok(tokens);
        }
        match AuthClient::new(http()?, project).refresh(&tokens.refresh_token, now_secs()) {
            Refresh::Renewed(t) => {
                let _ = self.vault.save(&t);
                Ok(t)
            }
            Refresh::Failed(e) => Err(SyncError::Network(short(&e))),
            // The next round finds the same and sets the library aside.
            Refresh::Refused => Err(SyncError::SessionEnded),
        }
    }

    fn failed(&self, e: RoundError) -> SyncError {
        match e {
            RoundError::Retry(e) => SyncError::Network(short(&e)),
            RoundError::Unauthorized => SyncError::Network("unauthorized".into()),
            RoundError::RateLimited(_) => SyncError::RateLimited,
            RoundError::Stopped(Stop::UpgradeRequired) => SyncError::UpgradeRequired,
            RoundError::Stopped(s) => SyncError::Stopped(format!("{s:?}")),
            RoundError::SignedOut { .. } => {
                // The agent has set the library aside already (D14).
                let _ = self.vault.clear();
                SyncError::SessionEnded
            }
            RoundError::Device(d) => SyncError::Library(first_words(&d.0)),
            RoundError::Protocol(p) => SyncError::Failed(first_words(&p)),
        }
    }
}

fn problem_code(e: &SyncError) -> &'static str {
    match e {
        SyncError::Network(_) => "network",
        SyncError::RateLimited => "rate_limited",
        SyncError::SessionEnded | SyncError::SignedOut => "session_ended",
        SyncError::UpgradeRequired => "upgrade_required",
        SyncError::Stopped(s) if s == "Plan" => "plan",
        SyncError::Stopped(_) => "stopped",
        SyncError::Library(_) => "library",
        _ => "failed",
    }
}

fn http() -> Result<ureq::Agent, SyncError> {
    http_agent().map_err(SyncError::Failed)
}

/// A call error in a few words, without anything that could be content.
fn short(e: &CallError) -> String {
    first_words(&e.to_string())
}

fn first_words(s: &str) -> String {
    s.split(':')
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect()
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub(crate) fn now_secs() -> i64 {
    now_ms() / 1_000
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    use iamb_store::Store;

    use super::*;

    #[derive(Default)]
    struct MemoryVault(Mutex<Option<String>>);

    impl TokenVault for MemoryVault {
        fn load(&self) -> Option<String> {
            self.0.lock().expect("vault").clone()
        }
        fn save(&self, secret: String) -> bool {
            *self.0.lock().expect("vault") = Some(secret);
            true
        }
        fn clear(&self) -> bool {
            *self.0.lock().expect("vault") = None;
            true
        }
    }

    fn agent(dir: &std::path::Path, url: &str) -> (Arc<SyncAgent>, Arc<MemoryVault>) {
        let vault = Arc::new(MemoryVault::default());
        let agent = SyncAgent::new(
            SyncConfig {
                library_dir: dir.join("library").to_string_lossy().into_owned(),
                state_dir: dir.join("sync").to_string_lossy().into_owned(),
                project_url: url.into(),
                project_key: if url.is_empty() { "" } else { "public" }.into(),
                device_name: "Pixel".into(),
                app_version: "0.0.0".into(),
            },
            Arc::clone(&vault) as Arc<dyn TokenVault>,
        );
        (agent, vault)
    }

    /// Answers one HTTP request with `body` and hands back what was asked.
    pub(crate) fn answer_once(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let (url, all) = answer_each(vec![body]);
        let one = std::thread::spawn(move || all.join().expect("server").concat());
        (url, one)
    }

    /// Answers one HTTP request per body, in order, and hands back what was asked.
    pub(crate) fn answer_each(
        bodies: Vec<&'static str>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let handle = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for body in bodies {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut request = Vec::new();
                let mut buf = [0_u8; 4096];
                loop {
                    let n = stream.read(&mut buf).expect("read");
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request).to_string();
                    if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if rest.len() >= length {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).expect("write");
                asked.push(String::from_utf8_lossy(&request).into_owned());
            }
            asked
        });
        (url, handle)
    }

    /// Signs `vault` in with an access token whose payload is `claims` (base64url of JSON).
    fn signed_in(vault: &MemoryVault, payload: &str) {
        let tokens = Tokens {
            access_token: format!("h.{payload}.s"),
            refresh_token: "r".into(),
            expires_at: now_secs() + 3_600,
        };
        vault.save(serde_json::to_string(&tokens).expect("json"));
    }

    const HELLO: &str = r#"{"error":null,"protocol":1,"user":"0190a4b2-0000-7000-8000-000000000001",
        "personal_profile":"0190a4b2-0000-7000-8000-000000000002","epoch":"e1","head":0,"limits":{}}"#;

    /// `{"sub":"0190a4b2-0000-7000-8000-000000000001"}`
    const SUB: &str = "eyJzdWIiOiIwMTkwYTRiMi0wMDAwLTcwMDAtODAwMC0wMDAwMDAwMDAwMDEifQ";

    #[test]
    fn the_push_token_goes_to_the_service_and_nowhere_else() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (url, server) = answer_each(vec![
            HELLO,
            r#"{"error":null}"#,
            HELLO,
            r#"{"error":"invalid"}"#,
        ]);
        let (agent, vault) = agent(dir.path(), &url);
        assert!(matches!(
            agent.set_push_token(Some("fcm:one".into())),
            Err(SyncError::SignedOut)
        ));
        signed_in(&vault, SUB);
        agent
            .set_push_token(Some("fcm:one".into()))
            .expect("registered");
        assert!(
            agent.set_push_token(Some("fcm two".into())).is_err(),
            "a token the service refuses"
        );
        let asked = server.join().expect("server");
        assert!(asked[0].contains("/rpc/hello"), "{}", asked[0]);
        assert!(asked[1].contains("/rpc/set_push_token"), "{}", asked[1]);
        assert!(asked[1].contains(r#""token":"fcm:one""#), "{}", asked[1]);
        assert!(
            asked[1].contains(r#""device":"#),
            "the call names the device"
        );
    }

    #[test]
    fn the_user_of_a_token_names_the_channel() {
        assert_eq!(
            iamb_sync::account::user_of(&format!("h.{SUB}.s")).as_deref(),
            Some("0190a4b2-0000-7000-8000-000000000001")
        );
        assert_eq!(iamb_sync::account::user_of("not a token"), None);
    }

    #[test]
    fn the_live_link_stops_without_an_account_and_waits_after_a_drop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (agent, vault) = agent(dir.path(), "http://127.0.0.1:9");
        assert!(matches!(
            Arc::clone(&agent).live(),
            Err(SyncError::SignedOut)
        ));

        // A token without a user: nothing to join.
        signed_in(&vault, "e30");
        let link = Arc::clone(&agent).live().expect("link");
        assert_eq!(link.next(10), LiveEvent::Stopped);

        // The channel cannot be opened (the test project is not https): down, then a wait.
        signed_in(&vault, SUB);
        let link = Arc::clone(&agent).live().expect("link");
        assert_eq!(link.next(10), LiveEvent::Down);
        assert_eq!(link.next(10), LiveEvent::Idle, "waits before trying again");

        // Signed out in the meantime: the link stops at its next attempt.
        let _ = vault.clear();
        let mut last = LiveEvent::Idle;
        for _ in 0..400 {
            last = link.next(25);
            if last == LiveEvent::Stopped {
                break;
            }
        }
        assert_eq!(last, LiveEvent::Stopped);

        let link = Arc::clone(&agent).live();
        assert!(matches!(link, Err(SyncError::SignedOut)));
        signed_in(&vault, SUB);
        let link = Arc::clone(&agent).live().expect("link");
        link.stop();
        assert_eq!(link.next(10), LiveEvent::Stopped);
    }

    #[test]
    fn a_build_without_a_project_says_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (agent, _) = agent(dir.path(), "");
        assert!(!agent.status().configured);
        assert!(matches!(
            agent.request_link("ana@example.com".into()),
            Err(SyncError::NotConfigured)
        ));
        assert!(matches!(agent.sync_now(), Err(SyncError::NotConfigured)));
    }

    #[test]
    fn nothing_is_asked_without_an_account_or_a_waiting_sign_in() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Nothing listens there: a call that reached the network would fail with `Network`.
        let (agent, _) = agent(dir.path(), "http://127.0.0.1:9");
        let status = agent.status();
        assert!(status.configured && !status.signed_in && !status.waiting_for_link);
        assert!(matches!(
            agent.request_link("not an address".into()),
            Err(SyncError::InvalidEmail)
        ));
        assert!(matches!(
            agent.finish_sign_in(format!("{RETURN_ADDRESS}?code=abc")),
            Err(SyncError::NoSignIn)
        ));
        assert!(matches!(agent.sync_now(), Err(SyncError::SignedOut)));
        assert_eq!(agent.sign_out().expect("signed out already"), status);
    }

    #[test]
    fn a_link_that_comes_back_signs_the_phone_in() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (url, server) = answer_once(
            r#"{"access_token":"h.eyJlbWFpbCI6ImFuYUBleGFtcGxlLmNvbSJ9.s","refresh_token":"r","expires_in":3600}"#,
        );
        let (agent, vault) = agent(dir.path(), &url);
        // As `request_link` leaves it, without sending an email.
        let pkce = Pkce::from_bytes(&[3; 32]);
        StateDir::new(dir.path().join("sync"))
            .set_pending(Some(&PendingSignIn {
                verifier: pkce.verifier().to_owned(),
                email: "ana@example.com".into(),
                expires_at_ms: now_ms() + 60_000,
            }))
            .expect("pending");
        let waiting = agent.status();
        assert!(waiting.waiting_for_link);
        assert_eq!(waiting.email.as_deref(), Some("ana@example.com"));

        // A link with an error leaves the sign-in waiting for the right one.
        assert!(matches!(
            agent.finish_sign_in(format!("{RETURN_ADDRESS}?error=access_denied")),
            Err(SyncError::LinkRefused)
        ));
        let status = agent
            .finish_sign_in(format!("{RETURN_ADDRESS}?code=one-time"))
            .expect("signed in");
        let request = server.join().expect("server");
        assert!(request.starts_with("POST /auth/v1/token?grant_type=pkce"));
        assert!(request.contains("one-time") && request.contains(pkce.verifier()));
        assert!(status.signed_in && !status.waiting_for_link);
        assert_eq!(status.email.as_deref(), Some("ana@example.com"));
        assert!(
            vault
                .load()
                .expect("kept")
                .contains("\"refresh_token\":\"r\"")
        );
        assert!(matches!(
            agent.request_link("ana@example.com".into()),
            Err(SyncError::SignedIn)
        ));
    }

    #[test]
    fn the_device_releases_the_library_after_each_call() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut device = PhoneDevice::new(dir.path().join("library"));
        assert!(device.info().expect("info").account.is_none());
        drop(Store::open(&dir.path().join("library")).expect("released"));
        assert_eq!(device.max_rev().expect("rev"), 0);
    }

    #[test]
    fn signing_out_forgets_the_tokens_without_an_answer_from_the_service() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (agent, vault) = agent(dir.path(), "http://127.0.0.1:9");
        let tokens = Tokens {
            access_token: "a".into(),
            refresh_token: "r".into(),
            expires_at: 0,
        };
        vault.save(serde_json::to_string(&tokens).expect("json"));
        assert!(agent.status().signed_in);
        let status = agent.sign_out().expect("signed out");
        assert!(!status.signed_in && status.email.is_none());
        assert!(vault.load().is_none());
    }

    /// A desktop and the phone, both signed in to one account on the model of the server: what
    /// the phone imported reaches the desktop, and what the desktop adds reaches the phone's
    /// library and the engine's reference set.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one scenario, two devices, both directions"
    )]
    fn a_round_carries_snippets_both_ways() -> Result<(), Box<dyn std::error::Error>> {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        use iamb_core::model::{
            Abbreviation, Folder, FolderDefaults, Id, Snippet, SyncMeta, Timestamp,
        };
        use iamb_store::personal::{ensure_personal_profile, reference_set};
        use iamb_sync::model::{Caller, Server, SharedTransport, StoreDevice};

        let t0 = now_ms();
        let dir = tempfile::tempdir()?;
        let library = dir.path().join("library");
        let server = Rc::new(RefCell::new(Server::new(t0, 5)));
        let (user, personal, phone_session) = server.borrow_mut().add_user("ana@example.com");
        let desktop_session = server.borrow_mut().add_session();

        // The phone, before signing in: a library with an imported snippet.
        let mut next = {
            let mut n = 0_u8;
            move || {
                n += 1;
                Id::v7(u64::try_from(t0).unwrap_or(0), [n; 10])
            }
        };
        let phone_brb = next();
        {
            let mut store = Store::open(&library)?;
            let profile = ensure_personal_profile(&mut store, &mut next, Timestamp(t0))?;
            let root = store
                .list_folders(iamb_store::ListOptions::LIVE)?
                .into_iter()
                .find(|f| f.profile_id == profile)
                .ok_or("no root folder")?;
            store.put(
                &Snippet::new_defaults(
                    SyncMeta::new(phone_brb, Timestamp(t0)),
                    root.meta.id,
                    Abbreviation::new("brb")?,
                    "",
                    "be right back",
                    None,
                ),
                Timestamp(t0),
            )?;
        }

        let mut phone = Agent::new(
            SharedTransport {
                server: Rc::clone(&server),
                caller: Caller {
                    user,
                    session: phone_session,
                },
            },
            PhoneDevice::new(library.clone()),
            AgentConfig::default(),
            Box::new(iamb_sync::new_v7),
        );
        let mut desktop = Agent::new(
            SharedTransport {
                server: Rc::clone(&server),
                caller: Caller {
                    user,
                    session: desktop_session,
                },
            },
            StoreDevice::new(Store::open_in_memory()?, Rc::new(Cell::new(t0))),
            AgentConfig::default(),
            Box::new(iamb_sync::new_v7),
        );
        phone.sync()?;
        phone.sync()?;
        desktop.sync()?;
        let on_desktop = desktop
            .device
            .store
            .list_snippets(iamb_store::ListOptions::LIVE)?;
        assert!(
            on_desktop.iter().any(|s| s.abbreviation.as_str() == "brb"),
            "the phone's snippet reached the desktop"
        );

        // The desktop adds a folder and a snippet in the personal profile.
        let folder = next();
        let snippet = next();
        let at = Timestamp(t0 + 1);
        desktop.device.store.put(
            &Folder {
                meta: SyncMeta {
                    updated_by: Some(user),
                    ..SyncMeta::new(folder, at)
                },
                profile_id: personal,
                parent_id: None,
                name: "Replies".into(),
                position: 1,
                member_permission: None,
                defaults: FolderDefaults::default(),
            },
            at,
        )?;
        desktop.device.store.put(
            &Snippet::new_defaults(
                SyncMeta {
                    updated_by: Some(user),
                    ..SyncMeta::new(snippet, at)
                },
                folder,
                Abbreviation::new(";rty")?,
                "Thanks",
                "Thanks for your order.",
                None,
            ),
            at,
        )?;
        desktop.sync()?;
        let report = phone.sync()?;
        assert!(report.rows > 0, "the phone fetched the desktop's change");

        let mut store = Store::open(&library)?;
        let profile = ensure_personal_profile(&mut store, &mut next, Timestamp(t0))?;
        assert_eq!(
            profile, personal,
            "the phone uses the account's personal profile"
        );
        let (snippets, _) = reference_set(&store, profile)?;
        let abbreviations: Vec<&str> = snippets.iter().map(|s| s.abbreviation.as_str()).collect();
        assert!(abbreviations.contains(&"brb"), "{abbreviations:?}");
        assert!(abbreviations.contains(&";rty"), "{abbreviations:?}");
        assert_eq!(server.borrow().violations, Vec::<String>::new());
        Ok(())
    }
}
