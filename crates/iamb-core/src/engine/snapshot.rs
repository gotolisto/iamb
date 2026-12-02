//! The immutable library snapshot the engine matches and renders against (architecture §4.4).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::datetime::{Format, Locale};
use crate::matcher::{Delimiters, MatchEntry, Matcher, Shadowing};
use crate::model::{
    Abbreviation, CaseMode, EXACT_KEY_PREFIX, Id, Snippet, SnippetKind, Trigger, fold_abbreviation,
};
use crate::template::{Compiler, Resolved, SnippetSource, TemplateError};

/// The engine settings that are part of a snapshot (architecture §4.3: settings are not in the
/// environment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSettings {
    /// Characters that fire delimiter-mode snippets.
    pub delimiters: Delimiters,
    /// The date-format setting, used by `{date}` without `fmt`.
    pub date_format: Format,
    /// The time-format setting, used by `{time}` without `fmt`.
    pub time_format: Format,
    /// Locale for month and weekday names.
    pub locale: Locale,
}

impl Default for EngineSettings {
    /// The default delimiters, `%Y-%m-%d`, `%H:%M` and `en`.
    fn default() -> Self {
        Self {
            delimiters: Delimiters::default(),
            date_format: Format::parse("%Y-%m-%d").expect("valid date format"),
            time_format: Format::parse("%H:%M").expect("valid time format"),
            locale: Locale::from_tag("en"),
        }
    }
}

/// Why a snippet of the reference set is not in the matchable set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExclusionReason {
    /// An earlier snippet holds the same abbreviation (case-folded). The loser neither triggers
    /// nor resolves in `{snippet}`.
    Duplicate {
        /// The snippet that holds the abbreviation.
        kept: Id,
    },
    /// The template does not parse (architecture §4.4). The snippet can still be found by
    /// `{snippet}` lookups of other templates (which then fail with the same error). A template
    /// that parses but fails to resolve stays matchable: typing it emits a diagnostic with the
    /// resolve error.
    Template(TemplateError),
}

/// A snippet that is not matchable for a reason other than being disabled, for library health.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exclusion {
    /// The snippet.
    pub snippet: Id,
    /// Why it is excluded.
    pub reason: ExclusionReason,
}

/// One snippet of the reference set, with its template compiled once at build.
struct Entry {
    snippet: Snippet,
    /// `None` for duplicate losers, which are never compiled.
    compiled: Option<Result<Resolved, TemplateError>>,
    /// The template itself parses (it may still fail to resolve).
    parses: bool,
}

struct Inner {
    settings: EngineSettings,
    entries: Vec<Entry>,
    by_id: HashMap<Id, usize>,
    /// Claim key ([`Abbreviation::claim_key`](crate::model::Abbreviation::claim_key)) → index of
    /// the snippet that holds it.
    by_claim: HashMap<String, usize>,
    matcher: Matcher,
    /// The passwords' abbreviations (ADR-0032), matched only in a password field.
    passwords: Matcher,
    excluded: Vec<Exclusion>,
}

/// An immutable library snapshot: the reference set, the matchable set and the settings.
///
/// Cheap to clone and share between threads (one `Arc` inside). Built by the store's snapshot
/// builder after every change to library content or engine settings, and handed to the engine
/// with `Event::SnapshotChanged`.
///
/// - The **reference set** is every non-deleted snippet passed to [`build`](Self::build), in
///   precedence order: of two snippets with the same claim key (abbreviations that fold alike,
///   unless both are `exact` and written differently), the first holds the abbreviation and the later one neither triggers nor resolves. `{snippet}` lookups
///   use it ([`SnippetSource`] is implemented on the snapshot), including disabled snippets.
/// - The **matchable set** is the enabled subset whose template parses, minus duplicates.
///   Typing matches against it. A matched snippet whose template fails to resolve emits a
///   diagnostic with the resolve error and nothing else.
/// - Every template is parsed and resolved once, here.
///
/// Rich snippets (`SnippetKind::Rich`) are compiled like plain ones; the engine renders their
/// templates as Markdown and emits `Paste` (template language §6, task 3.8).
#[derive(Clone)]
pub struct Snapshot {
    inner: Arc<Inner>,
}

impl Snapshot {
    /// Builds a snapshot from the reference set (in precedence order) and the settings.
    ///
    /// Deleted snippets are skipped. Never fails: snippets that cannot be matched are listed in
    /// [`excluded`](Self::excluded).
    #[must_use]
    pub fn build(reference: impl IntoIterator<Item = Snippet>, settings: EngineSettings) -> Self {
        Self::build_with_passwords(reference, settings, [])
    }

    /// As [`build`](Self::build), with the abbreviations of passwords (ADR-0032): each fires,
    /// after a delimiter and at a word start, only in a password field, where snippets never
    /// do. A password's id stands where a snippet's would in the [`Match`].
    #[must_use]
    pub fn build_with_passwords(
        reference: impl IntoIterator<Item = Snippet>,
        settings: EngineSettings,
        passwords: impl IntoIterator<Item = (Id, Abbreviation)>,
    ) -> Self {
        let password_matcher = Matcher::build(
            passwords.into_iter().map(|(id, abbreviation)| MatchEntry {
                snippet: id,
                abbreviation,
                trigger: Trigger::Delimiter,
                case_mode: CaseMode::Insensitive,
                word_start: true,
            }),
            settings.delimiters.clone(),
        );
        let mut entries: Vec<Entry> = Vec::new();
        let mut by_id = HashMap::new();
        let mut by_claim: HashMap<String, usize> = HashMap::new();
        let mut excluded = Vec::new();

        for snippet in reference {
            if snippet.meta.is_deleted() || by_id.contains_key(&snippet.meta.id) {
                continue;
            }
            let index = entries.len();
            let key = snippet.abbreviation.claim_key(snippet.case_mode);
            if let Some(&holder) = by_claim.get(&key) {
                excluded.push(Exclusion {
                    snippet: snippet.meta.id,
                    reason: ExclusionReason::Duplicate {
                        kept: entries[holder].snippet.meta.id,
                    },
                });
            } else {
                by_claim.insert(key, index);
            }
            by_id.insert(snippet.meta.id, index);
            entries.push(Entry {
                snippet,
                compiled: None,
                parses: false,
            });
        }

        // Compile every snippet that holds its abbreviation, against the reference set. One
        // compiler for the whole build: each distinct body is parsed and expanded once and
        // shared by every template that includes it (review 1.9 finding 2).
        let compiled: Vec<Option<Result<Result<Resolved, TemplateError>, TemplateError>>> = {
            let source = RefSource {
                entries: &entries,
                by_claim: &by_claim,
            };
            let mut compiler = Compiler::new(&source);
            entries
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let key = e.snippet.abbreviation.claim_key(e.snippet.case_mode);
                    let holds = by_claim.get(&key) == Some(&i);
                    holds.then(|| {
                        compiler.resolve_snippet(e.snippet.abbreviation.as_str(), &e.snippet.body)
                    })
                })
                .collect()
        };
        for (entry, c) in entries.iter_mut().zip(compiled) {
            entry.parses = matches!(c, Some(Ok(_)));
            entry.compiled = c.map(|c| c.and_then(|resolved| resolved));
        }

        // The matchable set: enabled holders whose template parses (architecture §4.4). One that
        // fails to resolve stays matchable, so typing it reports the error instead of letting a
        // shorter abbreviation fire in its place (review 1.9 finding 4).
        let mut matchable = Vec::new();
        for entry in &entries {
            match &entry.compiled {
                Some(_) if entry.snippet.enabled && entry.parses => {
                    matchable.push(MatchEntry::from_snippet(&entry.snippet));
                }
                Some(Err(e)) if entry.snippet.enabled => excluded.push(Exclusion {
                    snippet: entry.snippet.meta.id,
                    reason: ExclusionReason::Template(e.clone()),
                }),
                _ => {}
            }
        }
        let matcher = Matcher::build(matchable, settings.delimiters.clone());
        excluded.extend(matcher.duplicates().iter().map(|d| Exclusion {
            snippet: d.dropped,
            reason: ExclusionReason::Duplicate { kept: d.kept },
        }));

        Self {
            inner: Arc::new(Inner {
                settings,
                entries,
                by_id,
                by_claim,
                matcher,
                passwords: password_matcher,
                excluded,
            }),
        }
    }

    /// The matcher of the passwords' abbreviations (ADR-0032).
    #[must_use]
    pub fn password_matcher(&self) -> &Matcher {
        &self.inner.passwords
    }

    /// Whether any password has an abbreviation: only then does the engine read keys typed in a
    /// password field.
    #[must_use]
    pub fn has_password_abbreviations(&self) -> bool {
        !self.inner.passwords.is_empty()
    }

    /// A snapshot with no snippets and default settings.
    #[must_use]
    pub fn empty() -> Self {
        Self::build([], EngineSettings::default())
    }

    /// The settings.
    #[must_use]
    pub fn settings(&self) -> &EngineSettings {
        &self.inner.settings
    }

    /// The matcher over the matchable set.
    #[must_use]
    pub fn matcher(&self) -> &Matcher {
        &self.inner.matcher
    }

    /// Snippets of the reference set that are not matchable for a reason other than being
    /// disabled: duplicate losers (whether enabled or not) and enabled snippets whose template
    /// fails to parse. Losers first in input order, then parse errors, then
    /// duplicates only the matcher detects (none today: the matcher folds exactly as
    /// [`Abbreviation::fold_key`](crate::model::Abbreviation::fold_key) does).
    #[must_use]
    pub fn excluded(&self) -> &[Exclusion] {
        &self.inner.excluded
    }

    /// Immediate abbreviations that hide longer ones (library health).
    #[must_use]
    pub fn shadowed(&self) -> Vec<Shadowing> {
        self.inner.matcher.shadowed()
    }

    /// The snippet with this id in the reference set, if any (duplicate losers included).
    #[must_use]
    pub fn snippet(&self, id: Id) -> Option<&Snippet> {
        self.inner
            .by_id
            .get(&id)
            .map(|&i| &self.inner.entries[i].snippet)
    }

    /// The compiled template of `id`: `None` if the snippet is unknown or a duplicate loser.
    #[must_use]
    pub fn compiled(&self, id: Id) -> Option<&Result<Resolved, TemplateError>> {
        let &i = self.inner.by_id.get(&id)?;
        self.inner.entries[i].compiled.as_ref()
    }

    /// Number of snippets in the reference set (duplicate losers included).
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.entries.len()
    }

    /// True when the reference set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.entries.is_empty()
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self::empty()
    }
}

impl SnippetSource for Snapshot {
    fn body(&self, abbreviation: &str) -> Option<&str> {
        lookup_body(&self.inner.entries, &self.inner.by_claim, abbreviation)
    }

    fn is_rich(&self, abbreviation: &str) -> bool {
        lookup_rich(&self.inner.entries, &self.inner.by_claim, abbreviation)
    }
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("snippets", &self.inner.entries.len())
            .field("matchable", &self.inner.matcher.len())
            .field("excluded", &self.inner.excluded.len())
            .finish_non_exhaustive()
    }
}

/// `{snippet}` lookups over the reference set: case-sensitive on the abbreviation, and only the
/// snippet that holds the folded abbreviation resolves.
struct RefSource<'a> {
    entries: &'a [Entry],
    by_claim: &'a HashMap<String, usize>,
}

impl SnippetSource for RefSource<'_> {
    fn body(&self, abbreviation: &str) -> Option<&str> {
        lookup_body(self.entries, self.by_claim, abbreviation)
    }

    fn is_rich(&self, abbreviation: &str) -> bool {
        lookup_rich(self.entries, self.by_claim, abbreviation)
    }
}

/// The snippet `{snippet:abbreviation}` names: the abbreviation is compared as written. An
/// `exact` snippet holds its own spelling; a case-ignoring one is found by its folded key.
fn find<'a>(
    entries: &'a [Entry],
    by_claim: &HashMap<String, usize>,
    abbreviation: &str,
) -> Option<&'a Snippet> {
    let exact_key: String = [EXACT_KEY_PREFIX]
        .into_iter()
        .chain(abbreviation.chars())
        .collect();
    if let Some(&i) = by_claim.get(&exact_key) {
        return Some(&entries[i].snippet);
    }
    let &i = by_claim.get(&fold_abbreviation(abbreviation))?;
    let snippet = &entries[i].snippet;
    (snippet.abbreviation.as_str() == abbreviation).then_some(snippet)
}

fn lookup_rich(entries: &[Entry], by_claim: &HashMap<String, usize>, abbreviation: &str) -> bool {
    find(entries, by_claim, abbreviation).is_some_and(|s| s.kind == SnippetKind::Rich)
}

fn lookup_body<'a>(
    entries: &'a [Entry],
    by_claim: &HashMap<String, usize>,
    abbreviation: &str,
) -> Option<&'a str> {
    find(entries, by_claim, abbreviation).map(|s| s.body.as_str())
}
