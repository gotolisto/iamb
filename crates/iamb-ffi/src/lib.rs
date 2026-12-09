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
//! Two things the desktop injector does that the keyboard does not need, so this wrapper does them:
//! - **The injection markers.** The engine holds every later match until it hears that an
//!   expansion was typed. The keyboard applies the edits before it reads the next key, so the
//!   wrapper reports the expansion as started and finished as soon as it hands the edits over.
//! - **The check before deleting.** The keyboard does not see the user tap elsewhere in the field,
//!   so what the engine remembers can be stale. [`ImeAction::DeleteBack`] carries the text the
//!   engine expects right before the caret; the keyboard reads the field and skips the expansion
//!   when the field does not show it, instead of deleting the wrong characters.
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
//! assert_eq!(edits[0], ImeAction::DeleteBack { count: 4, expected: "brb ".into(), word_start: true });
//! assert_eq!(edits[1], ImeAction::TypeText { text: "be right back".into() });
//! # Ok::<(), iamb_ffi::FfiError>(())
//! ```

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use iamb_core::datetime::LocalDateTime;
use iamb_core::engine::{
    Action, AppId, BoundaryKind, Engine, EngineSettings, Environment, Event, SecureState, Snapshot,
};
use iamb_core::model::{Abbreviation, Id, Snippet, SyncMeta, Timestamp};

mod editing;
mod library;

pub use editing::{AbbreviationProblem, LibraryFolder, SaveOutcome, SnippetDetail, SnippetDraft};
pub use library::{ImportFormat, ImportResult, LibrarySnippet, SnippetLibrary};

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
    /// Delete this many characters (code points) before the caret
    /// (`deleteSurroundingTextInCodePoints(count, 0)`). Apply the group only if the text right
    /// before the caret is `expected` (compared ignoring case) and, when `word_start` is true, the
    /// character before that is not a letter or digit (or there is none). Otherwise skip the whole
    /// group and send [`ImeBoundary::Other`]: the caret moved without the engine knowing.
    DeleteBack {
        /// How many.
        count: u32,
        /// The abbreviation (and delimiter) as typed, as the engine expects it before the caret.
        /// Empty when it cannot tell; the keyboard then skips the group too.
        expected: String,
        /// The abbreviation only fires at the start of a word.
        word_start: bool,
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
    /// The library could not be opened, read or written (the message says why).
    Library(String),
    /// A library file could not be imported; nothing was written (the message says why).
    Import(String),
    /// What the call refers to is not in the library (deleted meanwhile, maybe on another device).
    NotFound(String),
}

impl std::error::Error for FfiError {}

impl std::fmt::Display for FfiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadAbbreviation(a) => write!(f, "bad abbreviation: {a}"),
            Self::Library(m) => write!(f, "library: {m}"),
            Self::Import(m) => write!(f, "import: {m}"),
            Self::NotFound(m) => write!(f, "not found: {m}"),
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

/// What the wrapper keeps about one snippet, by its id.
struct Known {
    abbreviation: String,
    word_start: bool,
}

struct State {
    engine: Engine,
    clock: Clock,
    seq: u64,
    known: HashMap<Id, Known>,
}

/// The engine, for one keyboard.
#[derive(uniffi::Object)]
pub struct ImeEngine {
    state: Mutex<State>,
}

/// The made-up id of the snippet at `index`: its position plus one, in the last 8 bytes.
fn id_of(index: usize) -> Id {
    let mut bytes = [0u8; 16];
    bytes[8..].copy_from_slice(&(index as u64 + 1).to_be_bytes());
    Id::from_bytes(bytes)
}

fn snapshot_of(snippets: &[SnippetDef]) -> Result<(Snapshot, HashMap<Id, Known>), FfiError> {
    let mut built = Vec::with_capacity(snippets.len());
    for (i, def) in snippets.iter().enumerate() {
        let abbreviation = Abbreviation::new(def.abbreviation.as_str())
            .map_err(|_| FfiError::BadAbbreviation(def.abbreviation.clone()))?;
        let snippet = Snippet::new_defaults(
            SyncMeta::new(id_of(i), Timestamp(0)),
            Id::from_bytes([0; 16]),
            abbreviation,
            "",
            def.body.as_str(),
            None,
        );
        built.push(snippet);
    }
    Ok(built_from(built, EngineSettings::default()))
}

/// The snapshot of `snippets` (in precedence order) and what the wrapper keeps about each.
fn built_from(snippets: Vec<Snippet>, settings: EngineSettings) -> (Snapshot, HashMap<Id, Known>) {
    let known = snippets
        .iter()
        .map(|s| {
            (
                s.meta.id,
                Known {
                    abbreviation: s.abbreviation.as_str().to_owned(),
                    word_start: s.word_start,
                },
            )
        })
        .collect();
    (Snapshot::build(snippets, settings), known)
}

impl State {
    /// Turns the engine's actions into the keyboard's edits, and closes each expansion (the
    /// keyboard applies the edits before it reads the next key). `typed` is the character that
    /// triggered them, if a character did.
    fn hand_over(&mut self, actions: Vec<Action>, typed: Option<char>) -> Vec<ImeAction> {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let snippet = actions.iter().find_map(|a| match a {
            Action::Expanded { snippet, .. } => Some(*snippet),
            _ => None,
        });
        let known = snippet.and_then(|id| self.known.get(&id));
        let mut out = Vec::new();
        let mut done = Vec::new();
        for action in actions {
            match action {
                Action::DeleteBack(n) => {
                    let expected = known
                        .map_or_else(String::new, |k| expected_text(&k.abbreviation, typed, n));
                    out.push(ImeAction::DeleteBack {
                        count: count(n),
                        expected,
                        word_start: known.is_some_and(|k| k.word_start),
                    });
                }
                Action::TypeText { text, .. } => out.push(ImeAction::TypeText { text }),
                // Rich snippets paste through the clipboard on desktop; the keyboard types the plain text.
                Action::Paste { plain, .. } => out.push(ImeAction::TypeText { text: plain }),
                Action::MoveCaretBack(n) => out.push(ImeAction::MoveCaretBack { count: count(n) }),
                Action::Expanded { expansion, .. } => done.push(expansion),
                // Fill-in forms, waits, key presses and diagnostics come in later steps.
                _ => {}
            }
        }
        for expansion in done {
            self.seq += 1;
            let seq = self.seq;
            self.engine
                .handle(Event::InjectionStarted { expansion, seq }, &self.clock);
            self.seq += 1;
            let seq = self.seq;
            self.engine
                .handle(Event::InjectionFinished { expansion, seq }, &self.clock);
        }
        out
    }
}

/// What the engine's `DeleteBack(n)` deletes: the abbreviation as typed, plus the delimiter when
/// one triggered it. Empty when `n` fits neither (the keyboard then skips the expansion).
fn expected_text(abbreviation: &str, typed: Option<char>, n: usize) -> String {
    let len = abbreviation.chars().count();
    match typed {
        Some(c) if n == len + 1 => format!("{abbreviation}{c}"),
        _ if n == len => abbreviation.to_owned(),
        _ => String::new(),
    }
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
    #[uniffi::constructor]
    pub fn new(snippets: Vec<SnippetDef>) -> Result<Arc<Self>, FfiError> {
        Ok(Self::over(snapshot_of(&snippets)?))
    }

    /// Builds an engine over the library's personal snippets, with its date, time and delimiter
    /// settings. The engine starts suspended, as with [`Self::new`]. With `on_limit`, only that
    /// many of the snippets that are on expand: the oldest ones (`LibrarySnippet::on_order`). The
    /// app's free plan sets it; the library itself is not changed, so nothing syncs.
    ///
    /// # Errors
    /// The library could not be opened or read.
    #[uniffi::constructor]
    pub fn from_library(
        library: Arc<SnippetLibrary>,
        on_limit: Option<u32>,
    ) -> Result<Arc<Self>, FfiError> {
        let (snippets, settings) = library.reference_set()?;
        Ok(Self::over(built_from(
            library::within(snippets, on_limit),
            settings,
        )))
    }

    /// Reads the library again (after an import, an edit, a sync or a change of plan), with
    /// `on_limit` as in [`Self::from_library`]. Typing in progress is kept.
    ///
    /// # Errors
    /// The library could not be opened or read; the engine keeps its snippets.
    pub fn reload(
        &self,
        library: Arc<SnippetLibrary>,
        on_limit: Option<u32>,
    ) -> Result<(), FfiError> {
        let (snippets, settings) = library.reference_set()?;
        self.replace(built_from(library::within(snippets, on_limit), settings));
        Ok(())
    }

    /// Replaces the snippets (after an edit or a sync). Typing in progress is kept.
    ///
    /// # Errors
    /// An abbreviation the model does not allow.
    pub fn set_snippets(&self, snippets: Vec<SnippetDef>) -> Result<(), FfiError> {
        self.replace(snapshot_of(&snippets)?);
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
        let st = &mut *s;
        let actions = st.engine.handle(Event::char(c, seq), &st.clock);
        st.hand_over(actions, Some(c))
    }

    /// The user pressed Backspace; the keyboard has already deleted the character.
    ///
    /// `word_start` is what the keyboard reads in the field after deleting: true when nothing is
    /// left before the caret or the character before it is a space or punctuation. The engine
    /// alone cannot know that once Backspace goes past what it remembers (it then holds the next
    /// abbreviation until a space is typed), so the keyboard tells it.
    pub fn on_backspace(&self, word_start: bool) -> Vec<ImeAction> {
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        let st = &mut *s;
        let mut actions = st.engine.handle(Event::Backspace { seq }, &st.clock);
        if word_start {
            st.seq += 1;
            let seq = st.seq;
            actions.extend(st.engine.handle(
                Event::Boundary {
                    kind: BoundaryKind::Other,
                    seq,
                },
                &st.clock,
            ));
        }
        st.hand_over(actions, None)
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
        let st = &mut *s;
        let actions = st.engine.handle(Event::Boundary { kind, seq }, &st.clock);
        st.hand_over(actions, None)
    }
}

impl ImeEngine {
    /// A suspended engine over `built`.
    ///
    /// # Panics
    /// Never: the start date it sets is a valid date.
    fn over((snapshot, known): (Snapshot, HashMap<Id, Known>)) -> Arc<Self> {
        let epoch = LocalDateTime::new(1970, 1, 1, 0, 0, 0).expect("valid date");
        Arc::new(Self {
            state: Mutex::new(State {
                engine: Engine::new(snapshot),
                clock: Clock { now: epoch },
                seq: 0,
                known,
            }),
        })
    }

    fn replace(&self, (snapshot, known): (Snapshot, HashMap<Id, Known>)) {
        let mut s = self.lock();
        let State { engine, clock, .. } = &mut *s;
        engine.handle(Event::SnapshotChanged(snapshot), clock);
        s.known = known;
    }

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
                ImeAction::DeleteBack {
                    count: 4,
                    expected: "brb ".into(),
                    word_start: true
                },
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
        e.on_backspace(false);
        let out = type_text(&e, "b ");
        assert!(
            matches!(out[0], ImeAction::DeleteBack { count: 4, .. }),
            "{out:?}"
        );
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

    #[test]
    fn every_expansion_in_a_field_fires_not_only_the_first() {
        let e = engine(&[("brb", "be right back"), ("omw", "on my way")]);
        e.start_input("notes".into(), false);
        for word in ["brb ", "omw ", "brb ", "brb."] {
            let out = type_text(&e, word);
            assert!(
                matches!(out.first(), Some(ImeAction::DeleteBack { count: 4, .. })),
                "{word:?} did not expand: {out:?}"
            );
        }
    }

    #[test]
    fn the_expected_text_is_what_the_user_typed() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        let out = type_text(&e, "BRB,");
        assert!(
            matches!(&out[0], ImeAction::DeleteBack { expected, .. } if expected.eq_ignore_ascii_case("brb,")),
            "{out:?}"
        );
    }

    #[test]
    fn expected_text_cases() {
        assert_eq!(expected_text("brb", Some(' '), 4), "brb ");
        assert_eq!(expected_text("brb", Some('b'), 3), "brb");
        assert_eq!(expected_text("brb", None, 3), "brb");
        assert_eq!(expected_text("brb", Some(' '), 7), "");
    }

    #[test]
    fn set_snippets_updates_the_expected_text() {
        let e = engine(&[("brb", "be right back")]);
        e.start_input("notes".into(), false);
        e.set_snippets(vec![SnippetDef {
            abbreviation: "ty".into(),
            body: "thank you".into(),
        }])
        .expect("set");
        let out = type_text(&e, "ty ");
        assert!(
            matches!(&out[0], ImeAction::DeleteBack { expected, count: 3, .. } if expected == "ty "),
            "{out:?}"
        );
    }

    #[test]
    fn clearing_the_field_with_backspace_keeps_the_next_abbreviation_working() {
        let e = engine(&[("omw", "on my way")]);
        e.start_input("notes".into(), false);
        // Old text the engine never saw, deleted back to the start of the field.
        e.on_backspace(false);
        e.on_backspace(false);
        e.on_backspace(true);
        let out = type_text(&e, "omw ");
        assert!(
            matches!(out.first(), Some(ImeAction::DeleteBack { count: 4, .. })),
            "{out:?}"
        );
    }

    #[test]
    fn backspace_into_a_word_still_holds_the_abbreviation() {
        let e = engine(&[("omw", "on my way")]);
        e.start_input("notes".into(), false);
        // "xy|" with the engine knowing nothing: a Backspace leaves "x", mid-word.
        e.on_backspace(false);
        assert!(type_text(&e, "omw ").is_empty());
    }
}
