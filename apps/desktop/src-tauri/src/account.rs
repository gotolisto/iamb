//! The account: the UI host's connection to the sync agent's account endpoint (architecture §6.4,
//! ADR-0020), for Settings → Account.
//!
//! One thread (`iamb-account`) keeps a [`Connection`] to `iamb-sync`'s endpoint with the role
//! `ui`, reconnecting after [`BACKOFF`]. While the agent is not there (not installed, no project
//! configured, restarting) the account is [`AccountView::unavailable`]. Every change goes to the
//! [`AccountSink`] as an [`AccountView`]; the front end hears it on [`ACCOUNT_EVENT`].
//!
//! | Command | Request sent | Answer |
//! | --- | --- | --- |
//! | `account_status` | none (the last view) | [`AccountView`] |
//! | `account_sign_in` | `BeginSignIn` | [`AccountView`] (`signing_in`) |
//! | `account_cancel_sign_in` | `CancelSignIn` | [`AccountView`] |
//! | `account_sign_out` | `SignOut` | [`AccountView`] |
//! | `account_sync_now` | `SyncNow` | [`AccountView`] |
//!
//! The address the user types crosses here once, into the `BeginSignIn` frame as a [`Secret`];
//! nothing here logs it.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iamb_ipc::{AccountInfo, AccountState, EventBody, RequestBody, ResponseBody, Secret};
use iamb_platform::{EndpointName, LocalEndpoint, PeerPolicy};
use serde::Serialize;

use crate::bridge::{CallError, Connection, backoff_delay};
use crate::contract::CommandError;
use crate::log::Logger;

/// The Tauri event that carries an [`AccountView`].
pub const ACCOUNT_EVENT: &str = "iamb:account";

/// The requests this module sends, by wire name.
pub const REQUESTS: &[&str] = &[
    "account_status",
    "begin_sign_in",
    "cancel_sign_in",
    "sign_out",
    "sync_now",
];

/// The delays before reconnect attempt 1, 2, 3 and every later one: an agent that is not there
/// at all (no project configured) costs one failed connect every few seconds.
pub const BACKOFF: [Duration; 4] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
];

/// How long connecting and a call may take. A sign-in's call sends the email first.
const TIMEOUT: Duration = Duration::from_secs(20);

/// The account as the front end sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    /// `unavailable` (no sync agent answers), `signed_out`, `signing_in` or `signed_in`.
    pub state: &'static str,
    /// The address signed in, or the one a link was sent to.
    pub email: Option<String>,
    /// The last completed sync, milliseconds since the epoch.
    pub last_sync: Option<i64>,
    /// The last error's code (`rate_limited`, `link_refused`, `session_ended`, `network`, …).
    pub error: Option<String>,
}

impl AccountView {
    /// No sync agent answers.
    #[must_use]
    pub const fn unavailable() -> Self {
        Self {
            state: "unavailable",
            email: None,
            last_sync: None,
            error: None,
        }
    }
}

impl From<&AccountInfo> for AccountView {
    fn from(a: &AccountInfo) -> Self {
        Self {
            state: match a.state {
                AccountState::SignedOut => "signed_out",
                AccountState::SigningIn => "signing_in",
                AccountState::SignedIn => "signed_in",
            },
            email: a.email.as_ref().map(|e| e.expose().clone()),
            last_sync: a.last_sync.map(|t| t.0),
            error: a.error.clone(),
        }
    }
}

/// Where the account's changes go. Called on the account's threads; must not block for long.
pub trait AccountSink: Send + Sync + 'static {
    /// The account changed.
    fn changed(&self, view: &AccountView);
}

struct State {
    view: AccountView,
    conn: Option<Arc<Connection>>,
    closed: bool,
    stop: bool,
}

struct Inner {
    endpoint: Arc<dyn LocalEndpoint>,
    name: EndpointName,
    policy: PeerPolicy,
    backoff: Vec<Duration>,
    sink: Arc<dyn AccountSink>,
    log: Arc<Logger>,
    state: Mutex<State>,
    wake: Condvar,
}

/// The running account link. Cheap to clone.
#[derive(Clone)]
pub struct Account {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("state", &self.inner.lock().view.state)
            .finish_non_exhaustive()
    }
}

fn error(e: CallError) -> CommandError {
    crate::bridge::command(e)
}

fn unexpected() -> CommandError {
    CommandError::new(
        "unexpected_response",
        "the sync agent's answer was not the one expected",
    )
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, view: &AccountView) {
        {
            let mut state = self.lock();
            if state.view == *view {
                return;
            }
            state.view = view.clone();
        }
        self.sink.changed(view);
    }

    fn on_event(&self, event: &EventBody) {
        if let EventBody::AccountChanged { account } = event {
            self.set(&AccountView::from(account));
        }
    }

    /// Waits up to `delay`, or until the current connection ends with `until_closed`; true when
    /// the link was stopped.
    fn wait(&self, delay: Option<Duration>) -> bool {
        let deadline = delay.map(|d| std::time::Instant::now() + d);
        let mut state = self.lock();
        loop {
            if state.stop {
                return true;
            }
            match deadline {
                None if state.closed => return false,
                None => {
                    state = self
                        .wake
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                Some(d) => {
                    let left = d.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return false;
                    }
                    state = self
                        .wake
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }

    fn connect(self: &Arc<Self>) -> Option<Arc<Connection>> {
        self.lock().closed = false;
        let events = Arc::downgrade(self);
        let closes = Arc::downgrade(self);
        Connection::open(
            self.endpoint.as_ref(),
            &self.name,
            self.policy,
            crate::VERSION,
            TIMEOUT,
            Box::new(move |event| {
                if let Some(inner) = events.upgrade() {
                    inner.on_event(&event);
                }
            }),
            Box::new(move |_| {
                if let Some(inner) = closes.upgrade() {
                    inner.lock().closed = true;
                    inner.wake.notify_all();
                }
            }),
        )
        .ok()
    }

    fn run(self: &Arc<Self>) {
        let mut failures = 0_usize;
        loop {
            if self.lock().stop {
                return;
            }
            if let Some(conn) = self.connect() {
                failures = 0;
                self.log.info(format_args!("connected to the sync agent"));
                self.lock().conn = Some(Arc::clone(&conn));
                match conn.call(RequestBody::AccountStatus {}, TIMEOUT) {
                    Ok(ResponseBody::Account { account }) => self.set(&AccountView::from(&account)),
                    _ => self.set(&AccountView::unavailable()),
                }
                let stop = self.wait(None);
                self.lock().conn = None;
                conn.close();
                self.set(&AccountView::unavailable());
                if stop {
                    return;
                }
            }
            failures += 1;
            if self.wait(Some(backoff_delay(&self.backoff, failures))) {
                return;
            }
        }
    }
}

impl Account {
    /// Starts the link to the account endpoint `name` on `endpoint`, with the peer checked under
    /// `policy`.
    ///
    /// # Errors
    ///
    /// The thread could not start.
    pub fn start(
        endpoint: Arc<dyn LocalEndpoint>,
        name: EndpointName,
        policy: PeerPolicy,
        sink: Arc<dyn AccountSink>,
        log: Arc<Logger>,
    ) -> std::io::Result<Self> {
        Self::start_with(endpoint, name, policy, BACKOFF.to_vec(), sink, log)
    }

    /// [`Account::start`] with another backoff (tests).
    ///
    /// # Errors
    ///
    /// The thread could not start.
    pub fn start_with(
        endpoint: Arc<dyn LocalEndpoint>,
        name: EndpointName,
        policy: PeerPolicy,
        backoff: Vec<Duration>,
        sink: Arc<dyn AccountSink>,
        log: Arc<Logger>,
    ) -> std::io::Result<Self> {
        let inner = Arc::new(Inner {
            endpoint,
            name,
            policy,
            backoff,
            sink,
            log,
            state: Mutex::new(State {
                view: AccountView::unavailable(),
                conn: None,
                closed: false,
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let runner = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("iamb-account".to_owned())
            .spawn(move || runner.run())?;
        Ok(Self { inner })
    }

    /// The account as last heard.
    #[must_use]
    pub fn view(&self) -> AccountView {
        self.inner.lock().view.clone()
    }

    fn call(&self, body: RequestBody) -> Result<ResponseBody, CommandError> {
        let conn = self
            .inner
            .lock()
            .conn
            .clone()
            .ok_or_else(|| CommandError::new("unavailable", "sync_unavailable"))?;
        conn.call(body, TIMEOUT).map_err(error)
    }

    fn answer(&self, body: RequestBody) -> Result<AccountView, CommandError> {
        match self.call(body)? {
            ResponseBody::Account { account } => {
                let view = AccountView::from(&account);
                self.inner.set(&view);
                Ok(view)
            }
            _ => Err(unexpected()),
        }
    }

    /// Emails a sign-in link to `email`.
    ///
    /// # Errors
    ///
    /// The agent's refusal (`invalid` with `invalid_email` or `refused`, `unavailable` with
    /// `rate_limited` or `network`, `conflict` with `signed_in`), or `unavailable` with
    /// `sync_unavailable` when no agent answers.
    pub fn sign_in(&self, email: String) -> Result<AccountView, CommandError> {
        self.answer(RequestBody::BeginSignIn {
            email: Secret::new(email),
        })
    }

    /// Stops waiting for the link.
    ///
    /// # Errors
    ///
    /// As [`Account::sign_in`].
    pub fn cancel_sign_in(&self) -> Result<AccountView, CommandError> {
        self.answer(RequestBody::CancelSignIn {})
    }

    /// Signs this computer out.
    ///
    /// # Errors
    ///
    /// As [`Account::sign_in`].
    pub fn sign_out(&self) -> Result<AccountView, CommandError> {
        self.answer(RequestBody::SignOut {})
    }

    /// Asks for a round now.
    ///
    /// # Errors
    ///
    /// `invalid` with `signed_out`, or as [`Account::sign_in`].
    pub fn sync_now(&self) -> Result<AccountView, CommandError> {
        match self.call(RequestBody::SyncNow {})? {
            ResponseBody::Done {} => Ok(self.view()),
            _ => Err(unexpected()),
        }
    }

    /// Ends the link.
    pub fn stop(&self) {
        let conn = {
            let mut state = self.inner.lock();
            state.stop = true;
            state.conn.take()
        };
        self.inner.wake.notify_all();
        if let Some(c) = conn {
            c.close();
        }
    }
}
