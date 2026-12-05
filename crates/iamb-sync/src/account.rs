//! The account endpoint (architecture §6.4, ADR-0020): where the UI host signs this computer in
//! and out and reads where the account stands. `iamb-sync` serves it on
//! [`EndpointKind::Sync`](iamb_platform::EndpointKind::Sync); only the `ui` role may call it.
//!
//! [`Account`] holds the account's state and the token store, and tells the sync loop what
//! changed through a [`Wake`] channel: the loop makes no network connection while signed out.
//! Every change is pushed to the connected UI hosts as
//! [`EventBody::AccountChanged`](iamb_ipc::EventBody::AccountChanged).
//!
//! Nothing here logs an address or a token: the address travels as a
//! [`Secret`](iamb_ipc::Secret), and errors are short codes ([`SignInError::code`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iamb_core::model::Timestamp;
use iamb_ipc::{
    AccountInfo, AccountState, ConnectionWriter, ErrorBody, ErrorCode, EventBody, HELLO_TIMEOUT,
    NoLog, RequestBody, ResponseBody, Role, Secret, ServerConnection,
};
use iamb_platform::{LocalListener, LocalStream, PeerPolicy, PlatformError};

use crate::auth::{TokenStore, Tokens};
use crate::http::AuthClient;
use crate::signin::{self, SignInError};

/// What the sync loop is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// Tokens are there: start syncing.
    SignedIn,
    /// The user signed this computer out: tell the service (D14) and stop syncing.
    SignedOut,
    /// Sync now rather than at the next scheduled round.
    SyncNow,
}

/// The error code of [`AccountInfo::error`] after the server ended the session.
pub const SESSION_ENDED: &str = "session_ended";

struct State {
    info: AccountInfo,
    /// Bumped by every sign-in begun or cancelled: a sign-in that ends under an older number
    /// was overtaken and changes nothing.
    attempt: u64,
    /// The running sign-in's cancel flag.
    cancel: Option<Arc<AtomicBool>>,
    /// The connected UI hosts, by connection number.
    listeners: Vec<(u64, ConnectionWriter)>,
    next_listener: u64,
}

/// The account: its state, the token store, and the way to the sync loop.
pub struct Account {
    state: Mutex<State>,
    store: Mutex<Box<dyn TokenStore>>,
    auth: AuthClient,
    tokens: Arc<Mutex<Option<Tokens>>>,
    wake: Mutex<Sender<Wake>>,
    clock: fn() -> i64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The `email` claim of an access token (a JWT), if it has one. The signature is not checked:
/// the token came from the authentication service over TLS, and the address is only shown.
#[must_use]
pub fn email_of(access_token: &str) -> Option<String> {
    claim(access_token, "email")
}

/// The `sub` claim of an access token: the account's user id, which names its live channel
/// (`feed:<user>`). Not checked either: the server checks the token when the channel is joined.
#[must_use]
pub fn user_of(access_token: &str) -> Option<String> {
    claim(access_token, "sub")
}

fn claim(access_token: &str, name: &str) -> Option<String> {
    let payload = access_token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get(name)?
        .as_str()
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
}

fn error(code: ErrorCode, message: &str) -> ErrorBody {
    ErrorBody::new(code, message)
}

/// How a refused sign-in is answered: the code says which, the message is the short code the
/// UI host words for the user.
fn sign_in_error(e: &SignInError) -> ErrorBody {
    let code = match e {
        SignInError::InvalidEmail | SignInError::Refused => ErrorCode::Invalid,
        SignInError::Listener(_) => ErrorCode::Internal,
        _ => ErrorCode::Unavailable,
    };
    error(code, e.code())
}

impl Account {
    /// The account over `store`, with the tokens it holds (if any) put in `tokens` for the
    /// transport. `wake` reaches the sync loop; `clock` gives Unix seconds.
    #[must_use]
    pub fn new(
        auth: AuthClient,
        store: Box<dyn TokenStore>,
        tokens: Arc<Mutex<Option<Tokens>>>,
        wake: Sender<Wake>,
        clock: fn() -> i64,
    ) -> Arc<Self> {
        let held = store.load().ok().flatten();
        let info = AccountInfo {
            state: if held.is_some() {
                AccountState::SignedIn
            } else {
                AccountState::SignedOut
            },
            email: held
                .as_ref()
                .and_then(|t| email_of(&t.access_token))
                .map(Secret::new),
            last_sync: None,
            error: None,
        };
        *lock(&tokens) = held;
        Arc::new(Self {
            state: Mutex::new(State {
                info,
                attempt: 0,
                cancel: None,
                listeners: Vec::new(),
                next_listener: 0,
            }),
            store: Mutex::new(store),
            auth,
            tokens,
            wake: Mutex::new(wake),
            clock,
        })
    }

    /// Where the account stands.
    #[must_use]
    pub fn info(&self) -> AccountInfo {
        lock(&self.state).info.clone()
    }

    /// Whether tokens are there.
    #[must_use]
    pub fn signed_in(&self) -> bool {
        lock(&self.tokens).is_some()
    }

    fn wake(&self, w: Wake) {
        let _ = lock(&self.wake).send(w);
    }

    /// Pushes the account to every UI host, dropping the ones that are gone.
    fn changed(state: &mut State) {
        let event = EventBody::AccountChanged {
            account: state.info.clone(),
        };
        state
            .listeners
            .retain(|(_, w)| w.push(event.clone()).is_ok());
    }

    /// Answers one request of the account endpoint.
    ///
    /// # Errors
    ///
    /// `not_permitted` for a request of another group; the errors of each request.
    pub fn handle(self: &Arc<Self>, body: RequestBody) -> Result<ResponseBody, ErrorBody> {
        let account = match body {
            RequestBody::AccountStatus {} => self.info(),
            RequestBody::BeginSignIn { email } => self.begin_sign_in(email.expose())?,
            RequestBody::CancelSignIn {} => self.cancel_sign_in(),
            RequestBody::SignOut {} => self.sign_out(),
            RequestBody::SyncNow {} => {
                self.sync_now()?;
                return Ok(ResponseBody::Done {});
            }
            other => {
                return Err(error(
                    ErrorCode::NotPermitted,
                    &format!("the account endpoint does not serve {}", other.name()),
                ));
            }
        };
        Ok(ResponseBody::Account { account })
    }

    /// Emails a sign-in link to `email` and waits for it in a thread of its own (up to
    /// [`signin::SIGN_IN_WINDOW`]). A sign-in already running is cancelled.
    ///
    /// # Errors
    ///
    /// `conflict` when signed in already; `invalid` (`invalid_email`, `refused`) and
    /// `unavailable` (`rate_limited`, `network`) when no link was sent.
    pub fn begin_sign_in(self: &Arc<Self>, email: &str) -> Result<AccountInfo, ErrorBody> {
        if self.signed_in() {
            return Err(error(ErrorCode::Conflict, "signed_in"));
        }
        self.stop_attempt();
        let pending = match signin::begin(&self.auth, email) {
            Ok(p) => p,
            Err(e) => {
                let mut state = lock(&self.state);
                state.info = AccountInfo {
                    state: AccountState::SignedOut,
                    email: None,
                    last_sync: None,
                    error: Some(e.code().to_owned()),
                };
                Self::changed(&mut state);
                return Err(sign_in_error(&e));
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (attempt, info) = {
            let mut state = lock(&self.state);
            state.attempt += 1;
            state.cancel = Some(Arc::clone(&cancel));
            state.info = AccountInfo {
                state: AccountState::SigningIn,
                email: Some(Secret::new(email.trim().to_owned())),
                last_sync: None,
                error: None,
            };
            Self::changed(&mut state);
            (state.attempt, state.info.clone())
        };
        let account = Arc::clone(self);
        std::thread::Builder::new()
            .name("iamb-sign-in".to_owned())
            .spawn(move || {
                let outcome = pending.finish(&account.auth, &cancel, (account.clock)());
                account.finished(attempt, outcome);
            })
            .map_err(|_| error(ErrorCode::Internal, "no thread for the sign-in"))?;
        Ok(info)
    }

    /// Cancels the running sign-in, if any, and makes its outcome void.
    fn stop_attempt(&self) {
        let mut state = lock(&self.state);
        if let Some(flag) = state.cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
        state.attempt += 1;
    }

    fn finished(&self, attempt: u64, outcome: Result<Tokens, SignInError>) {
        let mut state = lock(&self.state);
        if state.attempt != attempt {
            return;
        }
        state.cancel = None;
        match outcome {
            Ok(tokens) => {
                if lock(&self.store).save(&tokens).is_err() {
                    state.info.state = AccountState::SignedOut;
                    state.info.error = Some("token_store".to_owned());
                } else {
                    if let Some(email) = email_of(&tokens.access_token) {
                        state.info.email = Some(Secret::new(email));
                    }
                    *lock(&self.tokens) = Some(tokens);
                    state.info.state = AccountState::SignedIn;
                    state.info.error = None;
                    self.wake(Wake::SignedIn);
                }
            }
            Err(SignInError::Cancelled) => {
                state.info.state = AccountState::SignedOut;
                state.info.email = None;
                state.info.error = None;
            }
            Err(e) => {
                state.info.state = AccountState::SignedOut;
                state.info.error = Some(e.code().to_owned());
            }
        }
        Self::changed(&mut state);
    }

    /// Stops waiting for the link.
    pub fn cancel_sign_in(&self) -> AccountInfo {
        let signing_in = lock(&self.state).info.state == AccountState::SigningIn;
        if signing_in {
            self.stop_attempt();
            let mut state = lock(&self.state);
            state.info = AccountInfo {
                state: AccountState::SignedOut,
                email: None,
                last_sync: None,
                error: None,
            };
            Self::changed(&mut state);
        }
        self.info()
    }

    /// Signs this computer out: the session ends at the authentication service (best effort),
    /// the tokens are removed, and the loop is told to stop. The library stays.
    pub fn sign_out(&self) -> AccountInfo {
        self.stop_attempt();
        let held = lock(&self.tokens).take();
        if let Some(t) = &held {
            // Without an answer the session still ends here; it runs out at the service.
            let _ = self.auth.sign_out(&t.access_token, "local");
        }
        let _ = lock(&self.store).clear();
        let mut state = lock(&self.state);
        state.info = AccountInfo {
            state: AccountState::SignedOut,
            email: None,
            last_sync: None,
            error: None,
        };
        Self::changed(&mut state);
        drop(state);
        if held.is_some() {
            self.wake(Wake::SignedOut);
        }
        self.info()
    }

    /// Asks the loop for a round now.
    ///
    /// # Errors
    ///
    /// `invalid` (`signed_out`) when there is no account to sync.
    pub fn sync_now(&self) -> Result<(), ErrorBody> {
        if !self.signed_in() {
            return Err(error(ErrorCode::Invalid, "signed_out"));
        }
        self.wake(Wake::SyncNow);
        Ok(())
    }

    /// The loop renewed the tokens.
    pub fn renewed(&self, tokens: Tokens) {
        let _ = lock(&self.store).save(&tokens);
        *lock(&self.tokens) = Some(tokens);
    }

    /// The server ended the session (a refused refresh, or `signed_out` from the server): the
    /// tokens are removed and the account shows `code`.
    pub fn session_ended(&self, code: &str) {
        *lock(&self.tokens) = None;
        let _ = lock(&self.store).clear();
        let mut state = lock(&self.state);
        state.info = AccountInfo {
            state: AccountState::SignedOut,
            email: None,
            last_sync: None,
            error: Some(code.to_owned()),
        };
        Self::changed(&mut state);
    }

    /// A round finished at `at`.
    pub fn synced(&self, at: Timestamp) {
        let mut state = lock(&self.state);
        state.info.last_sync = Some(at);
        state.info.error = None;
        Self::changed(&mut state);
    }

    /// A round failed with `code`; told to the UI hosts only when the code changes.
    pub fn round_failed(&self, code: &str) {
        let mut state = lock(&self.state);
        if state.info.error.as_deref() != Some(code) {
            state.info.error = Some(code.to_owned());
            Self::changed(&mut state);
        }
    }

    /// Serves the account endpoint on `listener` until it closes: a thread per connection.
    /// Clients are held to their roles under `policy` (`iamb_ipc::check_role`).
    pub fn serve(self: &Arc<Self>, listener: &dyn LocalListener, policy: PeerPolicy) {
        loop {
            match listener.accept() {
                Ok(stream) => {
                    let account = Arc::clone(self);
                    let _ = std::thread::Builder::new()
                        .name("iamb-account".to_owned())
                        .spawn(move || account.connection(stream, policy));
                }
                Err(PlatformError::Closed) => return,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
    }

    fn connection(self: &Arc<Self>, stream: Box<dyn LocalStream>, policy: PeerPolicy) {
        let mut id = None;
        let accepted = ServerConnection::accept_for(
            stream,
            crate::VERSION,
            HELLO_TIMEOUT,
            Arc::new(NoLog),
            policy,
            |c| {
                if c.role() == Role::Ui {
                    let mut state = lock(&self.state);
                    let n = state.next_listener;
                    state.next_listener += 1;
                    state.listeners.push((n, c.writer()));
                    id = Some(n);
                }
                Ok(())
            },
        );
        if let Ok(conn) = accepted {
            let _ = conn.serve(|_, body| self.handle(body));
        }
        if let Some(n) = id {
            lock(&self.state).listeners.retain(|(k, _)| *k != n);
        }
    }
}
