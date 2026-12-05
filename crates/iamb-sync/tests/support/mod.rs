//! A stand-in for the project's authentication service, and a browser that follows a link, for
//! the sign-in and account tests.

#![allow(dead_code, reason = "each test file uses part of it")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iamb_sync::http::{AuthClient, Project};
use sha2::{Digest, Sha256};

/// The address in the stand-in's access token.
pub const EMAIL: &str = "ana@example.com";

/// The stand-in's access token: a JWT whose payload carries [`EMAIL`].
#[must_use]
pub fn access_token() -> String {
    let part = |v: &str| URL_SAFE_NO_PAD.encode(v.as_bytes());
    format!(
        "{}.{}.signature",
        part(r#"{"alg":"HS256","typ":"JWT"}"#),
        part(&format!(
            r#"{{"sub":"u","email":"{EMAIL}","amr":[{{"method":"otp"}}]}}"#
        ))
    )
}

/// What the stand-in saw and how it answers.
#[derive(Default)]
pub struct Seen {
    pub challenge: Option<String>,
    pub redirect_to: Option<String>,
    pub email: Option<String>,
    pub otp_status: Option<u16>,
    /// Sign-outs, by scope.
    pub logouts: Vec<String>,
}

/// The authentication service's two calls, on a port of its own.
pub struct FakeAuth {
    pub url: String,
    pub seen: Arc<Mutex<Seen>>,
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
    #[must_use]
    pub fn start() -> Self {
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

    #[must_use]
    pub fn client(&self) -> AuthClient {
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
                format!(
                    r#"{{"access_token":"{}","refresh_token":"refresh","expires_in":3600}}"#,
                    access_token()
                ),
            )
        } else {
            (400, r#"{"error":"invalid_grant"}"#.to_owned())
        }
    } else if let Some(scope) = target.strip_prefix("/auth/v1/logout?scope=") {
        seen.lock().expect("lock").logouts.push(scope.to_owned());
        (204, String::new())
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
pub fn browse(url: &str) -> (u16, String) {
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
