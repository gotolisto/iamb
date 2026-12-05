//! The live channel for the phone (ADR-0036 point 4): while a screen of the app is open, the
//! `:sync` process holds the account's feed channel (architecture §6.6) and runs a round when
//! it says something changed. With the app closed there is no channel; a push wakes the phone
//! instead (point 5).
//!
//! [`LiveLink`] reconnects by itself on the desktop's schedule (`iamb_sync::schedule`: a short
//! backoff that grows, a longer wait when the project's connections are used up) and renews the
//! access token it joined with before it runs out. Kotlin only loops on [`LiveLink::next`].

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iamb_sync::account::user_of;
use iamb_sync::http::{Project, rustls_config};
use iamb_sync::realtime::{Event, LiveChannel};
use iamb_sync::schedule::{Schedule, SplitMix};

use crate::{SyncAgent, SyncError, now_secs};

/// Renew the channel's access token this long before it runs out, in seconds.
const RENEW_BEFORE_SECS: i64 = 120;

/// What [`LiveLink::next`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LiveEvent {
    /// Joined: run a round, for what changed while there was no channel.
    Up,
    /// Something the account can read changed: run a round.
    Changed,
    /// The channel dropped or could not be opened; the link tries again after a wait.
    Down,
    /// Nothing happened within the wait.
    Idle,
    /// Closed, or the phone is signed out: stop calling `next`.
    Stopped,
}

/// The account's live channel, reconnecting by itself. One caller at a time; [`Self::stop`]
/// from another thread waits for the `next` in progress.
#[derive(uniffi::Object)]
pub struct LiveLink {
    agent: Arc<SyncAgent>,
    project: Project,
    tls: Arc<rustls::ClientConfig>,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for LiveLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveLink").finish_non_exhaustive()
    }
}

struct Inner {
    channel: Option<LiveChannel>,
    /// When the access token the channel joined with runs out (seconds since 1970).
    expires_at: i64,
    schedule: Schedule,
    jitter: SplitMix,
    started: Instant,
    closed: bool,
}

impl Inner {
    fn ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn down(&mut self, full: bool) {
        if let Some(ch) = self.channel.take() {
            ch.close();
        }
        let now = self.ms();
        self.schedule.channel_down(now, full, &mut self.jitter);
    }
}

impl LiveLink {
    pub(crate) fn new(agent: Arc<SyncAgent>, project: Project) -> Result<Self, SyncError> {
        let tls = rustls_config().map_err(SyncError::Failed)?;
        let seed = u64::try_from(crate::now_ms()).unwrap_or(1);
        Ok(Self {
            agent,
            project,
            tls,
            inner: Mutex::new(Inner {
                channel: None,
                expires_at: 0,
                schedule: Schedule::new(),
                jitter: SplitMix(seed),
                started: Instant::now(),
                closed: false,
            }),
        })
    }

    fn connect(&self, s: &mut Inner) -> LiveEvent {
        let tokens = match self.agent.fresh_tokens(RENEW_BEFORE_SECS) {
            Ok(t) => t,
            Err(SyncError::SignedOut | SyncError::NotConfigured) => {
                s.closed = true;
                return LiveEvent::Stopped;
            }
            // No network, or a session that ended (the next round says so and signs out).
            Err(_) => {
                s.down(false);
                return LiveEvent::Down;
            }
        };
        let Some(user) = user_of(&tokens.access_token) else {
            s.closed = true;
            return LiveEvent::Stopped;
        };
        if let Ok(ch) = LiveChannel::connect(
            &self.project,
            Arc::clone(&self.tls),
            &tokens.access_token,
            &user,
        ) {
            s.channel = Some(ch);
            s.expires_at = tokens.expires_at;
            LiveEvent::Idle
        } else {
            s.down(false);
            LiveEvent::Down
        }
    }
}

#[uniffi::export]
impl LiveLink {
    /// Waits up to `wait_ms` for something to happen on the channel, connecting or reconnecting
    /// when it is time to.
    pub fn next(&self, wait_ms: u64) -> LiveEvent {
        let wait = Duration::from_millis(wait_ms);
        let mut s = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if s.closed {
            return LiveEvent::Stopped;
        }
        if s.channel.is_none() {
            let now = s.ms();
            let at = s.schedule.reconnect_at.unwrap_or(0);
            if at > now {
                let pause = Duration::from_millis(at - now).min(wait);
                std::thread::sleep(pause);
                if s.ms() < at {
                    return LiveEvent::Idle;
                }
            }
            match self.connect(&mut s) {
                LiveEvent::Idle => {}
                other => return other,
            }
        }
        if s.expires_at <= now_secs().saturating_add(RENEW_BEFORE_SECS) {
            match self.agent.fresh_tokens(RENEW_BEFORE_SECS) {
                Ok(t) => {
                    let renewed = s
                        .channel
                        .as_mut()
                        .is_some_and(|ch| ch.renew(&t.access_token).is_ok());
                    if !renewed {
                        s.down(false);
                        return LiveEvent::Down;
                    }
                    s.expires_at = t.expires_at;
                }
                Err(SyncError::SignedOut) => {
                    if let Some(ch) = s.channel.take() {
                        ch.close();
                    }
                    s.closed = true;
                    return LiveEvent::Stopped;
                }
                Err(_) => {
                    s.down(false);
                    return LiveEvent::Down;
                }
            }
        }
        let Some(ch) = s.channel.as_mut() else {
            return LiveEvent::Down;
        };
        match ch.next(wait) {
            Event::Up => {
                let now = s.ms();
                s.schedule.channel_up(now);
                LiveEvent::Up
            }
            Event::Poke { .. } => LiveEvent::Changed,
            Event::Idle => LiveEvent::Idle,
            e @ (Event::Down | Event::Full) => {
                s.down(e == Event::Full);
                LiveEvent::Down
            }
        }
    }

    /// Closes the channel; `next` answers [`LiveEvent::Stopped`] from now on. (Not `close`: the
    /// Kotlin object has that already, to free the Rust side.)
    pub fn stop(&self) {
        let mut s = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ch) = s.channel.take() {
            ch.close();
        }
        s.closed = true;
    }
}
