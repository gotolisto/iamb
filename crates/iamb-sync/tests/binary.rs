//! The `iamb-sync` binary as the supervisor starts it: it serves the account endpoint while
//! signed out, with no network connection, and exits when its standard input (the supervisor's
//! lifeline) ends.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use iamb_ipc::{AccountState, Client, RequestBody, ResponseBody, Role, native_endpoint};
use iamb_platform::{EndpointKind, EndpointName, PeerPolicy};

fn agent() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_iamb-sync"));
    cmd.env_remove("IAMB_DATA_DIR")
        .env_remove("IAMB_PROJECT_URL")
        .env_remove("IAMB_PROJECT_KEY")
        .env("IAMB_TOKENS_IN_DATA_DIR", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

#[test]
fn it_serves_the_account_while_signed_out_and_ends_with_its_lifeline() {
    let data = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(data.path().join("sync")).expect("sync dir");
    // A project nobody answers at: signed out, the agent never calls it.
    std::fs::write(
        data.path().join("sync").join("project.json"),
        r#"{"url":"http://127.0.0.1:9","public_key":"public"}"#,
    )
    .expect("project");
    let mut child = agent()
        .arg("--data-dir")
        .arg(data.path())
        .arg("--lifeline-stdin")
        .stdin(Stdio::piped())
        .spawn()
        .expect("starts");

    let name = EndpointName::new(EndpointKind::Sync, data.path().join("run"));
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut ui = loop {
        match Client::connect(
            native_endpoint().as_ref(),
            &name,
            PeerPolicy::for_build(),
            Role::Ui,
            "test",
            Duration::from_secs(5),
        ) {
            Ok(c) => break c,
            Err(e) => {
                assert!(Instant::now() < deadline, "no account endpoint: {e}");
                assert!(child.try_wait().expect("wait").is_none(), "the agent ended");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    match ui.call(RequestBody::AccountStatus {}).expect("answered") {
        ResponseBody::Account { account } => assert_eq!(account.state, AccountState::SignedOut),
        other => panic!("{other:?}"),
    }

    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("still running after its lifeline ended");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "{status}");
}

#[test]
fn without_a_data_directory_it_is_a_usage_error() {
    let status = agent().stdin(Stdio::null()).status().expect("runs");
    assert_eq!(status.code(), Some(64));
}
