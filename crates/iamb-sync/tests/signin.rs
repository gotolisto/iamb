//! The sign-in of ADR-0020 end to end against a stand-in for the authentication service: the
//! request for a link carries a PKCE challenge and the loopback address; the browser comes back
//! with a code; the code and the verifier are traded for tokens, and the stand-in accepts the
//! verifier only if its SHA-256 is the challenge it was sent.

mod support;

use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use iamb_sync::signin::{self, SignInError};
use support::{FakeAuth, access_token, browse};

#[test]
fn the_link_brings_a_code_and_the_verifier_unlocks_it() {
    let auth = FakeAuth::start();
    let client = auth.client();
    let pending = signin::begin(&client, "  ana@example.com ").expect("link sent");
    let back = auth
        .seen
        .lock()
        .expect("lock")
        .redirect_to
        .clone()
        .expect("redirect");
    assert_eq!(back, pending.redirect_url());
    assert!(back.starts_with("http://127.0.0.1:"), "{back}");
    assert_eq!(
        auth.seen.lock().expect("lock").email.as_deref(),
        Some("ana@example.com")
    );
    let browser = std::thread::spawn(move || {
        // A stray request first: answered "not found", and the wait goes on.
        let (status, _) = browse(&format!("{}/nope", back.rsplit_once('/').expect("path").0));
        assert_eq!(status, 404);
        browse(&format!("{back}?code=the-code"))
    });
    let cancel = AtomicBool::new(false);
    let tokens = pending.finish(&client, &cancel, 1_000).expect("signed in");
    assert_eq!(tokens.access_token, access_token());
    assert_eq!(tokens.refresh_token, "refresh");
    assert_eq!(tokens.expires_at, 4_600);
    let (status, page) = browser.join().expect("browser");
    assert_eq!(status, 200);
    assert!(page.contains("You're signed in"), "{page}");
}

#[test]
fn a_code_from_elsewhere_is_refused_by_the_exchange() {
    let auth = FakeAuth::start();
    let client = auth.client();
    let pending = signin::begin(&client, "ana@example.com").expect("link sent");
    let back = pending.redirect_url();
    let browser = std::thread::spawn(move || browse(&format!("{back}?code=forged")));
    let cancel = AtomicBool::new(false);
    assert_eq!(
        pending.finish(&client, &cancel, 0),
        Err(SignInError::CodeRefused)
    );
    browser.join().expect("browser");
}

#[test]
fn a_link_that_comes_back_without_a_code_ends_the_sign_in() {
    let auth = FakeAuth::start();
    let client = auth.client();
    let pending = signin::begin(&client, "ana@example.com").expect("link sent");
    let back = pending.redirect_url();
    let browser = std::thread::spawn(move || {
        browse(&format!(
            "{back}?error=access_denied&error_code=otp_expired"
        ))
    });
    let cancel = AtomicBool::new(false);
    assert_eq!(
        pending.finish(&client, &cancel, 0),
        Err(SignInError::LinkRefused)
    );
    let (status, page) = browser.join().expect("browser");
    assert_eq!(status, 200);
    assert!(page.contains("didn't sign you in"), "{page}");
}

#[test]
fn a_sign_in_can_be_cancelled_and_runs_out() {
    let auth = FakeAuth::start();
    let client = auth.client();
    let cancel = AtomicBool::new(true);
    let pending = signin::begin(&client, "ana@example.com").expect("link sent");
    assert_eq!(
        pending.finish(&client, &cancel, 0),
        Err(SignInError::Cancelled)
    );
    let cancel = AtomicBool::new(false);
    let pending = signin::begin(&client, "ana@example.com")
        .expect("link sent")
        .with_deadline(Instant::now() + Duration::from_millis(300));
    let back = pending.redirect_url();
    assert_eq!(
        pending.finish(&client, &cancel, 0),
        Err(SignInError::Expired)
    );
    // The listener is gone with the sign-in.
    let rest = back.strip_prefix("http://").expect("http");
    let host = rest.split_once('/').expect("path").0;
    assert!(TcpStream::connect(host).is_err(), "still listening");
}

#[test]
fn refusals_of_the_link_are_told_apart() {
    let auth = FakeAuth::start();
    let client = auth.client();
    assert_eq!(
        signin::begin(&client, "not an address").map(|_| ()),
        Err(SignInError::InvalidEmail)
    );
    assert!(
        auth.seen.lock().expect("lock").email.is_none(),
        "nothing sent for an invalid address"
    );
    auth.seen.lock().expect("lock").otp_status = Some(429);
    assert_eq!(
        signin::begin(&client, "ana@example.com").map(|_| ()),
        Err(SignInError::RateLimited)
    );
    auth.seen.lock().expect("lock").otp_status = Some(422);
    assert_eq!(
        signin::begin(&client, "ana@example.com").map(|_| ()),
        Err(SignInError::Refused)
    );
    auth.seen.lock().expect("lock").otp_status = Some(503);
    assert!(matches!(
        signin::begin(&client, "ana@example.com").map(|_| ()),
        Err(SignInError::Network(_))
    ));
}
