//! Signing in (ADR-0020, `docs/sync-design.md` §3.1): an email link, the authorization-code flow
//! with PKCE, and a loopback address the browser comes back to.
//!
//! 1. The person types their email address in the app. An address is not a credential: no
//!    password, code or token passes through the UI host or the service.
//! 2. [`begin`] opens a listener on `127.0.0.1` at a port the system picks, under a path with 128
//!    random bits, and asks the authentication service to email a sign-in link
//!    ([`AuthClient::send_magic_link`]) carrying the PKCE challenge and that address.
//! 3. The person opens the link **on the same computer**. The authentication service checks it and
//!    sends the browser to the loopback address with a one-time `code`.
//! 4. [`Pending::finish`] answers the browser with a short page, and trades the code and the PKCE
//!    verifier for the session's tokens ([`AuthClient::exchange_code`]). Only this process ever
//!    holds the verifier, so a code read by anyone else is worth nothing.
//!
//! The listener exists only while a sign-in waits: until the link is used, the sign-in is
//! cancelled, or [`SIGN_IN_WINDOW`] has passed. A request to any other path is answered "not found"
//! and the wait goes on.
//!
//! On Android the link comes back to an address the app owns instead of a listener
//! ([`request_link`], [`code_in`], ADR-0036 point 7): the mail app would have the listening process
//! stopped.
//!
//! The project must allow `http://127.0.0.1:*/**` as a redirect address (Authentication, URL
//! Configuration). Nothing here logs the address, the code or a token.

use std::fmt::{self, Write as _};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::api::CallError;
use crate::auth::Tokens;
use crate::http::{AuthClient, LinkRefusal};

/// How long a sign-in waits for its link to be opened.
pub const SIGN_IN_WINDOW: Duration = Duration::from_mins(15);

/// How long the browser has to send its request once it has connected.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// The longest request head read from the browser.
const MAX_REQUEST: usize = 8 * 1024;

/// Why a sign-in did not end with a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInError {
    /// The address is not an email address.
    InvalidEmail,
    /// The authentication service sent too many emails lately; try again later.
    RateLimited,
    /// The authentication service refused to send a link to this address.
    Refused,
    /// The service could not be reached, or answered something else.
    Network(CallError),
    /// The link came back without a code: it had expired, or was used already.
    LinkRefused,
    /// The code was not accepted in exchange for a session.
    CodeRefused,
    /// The person cancelled the sign-in.
    Cancelled,
    /// The link was not opened within [`SIGN_IN_WINDOW`].
    Expired,
    /// The loopback address could not be opened.
    Listener(String),
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEmail => f.write_str("not an email address"),
            Self::RateLimited => f.write_str("too many sign-in emails; try again later"),
            Self::Refused => f.write_str("the sign-in email was refused"),
            Self::Network(e) => write!(f, "no answer: {e}"),
            Self::LinkRefused => f.write_str("the link had expired or was used already"),
            Self::CodeRefused => f.write_str("the sign-in code was not accepted"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Expired => f.write_str("the link was not opened in time"),
            Self::Listener(e) => write!(f, "the sign-in address could not be opened: {e}"),
        }
    }
}

impl std::error::Error for SignInError {}

impl SignInError {
    /// A short code for the UI and the log, without anything the person typed.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidEmail => "invalid_email",
            Self::RateLimited => "rate_limited",
            Self::Refused => "refused",
            Self::Network(_) => "network",
            Self::LinkRefused => "link_refused",
            Self::CodeRefused => "code_refused",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
            Self::Listener(_) => "listener",
        }
    }
}

/// A PKCE verifier and its S256 challenge (RFC 7636).
pub struct Pkce {
    verifier: String,
    challenge: String,
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pkce([redacted])")
    }
}

impl Pkce {
    /// A fresh pair from 32 bytes of the system's random source.
    ///
    /// # Errors
    ///
    /// The system's random source failed.
    pub fn new() -> io::Result<Self> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let pkce = Self::from_bytes(&bytes);
        std::hint::black_box(&mut bytes).fill(0);
        Ok(pkce)
    }

    /// The pair for these bytes: the verifier is their base64url form (43 characters), the
    /// challenge the base64url form of the verifier's SHA-256.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }

    /// The challenge, sent with the request for a link.
    #[must_use]
    pub fn challenge(&self) -> &str {
        &self.challenge
    }

    /// The verifier, sent only with the code it unlocks.
    #[must_use]
    pub fn verifier(&self) -> &str {
        &self.verifier
    }
}

/// A plausible email address: one `@` with something on each side, a dot in the domain, no
/// whitespace or control character, at most 254 characters. The authentication service decides
/// the rest.
#[must_use]
pub fn plausible_email(email: &str) -> bool {
    if email.len() > 254 || email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let mut parts = email.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

/// The listener the browser comes back to.
pub struct Loopback {
    listener: TcpListener,
    path: String,
    port: u16,
}

impl fmt::Debug for Loopback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loopback")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// What came back to the loopback address.
enum Arrival {
    Code(String),
    NoCode,
    Elsewhere,
}

impl Loopback {
    /// Listens on `127.0.0.1` at a port the system picks, under a random path.
    ///
    /// # Errors
    ///
    /// The address could not be opened, or the random source failed.
    pub fn open() -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(|e| io::Error::other(e.to_string()))?;
        let path = format!("/signed-in/{}", URL_SAFE_NO_PAD.encode(secret));
        Ok(Self {
            listener,
            path,
            port,
        })
    }

    /// The address the link sends the browser to.
    #[must_use]
    pub fn redirect_url(&self) -> String {
        format!("http://127.0.0.1:{}{}", self.port, self.path)
    }

    /// Waits for the browser to bring a code, until `deadline` or until `cancel` is set.
    ///
    /// # Errors
    ///
    /// [`SignInError::LinkRefused`], [`SignInError::Cancelled`], [`SignInError::Expired`].
    pub fn wait(&self, deadline: Instant, cancel: &AtomicBool) -> Result<String, SignInError> {
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(SignInError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(SignInError::Expired);
            }
            match self.listener.accept() {
                Ok((stream, _)) => match self.serve(stream) {
                    Arrival::Code(code) => return Ok(code),
                    Arrival::NoCode => return Err(SignInError::LinkRefused),
                    Arrival::Elsewhere => {}
                },
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    /// Reads one request and answers it.
    fn serve(&self, mut stream: TcpStream) -> Arrival {
        if stream.set_nonblocking(false).is_err()
            || stream.set_read_timeout(Some(REQUEST_TIMEOUT)).is_err()
        {
            return Arrival::Elsewhere;
        }
        let Some(target) = read_target(&mut stream) else {
            respond(&mut stream, "400 Bad Request", NOT_FOUND_PAGE);
            return Arrival::Elsewhere;
        };
        let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
        if path != self.path {
            respond(&mut stream, "404 Not Found", NOT_FOUND_PAGE);
            return Arrival::Elsewhere;
        }
        match query_value(query, "code") {
            Some(code) if !code.is_empty() => {
                respond(&mut stream, "200 OK", SIGNED_IN_PAGE);
                Arrival::Code(code)
            }
            _ => {
                respond(&mut stream, "200 OK", LINK_REFUSED_PAGE);
                Arrival::NoCode
            }
        }
    }
}

/// The target of a `GET` request (`/path?query`), or `None` for anything else.
fn read_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    while !head.windows(2).any(|w| w == b"\r\n") {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&buf[..n]);
        if head.len() > MAX_REQUEST {
            return None;
        }
    }
    let line = head.split(|&b| b == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim_end();
    let mut words = line.split(' ');
    let (Some("GET"), Some(target), Some(version)) = (words.next(), words.next(), words.next())
    else {
        return None;
    };
    version.starts_with("HTTP/1.").then(|| target.to_owned())
}

/// The decoded value of `name` in a query string.
fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == name).then(|| percent_decode(v))
    })
}

/// `%XX` and `+` decoded; an invalid escape is kept as written.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(b);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every byte outside the unreserved set of RFC 3986 as `%XX`.
#[must_use]
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

const SIGNED_IN_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>Iamb: signed in</title></head><body style=\"font-family:system-ui,sans-serif;\
max-width:32rem;margin:4rem auto;padding:0 1rem\"><h1>You're signed in</h1>\
<p>You can close this tab and go back to Iamb.</p></body></html>";

const LINK_REFUSED_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>Iamb: link not accepted</title></head><body style=\"font-family:system-ui,sans-serif;\
max-width:32rem;margin:4rem auto;padding:0 1rem\"><h1>This link didn't sign you in</h1>\
<p>It may have expired or been used already. Go back to Iamb and ask for a new link.</p>\
</body></html>";

const NOT_FOUND_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>Not found</title></head><body><p>Not found.</p></body></html>";

/// A sign-in whose link has been sent.
#[derive(Debug)]
pub struct Pending {
    loopback: Loopback,
    pkce: Pkce,
    deadline: Instant,
}

/// Opens the loopback address and asks for a link to `email`.
///
/// # Errors
///
/// [`SignInError::InvalidEmail`], [`SignInError::Listener`], and the refusals of
/// [`AuthClient::send_magic_link`].
pub fn begin(auth: &AuthClient, email: &str) -> Result<Pending, SignInError> {
    let email = email.trim();
    if !plausible_email(email) {
        return Err(SignInError::InvalidEmail);
    }
    let loopback = Loopback::open().map_err(|e| SignInError::Listener(e.kind().to_string()))?;
    let pkce = request_link(auth, email, &loopback.redirect_url())?;
    Ok(Pending {
        loopback,
        pkce,
        deadline: Instant::now() + SIGN_IN_WINDOW,
    })
}

/// Asks for a link to `email` that comes back to `redirect_to`, an address the app owns without
/// listening on it: on Android, `com.gotolisto.iamb:/sign-in` ([ADR-0036](../../../docs/decisions/0036-android-sync.md)
/// point 7). The caller keeps the returned pair's verifier until the link comes back, and trades
/// the [`code_in`] that address for the session's tokens with [`AuthClient::exchange_code`].
///
/// # Errors
///
/// [`SignInError::InvalidEmail`], [`SignInError::Listener`] when the system's random source failed,
/// and the refusals of [`AuthClient::send_magic_link`].
pub fn request_link(
    auth: &AuthClient,
    email: &str,
    redirect_to: &str,
) -> Result<Pkce, SignInError> {
    let email = email.trim();
    if !plausible_email(email) {
        return Err(SignInError::InvalidEmail);
    }
    let pkce = Pkce::new().map_err(|e| SignInError::Listener(e.kind().to_string()))?;
    auth.send_magic_link(email, redirect_to, pkce.challenge())
        .map_err(|r| match r {
            LinkRefusal::RateLimited => SignInError::RateLimited,
            LinkRefusal::Refused => SignInError::Refused,
            LinkRefusal::Failed(e) => SignInError::Network(e),
        })?;
    Ok(pkce)
}

/// The one-time code in the address a link came back to (`…/sign-in?code=…`).
///
/// # Errors
///
/// [`SignInError::LinkRefused`] when it has none: the authentication service sends the browser
/// back with an error instead when the link had expired or was used already.
pub fn code_in(url: &str) -> Result<String, SignInError> {
    let query = url.split_once('?').map_or("", |(_, q)| q);
    let query = query.split_once('#').map_or(query, |(q, _)| q);
    match query_value(query, "code") {
        Some(code) if !code.is_empty() => Ok(code),
        _ => Err(SignInError::LinkRefused),
    }
}

impl Pkce {
    /// The pair whose verifier is `verifier`, kept while a link was on its way (Android keeps it in
    /// the sync process's private files so a sign-in survives the process being stopped).
    #[must_use]
    pub fn from_verifier(verifier: String) -> Self {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

impl Pending {
    /// Waits for the link to be opened and trades its code for the session's tokens.
    ///
    /// # Errors
    ///
    /// The errors of [`Loopback::wait`], [`SignInError::CodeRefused`] and
    /// [`SignInError::Network`].
    pub fn finish(
        self,
        auth: &AuthClient,
        cancel: &AtomicBool,
        now_secs: i64,
    ) -> Result<Tokens, SignInError> {
        let code = self.loopback.wait(self.deadline, cancel)?;
        auth.exchange_code(&code, self.pkce.verifier(), now_secs)
    }

    /// Waits until `deadline` instead of the end of [`SIGN_IN_WINDOW`] (tests).
    #[must_use]
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = deadline;
        self
    }

    /// The address the browser comes back to (tests).
    #[must_use]
    pub fn redirect_url(&self) -> String {
        self.loopback.redirect_url()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Pkce, SignInError, code_in, percent_decode, percent_encode, plausible_email, query_value,
    };

    #[test]
    fn the_code_is_read_from_the_app_address() {
        assert_eq!(
            code_in("com.gotolisto.iamb:/sign-in?code=ab%2Fc").as_deref(),
            Ok("ab/c")
        );
        assert_eq!(
            code_in("com.gotolisto.iamb:/sign-in?x=1&code=k#frag").as_deref(),
            Ok("k")
        );
        assert_eq!(
            code_in("com.gotolisto.iamb:/sign-in?error=access_denied&error_description=expired"),
            Err(SignInError::LinkRefused)
        );
        assert_eq!(
            code_in("com.gotolisto.iamb:/sign-in?code="),
            Err(SignInError::LinkRefused)
        );
        assert_eq!(
            code_in("com.gotolisto.iamb:/sign-in"),
            Err(SignInError::LinkRefused)
        );
    }

    #[test]
    fn a_kept_verifier_gives_the_same_challenge() {
        let fresh = Pkce::from_bytes(&[7; 32]);
        let kept = Pkce::from_verifier(fresh.verifier().to_owned());
        assert_eq!(kept.challenge(), fresh.challenge());
    }

    #[test]
    fn the_challenge_is_the_rfc_7636_example() {
        // RFC 7636, appendix B: the verifier and challenge for these 32 bytes.
        let bytes: [u8; 32] = [
            116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212,
            37, 77, 105, 214, 191, 240, 91, 88, 5, 88, 83, 132, 141, 121,
        ];
        let p = Pkce::from_bytes(&bytes);
        assert_eq!(p.verifier(), "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(p.challenge(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(format!("{p:?}"), "Pkce([redacted])");
    }

    #[test]
    fn fresh_pairs_differ() {
        let a = Pkce::new().expect("random");
        let b = Pkce::new().expect("random");
        assert_ne!(a.verifier(), b.verifier());
        assert_eq!(a.verifier().len(), 43);
    }

    #[test]
    fn plausible_addresses() {
        for ok in ["ana@example.com", "a.b+tag@mail.example.org"] {
            assert!(plausible_email(ok), "{ok}");
        }
        for bad in [
            "",
            "ana",
            "ana@",
            "@example.com",
            "ana@example",
            "ana@@example.com",
            "ana @example.com",
            "ana@example.com.",
            "ana@.example.com",
        ] {
            assert!(!plausible_email(bad), "{bad}");
        }
        assert!(!plausible_email(&format!(
            "{}@example.com",
            "a".repeat(250)
        )));
    }

    #[test]
    fn query_values_are_decoded() {
        assert_eq!(
            query_value("a=1&code=ab%2Fc%3D+d&x", "code").as_deref(),
            Some("ab/c= d")
        );
        assert_eq!(query_value("a=1", "code"), None);
        assert_eq!(query_value("code", "code").as_deref(), Some(""));
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%41"), "%zzA");
    }

    #[test]
    fn redirect_addresses_are_encoded() {
        assert_eq!(
            percent_encode("http://127.0.0.1:5/signed-in/a_b-c"),
            "http%3A%2F%2F127.0.0.1%3A5%2Fsigned-in%2Fa_b-c"
        );
    }

    #[test]
    fn error_codes_carry_no_detail() {
        let e = SignInError::Network(crate::api::CallError::Network("secret host".into()));
        assert_eq!(e.code(), "network");
    }
}
