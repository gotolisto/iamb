//! The phone's library: `library.db` (`iamb-store`) in the app's own files, opened for one unit of
//! work at a time and closed again ([ADR-0036](../../../docs/decisions/0036-android-sync.md)
//! point 3). Each call takes `run/store.lock`, waiting up to [`LOCK_WAIT`] for another process of
//! the app (later the sync process) to finish, and releases it before it returns.
//!
//! The engine is built from the personal profile's snippets in the order the desktop uses
//! (`iamb_store::personal`), so a library imported from a computer expands the same on the phone.
//! Nothing here touches the network.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iamb_core::engine::EngineSettings;
use iamb_core::model::{Id, Snippet, Timestamp};
use iamb_store::Store;
use iamb_store::personal::{ensure_personal_profile, reference_set};
use iamb_store::transfer::{self, Format, OnConflict};

use crate::FfiError;

/// How long a call waits for another process of the app to release the library (architecture
/// §6.3: the command-line tool waits 3 seconds too).
pub const LOCK_WAIT: Duration = Duration::from_secs(3);

/// The longest preview of a snippet's text the list shows, in characters.
const PREVIEW: usize = 80;

/// A snippet as the app's list shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibrarySnippet {
    /// The snippet's id (for the editor).
    pub id: String,
    /// The folder it is in.
    pub folder_id: String,
    /// What the user types.
    pub abbreviation: String,
    /// The snippet's label, or empty.
    pub label: String,
    /// The start of its text, on one line.
    pub preview: String,
    /// Whether it expands (a disabled snippet is listed but never expands).
    pub enabled: bool,
    /// Where it stands among the snippets that are on, oldest first (0 for the oldest), or `None`
    /// when it is off. A limit on how many snippets are on ([`ImeEngine::from_library`]) keeps
    /// the ones whose place is below it.
    ///
    /// [`ImeEngine::from_library`]: crate::ImeEngine::from_library
    pub on_order: Option<u32>,
}

/// The kind of library file to import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ImportFormat {
    /// The JSON library file the desktop app exports (lossless).
    Json,
    /// Snippets as CSV.
    Csv,
}

/// What an import wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ImportResult {
    /// Snippets added.
    pub imported: u32,
    /// Snippets left out because the library already has their abbreviation.
    pub skipped: u32,
}

/// The library in one folder of the app's files.
#[derive(Debug, uniffi::Object)]
pub struct SnippetLibrary {
    data_dir: PathBuf,
}

// The generated bindings hand every argument over by value; that is the contract, not a choice.
#[allow(clippy::needless_pass_by_value)]
#[uniffi::export]
impl SnippetLibrary {
    /// The library in `data_dir` (created on first use). Opens nothing yet.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(data_dir: String) -> Arc<Self> {
        Arc::new(Self {
            data_dir: PathBuf::from(data_dir),
        })
    }

    /// The personal snippets, by abbreviation (ignoring case).
    ///
    /// # Errors
    /// The library could not be opened or read.
    pub fn snippets(&self) -> Result<Vec<LibrarySnippet>, FfiError> {
        let (snippets, _) = self.reference_set()?;
        let order = on_order(&snippets);
        let mut list: Vec<LibrarySnippet> = snippets
            .iter()
            .map(|s| LibrarySnippet {
                id: s.meta.id.to_string(),
                folder_id: s.folder_id.to_string(),
                abbreviation: s.abbreviation.as_str().to_owned(),
                label: s.label.clone(),
                preview: preview(&s.body),
                enabled: s.enabled,
                on_order: order.get(&s.meta.id).copied(),
            })
            .collect();
        list.sort_by_cached_key(|s| (s.abbreviation.to_lowercase(), s.abbreviation.clone()));
        Ok(list)
    }

    /// Adds the snippets of a library file to the personal profile. An abbreviation the library
    /// has already is skipped; importing the same file twice adds nothing the second time. The
    /// import is one transaction: on an error nothing is written.
    ///
    /// # Errors
    /// [`FfiError::Import`] for a file that is not a library file of `format`;
    /// [`FfiError::Library`] when the library could not be opened.
    pub fn import_file(
        &self,
        path: String,
        format: ImportFormat,
    ) -> Result<ImportResult, FfiError> {
        let (mut store, profile) = self.open()?;
        let format = match format {
            ImportFormat::Json => Format::Json,
            ImportFormat::Csv => Format::Csv,
        };
        let summary = transfer::import(
            &mut store,
            profile,
            Path::new(&path),
            format,
            now(),
            &mut new_id,
            OnConflict::Skip,
        )
        .map_err(|e| FfiError::Import(e.to_string()))?;
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(ImportResult {
            imported: count(summary.snippets_imported),
            skipped: count(summary.snippets_skipped),
        })
    }
}

impl SnippetLibrary {
    /// Opens the store and makes sure the personal profile and its root folder exist. The lock
    /// is held until the returned store is dropped.
    pub(crate) fn open(&self) -> Result<(Store, Id), FfiError> {
        let mut store =
            Store::open_with_timeout(&self.data_dir, LOCK_WAIT).map_err(|e| library(&e))?;
        let profile =
            ensure_personal_profile(&mut store, &mut new_id, now()).map_err(|e| library(&e))?;
        Ok((store, profile))
    }

    /// What an engine is built from.
    pub(crate) fn reference_set(&self) -> Result<(Vec<Snippet>, EngineSettings), FfiError> {
        let (store, profile) = self.open()?;
        reference_set(&store, profile).map_err(|e| library(&e))
    }
}

/// The place of each snippet that is on among those that are on, oldest first (creation time,
/// then id): the order in which a limit on how many are on keeps them.
pub(crate) fn on_order(snippets: &[Snippet]) -> HashMap<Id, u32> {
    let mut on: Vec<&Snippet> = snippets.iter().filter(|s| s.enabled).collect();
    on.sort_by_key(|s| (s.meta.created_at, s.meta.id));
    on.iter()
        .enumerate()
        .map(|(i, s)| (s.meta.id, u32::try_from(i).unwrap_or(u32::MAX)))
        .collect()
}

/// `snippets` with only the first `limit` of those that are on left on ([`on_order`]); all of
/// them when there is no limit.
pub(crate) fn within(mut snippets: Vec<Snippet>, limit: Option<u32>) -> Vec<Snippet> {
    let Some(limit) = limit else {
        return snippets;
    };
    let order = on_order(&snippets);
    for s in &mut snippets {
        if order.get(&s.meta.id).is_some_and(|&place| place >= limit) {
            s.enabled = false;
        }
    }
    snippets
}

pub(crate) fn library(e: &iamb_store::StoreError) -> FfiError {
    FfiError::Library(e.to_string())
}

/// The first line of `body`, cut to [`PREVIEW`] characters.
pub(crate) fn preview(body: &str) -> String {
    let flat: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= PREVIEW {
        return flat;
    }
    let mut cut: String = flat.chars().take(PREVIEW - 1).collect();
    cut.push('…');
    cut
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub(crate) fn now() -> Timestamp {
    Timestamp(i64::try_from(now_ms()).unwrap_or(i64::MAX))
}

/// A fresh id: UUID version 7 from the clock and ten random bytes from the OS (the desktop service
/// and the command-line tool make theirs the same way).
pub(crate) fn new_id() -> Id {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut random = [0_u8; 10];
    if getrandom::fill(&mut random).is_err() {
        // No OS randomness (never on Android): the counter and the clock keep ids apart.
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        random[..8].copy_from_slice(&(n ^ now_ms().rotate_left(17)).to_le_bytes());
    }
    Id::v7(now_ms(), random)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImeAction, ImeEngine};

    #[test]
    fn previews_are_one_short_line() {
        assert_eq!(preview("Best regards,\n  Ana"), "Best regards, Ana");
        let long = "x".repeat(200);
        assert_eq!(preview(&long).chars().count(), PREVIEW);
        assert!(preview(&long).ends_with('…'));
    }

    #[test]
    fn ids_differ() {
        assert_ne!(new_id(), new_id());
    }

    #[test]
    fn an_imported_library_expands_and_is_listed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("library");
        let lib = SnippetLibrary::new(data.to_string_lossy().into_owned());
        assert!(lib.snippets().expect("empty").is_empty());

        let csv = dir.path().join("snippets.csv");
        std::fs::write(
            &csv,
            "abbreviation,body,label\nbrb,be right back,Away\nomw,\"on my way,\nsee you\",\n",
        )
        .expect("csv");
        let path = csv.to_string_lossy().into_owned();
        let first = lib
            .import_file(path.clone(), ImportFormat::Csv)
            .expect("import");
        assert_eq!(
            first,
            ImportResult {
                imported: 2,
                skipped: 0
            }
        );
        let again = lib.import_file(path, ImportFormat::Csv).expect("again");
        assert_eq!(
            again,
            ImportResult {
                imported: 0,
                skipped: 2
            }
        );

        let listed = lib.snippets().expect("listed");
        assert_eq!(
            listed
                .iter()
                .map(|s| s.abbreviation.as_str())
                .collect::<Vec<_>>(),
            ["brb", "omw"]
        );
        assert_eq!(listed[0].label, "Away");
        assert_eq!(listed[1].preview, "on my way, see you");

        let engine = ImeEngine::from_library(Arc::clone(&lib), None).expect("engine");
        engine.start_input("notes".into(), false);
        let edits: Vec<ImeAction> = "brb "
            .chars()
            .flat_map(|c| engine.on_char(c.to_string()))
            .collect();
        assert_eq!(
            edits[1],
            ImeAction::TypeText {
                text: "be right back".into()
            }
        );
        // The lock was released after each call: the store opens again at once.
        drop(Store::open(&data).expect("released"));
    }

    #[test]
    fn a_bad_file_writes_nothing_and_says_so() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = SnippetLibrary::new(dir.path().join("library").to_string_lossy().into_owned());
        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, "{ not json").expect("write");
        let err = lib
            .import_file(bad.to_string_lossy().into_owned(), ImportFormat::Json)
            .expect_err("refused");
        assert!(matches!(err, FfiError::Import(_)), "{err}");
        assert!(lib.snippets().expect("still empty").is_empty());
    }

    #[test]
    fn a_limit_keeps_only_the_oldest_snippets_that_are_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = SnippetLibrary::new(dir.path().join("library").to_string_lossy().into_owned());
        let csv = dir.path().join("s.csv");
        std::fs::write(
            &csv,
            "abbreviation,body\nbrb,be right back\nomw,on my way\n",
        )
        .expect("csv");
        lib.import_file(csv.to_string_lossy().into_owned(), ImportFormat::Csv)
            .expect("import");
        let listed = lib.snippets().expect("listed");
        let mut places: Vec<u32> = listed.iter().filter_map(|s| s.on_order).collect();
        places.sort_unstable();
        assert_eq!(places, [0, 1]);
        let first = listed
            .iter()
            .find(|s| s.on_order == Some(0))
            .expect("oldest");
        let second = listed
            .iter()
            .find(|s| s.on_order == Some(1))
            .expect("newer");

        let expands = |engine: &ImeEngine, word: &str| {
            engine.start_input("notes".into(), false);
            let found = format!("{word} ")
                .chars()
                .flat_map(|c| engine.on_char(c.to_string()))
                .any(|a| matches!(a, ImeAction::TypeText { .. }));
            engine.finish_input();
            found
        };
        let engine = ImeEngine::from_library(Arc::clone(&lib), Some(1)).expect("engine");
        assert!(expands(&engine, &first.abbreviation));
        assert!(!expands(&engine, &second.abbreviation));
        engine.reload(Arc::clone(&lib), None).expect("reload");
        assert!(expands(&engine, &second.abbreviation));
        engine.reload(Arc::clone(&lib), Some(0)).expect("reload");
        assert!(!expands(&engine, &first.abbreviation));
        // The limit is the engine's: the library still has both on.
        assert!(lib.snippets().expect("listed").iter().all(|s| s.enabled));
    }

    #[test]
    fn reload_picks_up_an_import() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = SnippetLibrary::new(dir.path().join("library").to_string_lossy().into_owned());
        let engine = ImeEngine::from_library(Arc::clone(&lib), None).expect("engine");
        let csv = dir.path().join("s.csv");
        std::fs::write(&csv, "abbreviation,body\nty,thank you\n").expect("csv");
        lib.import_file(csv.to_string_lossy().into_owned(), ImportFormat::Csv)
            .expect("import");
        engine.reload(Arc::clone(&lib), None).expect("reload");
        engine.start_input("notes".into(), false);
        let edits: Vec<ImeAction> = "ty "
            .chars()
            .flat_map(|c| engine.on_char(c.to_string()))
            .collect();
        assert!(edits.contains(&ImeAction::TypeText {
            text: "thank you".into()
        }));
    }
}
