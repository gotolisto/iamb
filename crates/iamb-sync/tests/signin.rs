//! The sign-in of ADR-0020 end to end against a stand-in for the authentication service: the
//! request for a link carries a PKCE challenge and the loopback address; the browser comes back
//! with a code; the code and the verifier are traded for tokens, and the stand-in accepts the
//! verifier only if its SHA-256 is the challenge it was sent.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iamb_sync::http::{AuthClient, Project};
use iamb_sync::signin::{self, SignInError};
use sha2::{Digest, Sha256};

/// What the stand-in saw and how it answers.
#[derive(Default)]
struct Seen {
    challenge: Option<String>,
    redirect_to: Option<String>,
    email: Option<String>,
    otp_status: Option<u16>,
}

/// The authentication service's two calls, on a port of its own.
struct FakeAuth {
    url: String,
    seen: Arc<Mutex<Seen>>,
}

fn decode(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("hex"));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("utf-8")
}

impl FakeAuth {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let seen = Arc::new(Mutex::new(Seen::default()));
        let shared = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                serve(stream, &shared);
            }
        });
        Self { url, seen }
    }

    fn client(&self) -> AuthClient {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        AuthClient::new(
            agent,
            Project {
                url: self.url.clone(),
                public_key: "public".into(),
            },
        )
    }
}

fn serve(stream: TcpStream, seen: &Mutex<Seen>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("request line");
    let target = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).expect("header");
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).expect("body");
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    assert_eq!(headers.get("apikey").map(String::as_str), Some("public"));

    let (status, answer) = if let Some(query) = target.strip_prefix("/auth/v1/otp?") {
        let mut s = seen.lock().expect("lock");
        s.redirect_to = query.strip_prefix("redirect_to=").map(decode);
        s.challenge = body["code_challenge"].as_str().map(str::to_owned);
        s.email = body["email"].as_str().map(str::to_owned);
        assert_eq!(body["code_challenge_method"], "s256");
        assert_eq!(body["create_user"], true);
        (s.otp_status.unwrap_or(200), "{}".to_owned())
    } else if target == "/auth/v1/token?grant_type=pkce" {
        let s = seen.lock().expect("lock");
        let verifier = body["code_verifier"].as_str().unwrap_or_default();
        let hashed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        if body["auth_code"] == "the-code" && s.challenge.as_deref() == Some(hashed.as_str()) {
            (
                200,
                r#"{"access_token":"access","refresh_token":"refresh","expires_in":3600}"#
                    .to_owned(),
            )
        } else {
            (400, r#"{"error":"invalid_grant"}"#.to_owned())
        }
    } else {
        (404, "{}".to_owned())
    };
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{answer}",
        answer.len()
    );
}

/// What a browser does with an address: one `GET`, the status line and the body back.
fn browse(url: &str) -> (u16, String) {
    let rest = url.strip_prefix("http://").expect("http");
    let (host, path) = rest.split_once('/').expect("path");
    let mut s = TcpStream::connect(host).expect("connect");
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").expect("send");
    let mut text = String::new();
    s.read_to_string(&mut text).expect("read");
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or_default();
    (status, body.to_owned())
}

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
    assert_eq!(tokens.access_token, "access");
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
