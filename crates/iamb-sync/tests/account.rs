//! The account endpoint (§6.4) over a real local endpoint, against the stand-in authentication
//! service: a UI host signs in, sees the account change, asks for a round and signs out; other
//! roles and other requests are refused; a refused link and a cancel leave it signed out.

mod support;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iamb_ipc::{
    AccountInfo, AccountState, Client, ErrorCode, EventBody, IpcError, RequestBody, ResponseBody,
    Role, Secret, native_endpoint,
};
use iamb_platform::{EndpointKind, EndpointName, PeerPolicy};
use iamb_sync::account::{Account, SESSION_ENDED, Wake, email_of};
use iamb_sync::auth::{FileStore, TokenStore, Tokens};
use support::{EMAIL, FakeAuth, access_token, browse};

struct Setup {
    auth: FakeAuth,
    account: Arc<Account>,
    wake: Receiver<Wake>,
    name: EndpointName,
    data: tempfile::TempDir,
}

fn store(data: &tempfile::TempDir) -> FileStore {
    FileStore::in_data_dir(data.path())
}

fn setup() -> Setup {
    let auth = FakeAuth::start();
    let data = tempfile::tempdir().expect("tempdir");
    let (tx, wake) = channel();
    let account = Account::new(
        auth.client(),
        Box::new(store(&data)),
        Arc::new(Mutex::new(None)),
        tx,
        || 1_000,
    );
    let run = data.path().join("run");
    std::fs::create_dir_all(&run).expect("run dir");
    let name = EndpointName::new(EndpointKind::Sync, run);
    let listener = native_endpoint()
        .bind(&name, PeerPolicy::SameUser)
        .expect("bind");
    let serving = Arc::clone(&account);
    std::thread::spawn(move || serving.serve(listener.as_ref(), PeerPolicy::SameUser));
    Setup {
        auth,
        account,
        wake,
        name,
        data,
    }
}

fn client(s: &Setup, role: Role) -> Client {
    Client::connect(
        native_endpoint().as_ref(),
        &s.name,
        PeerPolicy::SameUser,
        role,
        "test",
        Duration::from_secs(5),
    )
    .expect("connect")
}

fn account_of(r: Result<ResponseBody, IpcError>) -> AccountInfo {
    match r.expect("answered") {
        ResponseBody::Account { account } => account,
        other => panic!("{other:?}"),
    }
}

fn refusal(r: Result<ResponseBody, IpcError>) -> (ErrorCode, String) {
    match r {
        Err(IpcError::Remote(e)) => (e.code, e.message),
        other => panic!("{other:?}"),
    }
}

/// The next account event in `state`, skipping others.
fn changed_to(c: &mut Client, state: AccountState) -> AccountInfo {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(EventBody::AccountChanged { account }) = c
            .next_event(Some(Duration::from_millis(200)))
            .expect("event")
            && account.state == state
        {
            return account;
        }
    }
    panic!("no account_changed to {state:?}");
}

fn email(info: &AccountInfo) -> Option<&str> {
    info.email.as_ref().map(|e| e.expose().as_str())
}

#[test]
fn a_ui_host_signs_in_syncs_and_signs_out() {
    let s = setup();
    let mut ui = client(&s, Role::Ui);
    let info = account_of(ui.call(RequestBody::AccountStatus {}));
    assert_eq!(info.state, AccountState::SignedOut);

    let info = account_of(ui.call(RequestBody::BeginSignIn {
        email: Secret::new(format!(" {EMAIL} ")),
    }));
    assert_eq!(info.state, AccountState::SigningIn);
    assert_eq!(email(&info), Some(EMAIL));
    let back = s
        .auth
        .seen
        .lock()
        .expect("lock")
        .redirect_to
        .clone()
        .expect("link sent");
    let (status, _) = browse(&format!("{back}?code=the-code"));
    assert_eq!(status, 200);

    let info = changed_to(&mut ui, AccountState::SignedIn);
    assert_eq!(email(&info), Some(EMAIL), "the address from the token");
    assert_eq!(
        s.wake.recv_timeout(Duration::from_secs(5)),
        Ok(Wake::SignedIn)
    );
    let held = store(&s.data).load().expect("load").expect("tokens");
    assert_eq!(held.access_token, access_token());

    // Signed in: a second sign-in is refused, a round can be asked for.
    let (code, message) = refusal(ui.call(RequestBody::BeginSignIn {
        email: Secret::new(EMAIL.to_owned()),
    }));
    assert_eq!((code, message.as_str()), (ErrorCode::Conflict, "signed_in"));
    assert_eq!(
        ui.call(RequestBody::SyncNow {}).expect("done"),
        ResponseBody::Done {}
    );
    assert_eq!(
        s.wake.recv_timeout(Duration::from_secs(5)),
        Ok(Wake::SyncNow)
    );

    // The loop reports a round.
    s.account.synced(iamb_core::model::Timestamp(5_000));
    let info = changed_to(&mut ui, AccountState::SignedIn);
    assert_eq!(info.last_sync, Some(iamb_core::model::Timestamp(5_000)));

    let info = account_of(ui.call(RequestBody::SignOut {}));
    assert_eq!(info.state, AccountState::SignedOut);
    assert_eq!(info.email, None);
    assert_eq!(
        s.wake.recv_timeout(Duration::from_secs(5)),
        Ok(Wake::SignedOut)
    );
    assert!(
        store(&s.data).load().expect("load").is_none(),
        "tokens gone"
    );
    assert_eq!(s.auth.seen.lock().expect("lock").logouts, ["local"]);
    let (code, message) = refusal(ui.call(RequestBody::SyncNow {}));
    assert_eq!((code, message.as_str()), (ErrorCode::Invalid, "signed_out"));
}

#[test]
fn only_the_ui_host_and_only_the_account_requests() {
    let s = setup();
    let mut cli = client(&s, Role::Cli);
    let (code, _) = refusal(cli.call(RequestBody::AccountStatus {}));
    assert_eq!(code, ErrorCode::NotPermitted);
    let mut ui = client(&s, Role::Ui);
    let (code, message) = refusal(ui.call(RequestBody::ListFolders {}));
    assert_eq!(code, ErrorCode::NotPermitted, "{message}");
}

#[test]
fn a_refused_link_and_a_cancelled_sign_in_leave_it_signed_out() {
    let s = setup();
    let mut ui = client(&s, Role::Ui);
    let (code, message) = refusal(ui.call(RequestBody::BeginSignIn {
        email: Secret::new("not an address".to_owned()),
    }));
    assert_eq!(
        (code, message.as_str()),
        (ErrorCode::Invalid, "invalid_email")
    );

    s.auth.seen.lock().expect("lock").otp_status = Some(429);
    let (code, message) = refusal(ui.call(RequestBody::BeginSignIn {
        email: Secret::new(EMAIL.to_owned()),
    }));
    assert_eq!(
        (code, message.as_str()),
        (ErrorCode::Unavailable, "rate_limited")
    );
    let info = account_of(ui.call(RequestBody::AccountStatus {}));
    assert_eq!(info.state, AccountState::SignedOut);
    assert_eq!(info.error.as_deref(), Some("rate_limited"));

    s.auth.seen.lock().expect("lock").otp_status = None;
    let info = account_of(ui.call(RequestBody::BeginSignIn {
        email: Secret::new(EMAIL.to_owned()),
    }));
    assert_eq!(info.state, AccountState::SigningIn);
    let back = s
        .auth
        .seen
        .lock()
        .expect("lock")
        .redirect_to
        .clone()
        .expect("link sent");
    let info = account_of(ui.call(RequestBody::CancelSignIn {}));
    assert_eq!(info.state, AccountState::SignedOut);
    assert_eq!(info.error, None);
    // The loopback address closes with the sign-in.
    let host = back
        .strip_prefix("http://")
        .and_then(|r| r.split_once('/'))
        .expect("address")
        .0
        .to_owned();
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::net::TcpStream::connect(&host).is_ok() {
        assert!(Instant::now() < deadline, "still listening");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(s.wake.try_recv().is_err(), "nothing for the loop");
    assert!(!s.account.signed_in());
}

#[test]
fn held_tokens_are_signed_in_until_the_server_ends_the_session() {
    let data = tempfile::tempdir().expect("tempdir");
    store(&data)
        .save(&Tokens {
            access_token: access_token(),
            refresh_token: "refresh".to_owned(),
            expires_at: 4_600,
        })
        .expect("save");
    let auth = FakeAuth::start();
    let tokens = Arc::new(Mutex::new(None));
    let (tx, _wake) = channel();
    let account = Account::new(
        auth.client(),
        Box::new(store(&data)),
        Arc::clone(&tokens),
        tx,
        || 0,
    );
    let info = account.info();
    assert_eq!(info.state, AccountState::SignedIn);
    assert_eq!(email(&info), Some(EMAIL));
    assert!(
        tokens.lock().expect("lock").is_some(),
        "handed to the transport"
    );

    account.session_ended(SESSION_ENDED);
    let info = account.info();
    assert_eq!(info.state, AccountState::SignedOut);
    assert_eq!(info.error.as_deref(), Some(SESSION_ENDED));
    assert!(tokens.lock().expect("lock").is_none());
    assert!(store(&data).load().expect("load").is_none());
}

#[test]
fn the_address_comes_from_the_token_s_claim() {
    assert_eq!(email_of(&access_token()).as_deref(), Some(EMAIL));
    assert_eq!(email_of("not.a-token"), None);
    assert_eq!(email_of(""), None);
}
