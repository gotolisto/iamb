//! What the sync process keeps in its own private folder between runs: a sign-in whose link is on
//! its way (ADR-0036 point 7) and the last round's outcome. Android stops the process freely, so
//! neither can live only in memory. The tokens are not here: the Kotlin vault keeps them encrypted
//! (point 8).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A sign-in waiting for its link: the PKCE verifier, the address the link went to, and when the
/// link stops being good.
#[derive(Clone, Serialize, Deserialize)]
pub struct PendingSignIn {
    pub verifier: String,
    pub email: String,
    pub expires_at_ms: i64,
}

impl std::fmt::Debug for PendingSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingSignIn")
            .field("verifier", &"[redacted]")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

/// The last round's outcome.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRound {
    /// When the last round that finished ended, Unix milliseconds.
    pub last_sync_ms: Option<i64>,
    /// Why the last round did not finish, as a short code, or nothing.
    pub problem: Option<String>,
}

/// The files of the sync process's state.
#[derive(Debug, Clone)]
pub struct StateDir {
    dir: PathBuf,
}

impl StateDir {
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn sign_in_path(&self) -> PathBuf {
        self.dir.join("sign-in.json")
    }

    fn round_path(&self) -> PathBuf {
        self.dir.join("last-round.json")
    }

    /// The waiting sign-in, if there is one and its link is still good at `now_ms`.
    pub fn pending(&self, now_ms: i64) -> Option<PendingSignIn> {
        read::<PendingSignIn>(&self.sign_in_path()).filter(|p| p.expires_at_ms > now_ms)
    }

    pub fn set_pending(&self, pending: Option<&PendingSignIn>) -> io::Result<()> {
        match pending {
            Some(p) => write(&self.dir, &self.sign_in_path(), p),
            None => remove(&self.sign_in_path()),
        }
    }

    pub fn last_round(&self) -> LastRound {
        read(&self.round_path()).unwrap_or_default()
    }

    pub fn set_last_round(&self, round: &LastRound) -> io::Result<()> {
        write(&self.dir, &self.round_path(), round)
    }

    pub fn clear_last_round(&self) -> io::Result<()> {
        remove(&self.round_path())
    }
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Writes `value` next to `path` and renames it into place, so a stopped process leaves the old
/// file or the new one, never half of one.
fn write<T: Serialize>(dir: &Path, path: &Path, value: &T) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string(value).map_err(io::Error::other)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_sign_in_lasts_until_its_link_expires() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = StateDir::new(dir.path().join("sync"));
        assert!(state.pending(0).is_none());
        let p = PendingSignIn {
            verifier: "v".into(),
            email: "ana@example.com".into(),
            expires_at_ms: 1_000,
        };
        state.set_pending(Some(&p)).expect("write");
        assert_eq!(state.pending(999).map(|p| p.verifier).as_deref(), Some("v"));
        assert!(state.pending(1_000).is_none());
        assert!(!format!("{p:?}").contains("\"v\""));
        state.set_pending(None).expect("remove");
        state.set_pending(None).expect("remove again");
        assert!(state.pending(0).is_none());
    }

    #[test]
    fn the_last_round_is_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = StateDir::new(dir.path().to_path_buf());
        assert_eq!(state.last_round(), LastRound::default());
        let round = LastRound {
            last_sync_ms: Some(5),
            problem: Some("network".into()),
        };
        state.set_last_round(&round).expect("write");
        assert_eq!(state.last_round(), round);
        state.clear_last_round().expect("clear");
        assert_eq!(state.last_round(), LastRound::default());
    }
}
