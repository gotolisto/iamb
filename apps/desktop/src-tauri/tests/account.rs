//! Settings → Account's link to the sync agent (`account.rs`), against a stand-in account
//! endpoint on the real local endpoint: unavailable until the agent answers, the agent's state and
//! events reach the sink, requests and refusals reach the front end as views and codes, and the
//! account is unavailable again when the agent goes.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iamb_core::model::Timestamp;
use iamb_desktop::account::{Account, AccountSink, AccountView};
use iamb_desktop::log::Logger;
use iamb_ipc::{
    AccountInfo, AccountState, ConnectionWriter, ErrorBody, ErrorCode, EventBody, HELLO_TIMEOUT,
    NoLog, RequestBody, ResponseBody, Secret, ServerConnection, native_endpoint,
};
use iamb_platform::{EndpointKind, EndpointName, LocalListener, PeerPolicy};

struct Views(Mutex<Sender<AccountView>>);

impl AccountSink for Views {
    fn changed(&self, view: &AccountView) {
        let _ = self.0.lock().expect("lock").send(view.clone());
    }
}

fn next_in(views: &Receiver<AccountView>, state: &str) -> AccountView {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match views.recv_timeout(left) {
            Ok(v) if v.state == state => return v,
            Ok(_) => {}
            Err(e) => panic!("no view in state {state}: {e}"),
        }
    }
}

fn info(state: AccountState, email: Option<&str>) -> AccountInfo {
    AccountInfo {
        state,
        email: email.map(|e| Secret::new(e.to_owned())),
        last_sync: None,
        error: None,
    }
}

/// A stand-in for `iamb-sync`'s account endpoint: one connection at a time, its writer kept
/// for pushing events, the addresses it was sent recorded.
struct Agent {
    writer: Arc<Mutex<Option<ConnectionWriter>>>,
    emails: Arc<Mutex<Vec<String>>>,
}

fn agent(listener: Box<dyn LocalListener>) -> Agent {
    let writer = Arc::new(Mutex::new(None));
    let emails = Arc::new(Mutex::new(Vec::new()));
    let (w, e) = (Arc::clone(&writer), Arc::clone(&emails));
    std::thread::spawn(move || {
        let Ok(stream) = listener.accept() else {
            return;
        };
        let Ok(conn) = ServerConnection::accept_for(
            stream,
            "test",
            HELLO_TIMEOUT,
            Arc::new(NoLog),
            PeerPolicy::SameUser,
            |_| Ok(()),
        ) else {
            return;
        };
        *w.lock().expect("lock") = Some(conn.writer());
        let _ = conn.serve(|_, body| match body {
            RequestBody::AccountStatus {} => Ok(ResponseBody::Account {
                account: info(AccountState::SignedOut, None),
            }),
            RequestBody::BeginSignIn { email } if email.expose() == "bad" => {
                Err(ErrorBody::new(ErrorCode::Invalid, "invalid_email"))
            }
            RequestBody::BeginSignIn { email } => {
                e.lock().expect("lock").push(email.expose().clone());
                Ok(ResponseBody::Account {
                    account: info(AccountState::SigningIn, Some(email.expose())),
                })
            }
            RequestBody::SyncNow {} => Ok(ResponseBody::Done {}),
            _ => Err(ErrorBody::new(ErrorCode::NotPermitted, "no")),
        });
        // `listener` is dropped here: nobody listens any more.
    });
    Agent { writer, emails }
}

#[test]
fn the_account_follows_the_sync_agent() {
    let data = tempfile::tempdir().expect("tempdir");
    let run = data.path().join("run");
    std::fs::create_dir_all(&run).expect("run");
    let name = EndpointName::new(EndpointKind::Sync, run);
    let (tx, views) = channel();
    let account = Account::start_with(
        native_endpoint(),
        name.clone(),
        PeerPolicy::SameUser,
        vec![Duration::from_millis(50)],
        Arc::new(Views(Mutex::new(tx))),
        Arc::new(Logger::discard()),
    )
    .expect("starts");

    // No agent yet.
    assert_eq!(account.view(), AccountView::unavailable());
    let refused = account
        .sign_in("ana@example.com".to_owned())
        .expect_err("no agent");
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        ("unavailable", "sync_unavailable")
    );

    let listener = native_endpoint()
        .bind(&name, PeerPolicy::SameUser)
        .expect("bind");
    let agent = agent(listener);
    let view = next_in(&views, "signed_out");
    assert_eq!(view.email, None);

    let view = account
        .sign_in("ana@example.com".to_owned())
        .expect("link sent");
    assert_eq!(view.state, "signing_in");
    assert_eq!(view.email.as_deref(), Some("ana@example.com"));
    assert_eq!(*agent.emails.lock().expect("lock"), ["ana@example.com"]);
    let refused = account.sign_in("bad".to_owned()).expect_err("refused");
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        ("invalid", "invalid_email")
    );

    // The agent's word comes as an event.
    let writer = agent
        .writer
        .lock()
        .expect("lock")
        .clone()
        .expect("connected");
    writer
        .push(EventBody::AccountChanged {
            account: AccountInfo {
                last_sync: Some(Timestamp(5_000)),
                ..info(AccountState::SignedIn, Some("ana@example.com"))
            },
        })
        .expect("pushed");
    let view = next_in(&views, "signed_in");
    assert_eq!(view.last_sync, Some(5_000));
    assert_eq!(account.view(), view);
    assert_eq!(account.sync_now().expect("done"), view);

    // The agent goes: unavailable again.
    writer.shutdown();
    next_in(&views, "unavailable");
    account.stop();
}
