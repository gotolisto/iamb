//! The keyboard's hook into the pure engine (Android quick test).
//!
//! An Android input method sees what the user types as a stream of characters and edits the text
//! field through an `InputConnection`. That is the same shape as the desktop service: characters
//! in, edits out. [`ImeEngine`] wraps [`iamb_core::engine::Engine`] and hands the Kotlin side a
//! small list of edits ([`ImeAction`]) after each key.
//!
//! The contract with the keyboard, the same as the desktop injector's (architecture §4.2): the
//! typed character is already in the field when `on_char` is called, so `DeleteBack(n)` counts the
//! abbreviation and the delimiter that are on screen.
//!
//! ```
//! use iamb_ffi::{ImeAction, ImeEngine, SnippetDef};
//!
//! let engine = ImeEngine::new(vec![SnippetDef { abbreviation: "brb".into(), body: "be right back".into() }])?;
//! engine.start_input("com.example.notes".into(), false);
//! let mut edits = Vec::new();
//! for ch in ["b", "r", "b", " "] {
//!     edits.extend(engine.on_char(ch.into()));
//! }
//! assert_eq!(edits[0], ImeAction::DeleteBack { count: 4 });
//! assert_eq!(edits[1], ImeAction::TypeText { text: "be right back".into() });
//! # Ok::<(), iamb_ffi::FfiError>(())
//! ```

use std::sync::{Arc, Mutex, PoisonError};

use iamb_core::datetime::LocalDateTime;
use iamb_core::engine::{
    Action, AppId, BoundaryKind, Engine, EngineSettings, Environment, Event, SecureState, Snapshot,
};
use iamb_core::model::{Abbreviation, Id, Snippet, SyncMeta, Timestamp};

uniffi::setup_scaffolding!();

/// A snippet as the keyboard's list holds it: an abbreviation and the text it expands to.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SnippetDef {
    /// What the user types.
    pub abbreviation: String,
    /// What it becomes (the template language applies).
    pub body: String,
}

/// An edit the keyboard makes to the text field, in order.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ImeAction {
    /// Delete this many characters before the caret (`deleteSurroundingText(count, 0)`).
    DeleteBack {
        /// How many.
        count: u32,
    },
    /// Insert text at the caret (`commitText(text, 1)`).
    TypeText {
        /// The text.
        text: String,
    },
    /// Move the caret left this many characters (the snippet's `{cursor}`).
    MoveCaretBack {
        /// How many.
        count: u32,
    },
}

/// A key that produced no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ImeBoundary {
    /// Enter.
    Enter,
    /// Any other key that ends the word without text (arrows, a tap that moves the caret).
    Other,
}

/// What can go wrong building the engine.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum FfiError {
    /// An abbreviation is empty or not allowed.
    BadAbbreviation(String),
}

impl std::error::Error for FfiError {}

impl std::fmt::Display for FfiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadAbbreviation(a) => write!(f, "bad abbreviation: {a}"),
        }
    }
}

struct Clock {
    now: LocalDateTime,
}

impl Environment for Clock {
    fn now(&self) -> LocalDateTime {
        self.now
    }
    fn clipboard_text(&self) -> Option<String> {
        None
    }
}

struct State {
    engine: Engine,
    clock: Clock,
    seq: u64,
}

/// The engine, for one keyboard.
#[derive(uniffi::Object)]
pub struct ImeEngine {
    state: Mutex<State>,
}

fn snapshot_of(snippets: &[SnippetDef]) -> Result<Snapshot, FfiError> {
    let mut built = Vec::with_capacity(snippets.len());
    for (i, def) in snippets.iter().enumerate() {
        let abbreviation = Abbreviation::new(def.abbreviation.as_str())
            .map_err(|_| FfiError::BadAbbreviation(def.abbreviation.clone()))?;
        let mut bytes = [0u8; 16];
        bytes[8..].copy_from_slice(&(i as u64 + 1).to_be_bytes());
        built.push(Snippet::new_defaults(
            SyncMeta::new(Id::from_bytes(bytes), Timestamp(0)),
            Id::from_bytes([0; 16]),
            abbreviation,
            "",
            def.body.as_str(),
            None,
        ));
    }
    Ok(Snapshot::build(built, EngineSettings::default()))
}

fn to_ime(actions: Vec<Action>) -> Vec<ImeAction> {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    actions
        .into_iter()
        .filter_map(|a| match a {
            Action::DeleteBack(n) => Some(ImeAction::DeleteBack { count: count(n) }),
            Action::TypeText { text, .. } => Some(ImeAction::TypeText { text }),
            // Rich snippets paste through the clipboard on desktop; the keyboard types the plain text.
            Action::Paste { plain, .. } => Some(ImeAction::TypeText { text: plain }),
            Action::MoveCaretBack(n) => Some(ImeAction::MoveCaretBack { count: count(n) }),
            // Fill-in forms, waits, key presses and bookkeeping come in later steps.
            _ => None,
        })
        .collect()
}

// The generated bindings hand every argument over by value; that is the contract, not a choice.
#[allow(clippy::needless_pass_by_value)]
#[uniffi::export]
impl ImeEngine {
    /// Builds an engine over these snippets. The engine starts suspended: call [`Self::start_input`]
    /// when a text field gets the keyboard.
    ///
    /// # Errors
    /// An abbreviation the model does not allow.
    ///
    /// # Panics
    /// Never: the start date it sets is a valid date.
    #[uniffi::constructor]
    pub fn new(snippets: Vec<SnippetDef>) -> Result<Arc<Self>, FfiError> {
        let epoch = LocalDateTime::new(1970, 1, 1, 0, 0, 0).expect("valid date");
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                engine: Engine::new(snapshot_of(&snippets)?),
                clock: Clock { now: epoch },
                seq: 0,
            }),
        }))
    }

    /// Replaces the snippets (after an edit or a sync). Typing in progress is kept.
    ///
    /// # Errors
    /// An abbreviation the model does not allow.
    pub fn set_snippets(&self, snippets: Vec<SnippetDef>) -> Result<(), FfiError> {
        let snapshot = snapshot_of(&snippets)?;
        let mut s = self.lock();
        let State { engine, clock, .. } = &mut *s;
        engine.handle(Event::SnapshotChanged(snapshot), clock);
        Ok(())
    }

    /// The phone's local time, for `{date}` and `{time}`. Call it at `start_input`.
    pub fn set_local_time(&self, year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) {
        if let Ok(now) = LocalDateTime::new(year, month, day, hour, minute, second) {
            self.lock().clock.now = now;
        }
    }

    /// A text field got the keyboard (`onStartInput`). `secure` is true for a password field
    /// (the field's input type says so): nothing is matched or kept there.
    pub fn start_input(&self, app: String, secure: bool) {
        let mut s = self.lock();
        let State { engine, clock, .. } = &mut *s;
        engine.handle(Event::FocusChanged(AppId(app)), clock);
        let verdict = if secure {
            SecureState::Secure
        } else {
            SecureState::Normal
        };
        engine.handle(Event::SecureState(verdict), clock);
    }

    /// The keyboard stopped (`onFinishInput`): nothing is matched until the next `start_input`.
    pub fn finish_input(&self) {
        let mut s = self.lock();
        let State { engine, clock, .. } = &mut *s;
        engine.handle(Event::SecureState(SecureState::Unknown), clock);
    }

    /// The user typed this character; it is already in the field. `ch` must be exactly one
    /// character; anything else is ignored.
    pub fn on_char(&self, ch: String) -> Vec<ImeAction> {
        let mut chars = ch.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Vec::new();
        };
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        let State { engine, clock, .. } = &mut *s;
        to_ime(engine.handle(Event::char(c, seq), clock))
    }

    /// The user pressed Backspace; the keyboard has already deleted the character.
    pub fn on_backspace(&self) -> Vec<ImeAction> {
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        let State { engine, clock, .. } = &mut *s;
        to_ime(engine.handle(Event::Backspace { seq }, clock))
    }

    /// A key that produced no text.
    pub fn on_boundary(&self, kind: ImeBoundary) -> Vec<ImeAction> {
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        let kind = match kind {
            ImeBoundary::Enter => BoundaryKind::Enter,
            ImeBoundary::Other => BoundaryKind::Other,
        };
        let State { engine, clock, .. } = &mut *s;
        to_ime(engine.handle(Event::Boundary { kind, seq }, clock))
    }
}

impl ImeEngine {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // A panic in one call must not brick the keyboard.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(pairs: &[(&str, &str)]) -> Arc<ImeEngine> {
        let defs = pairs
            .iter()
            .map(|(a, b)| SnippetDef {
                abbreviation: (*a).into(),
                body: (*b).into(),
            })
            .collect();
        ImeEngine::new(defs).expect("engine")
    }

    /// Types `text` the way the keyboard does: one `on_char` per character.
    fn type_text(e: &ImeEngine, text: &str) -> Vec<ImeAction> {
        text.chars()
            .flat_map(|c| e.on_char(c.to_string()))
            .collect()
    }

    #[test]
    fn expands_an_abbreviation_at_the_delimiter() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        assert_eq!(
            type_text(&e, "brb "),
            vec![
                ImeAction::DeleteBack { count: 4 },
                ImeAction::TypeText {
                    text: "be right back".into()
                },
                ImeAction::TypeText { text: " ".into() },
            ]
        );
    }

    #[test]
    fn nothing_before_input_starts_and_nothing_in_a_password_field() {
        let e = engine(&[("brb", "be right back")]);
        assert!(
            type_text(&e, "brb ").is_empty(),
            "suspended until start_input"
        );
        e.start_input("bank".into(), true);
        assert!(
            type_text(&e, "brb ").is_empty(),
            "a password field is never matched"
        );
        e.start_input("notes".into(), false);
        assert!(!type_text(&e, "brb ").is_empty());
    }

    #[test]
    fn finish_input_stops_matching() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        e.finish_input();
        assert!(type_text(&e, "brb ").is_empty());
    }

    #[test]
    fn backspace_keeps_the_buffer_honest() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        type_text(&e, "brx");
        e.on_backspace();
        let out = type_text(&e, "b ");
        assert_eq!(out[0], ImeAction::DeleteBack { count: 4 });
    }

    #[test]
    fn enter_counts_as_a_boundary_not_a_delimiter_by_default() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        type_text(&e, "brb");
        assert!(e.on_boundary(ImeBoundary::Enter).is_empty());
        assert!(
            type_text(&e, " ").is_empty(),
            "the buffer was cleared by Enter"
        );
    }

    #[test]
    fn a_cursor_marker_moves_the_caret() {
        let e = engine(&[("sig", "Best,{cursor} Ana")]);
        e.start_input("mail".into(), false);
        let out = type_text(&e, "sig ");
        assert!(
            out.iter()
                .any(|a| matches!(a, ImeAction::MoveCaretBack { count } if *count > 0)),
            "{out:?}"
        );
    }

    #[test]
    fn today_expands_with_the_phone_time() {
        let e = engine(&[("dd", "{date}")]);
        e.set_local_time(2026, 12, 1, 9, 30, 0);
        e.start_input("notes".into(), false);
        let out = type_text(&e, "dd ");
        assert!(
            out.contains(&ImeAction::TypeText {
                text: "2026-12-01".into()
            }),
            "{out:?}"
        );
    }

    #[test]
    fn one_character_at_a_time_only() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        assert!(e.on_char("ab".into()).is_empty());
        assert!(e.on_char(String::new()).is_empty());
    }

    #[test]
    fn a_bad_abbreviation_is_an_error_not_a_panic() {
        let defs = vec![SnippetDef {
            abbreviation: String::new(),
            body: "x".into(),
        }];
        assert!(matches!(
            ImeEngine::new(defs),
            Err(FfiError::BadAbbreviation(_))
        ));
    }

    #[test]
    fn set_snippets_takes_effect_for_the_next_character() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        e.set_snippets(vec![SnippetDef {
            abbreviation: "omw".into(),
            body: "on my way".into(),
        }])
        .expect("set");
        assert!(type_text(&e, "brb ").is_empty());
        assert!(!type_text(&e, "omw ").is_empty());
    }
}
