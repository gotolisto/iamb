//! Editing the phone's library: the folders, one snippet, saving and deleting
//! ([ADR-0036](../../../docs/decisions/0036-android-sync.md) point 3: the phone edits the library
//! itself). Every change goes through `iamb-store`, so it lands in the outbox and the sync process
//! sends it on its next round, exactly like a change made on a computer.
//!
//! The rules are the desktop's (UX specification §4.3): an abbreviation is checked as it is typed,
//! and one that another snippet holds blocks saving and names that snippet and its folder. Only the
//! personal profile is edited here (folders shared by a group are not on the phone's list).

use std::collections::BTreeMap;

use iamb_core::model::{Abbreviation, CaseMode, Folder, Id, ModelError, Snippet, SyncMeta};
use iamb_store::{ListOptions, Store, StoreError};

use crate::FfiError;
use crate::library::{SnippetLibrary, library, new_id, now, preview};

/// A folder of the personal profile, as the editor's folder list shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibraryFolder {
    /// The folder's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The names from the top folder down to this one, joined by " / ".
    pub path: String,
    /// How deep it is: 0 for a top folder.
    pub depth: u32,
    /// Text a new snippet's abbreviation starts with in this folder, or empty.
    pub abbreviation_prefix: String,
}

/// One snippet, everything the editor changes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetDetail {
    /// The snippet's id.
    pub id: String,
    /// The folder it is in.
    pub folder_id: String,
    /// What the user types.
    pub abbreviation: String,
    /// Its label, or empty.
    pub label: String,
    /// What it becomes (the template language applies).
    pub body: String,
    /// Whether it expands.
    pub enabled: bool,
}

/// What the editor saves: a new snippet (`id` empty) or a change to one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SnippetDraft {
    /// The snippet to change, or `None` for a new one.
    pub id: Option<String>,
    /// The folder it goes in.
    pub folder_id: String,
    /// What the user types.
    pub abbreviation: String,
    /// Its label, or empty.
    pub label: String,
    /// What it becomes.
    pub body: String,
    /// Whether it expands.
    pub enabled: bool,
}

/// Why an abbreviation cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AbbreviationProblem {
    /// Nothing typed.
    Empty,
    /// It contains a space (or another blank).
    Spaces,
    /// It contains a character that cannot be typed (a control character).
    Unprintable,
    /// It is longer than 64 characters.
    TooLong,
    /// Another snippet has it (ignoring case, unless both are exact).
    Taken {
        /// The other snippet's id ("Show that snippet").
        id: String,
        /// The other snippet's abbreviation, as written there.
        abbreviation: String,
        /// The other snippet's label, or the start of its text.
        name: String,
        /// The other snippet's folder.
        folder: String,
    },
}

/// What saving did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SaveOutcome {
    /// Saved; the snippet's id (new for a new snippet).
    Saved {
        /// The snippet's id.
        id: String,
    },
    /// Not saved: the abbreviation cannot be used. Nothing was written.
    Refused {
        /// Why.
        problem: AbbreviationProblem,
    },
}

// The generated bindings hand every argument over by value; that is the contract, not a choice.
#[allow(clippy::needless_pass_by_value)]
#[uniffi::export]
impl SnippetLibrary {
    /// The personal profile's folders, as a tree: each folder followed by its sub-folders, siblings
    /// in their order on the computer (position, then name).
    ///
    /// # Errors
    /// The library could not be opened or read.
    pub fn folders(&self) -> Result<Vec<LibraryFolder>, FfiError> {
        let (store, profile) = self.open()?;
        Ok(folder_tree(&personal_folders(&store, profile)?))
    }

    /// One snippet of the personal profile, or `None` when there is no such live snippet (deleted
    /// meanwhile, maybe on another device).
    ///
    /// # Errors
    /// The library could not be opened or read.
    pub fn snippet(&self, id: String) -> Result<Option<SnippetDetail>, FfiError> {
        let Ok(id) = id.parse::<Id>() else {
            return Ok(None);
        };
        let (store, profile) = self.open()?;
        let folders = personal_folders(&store, profile)?;
        let found = store.get::<Snippet>(id).map_err(|e| library(&e))?;
        Ok(found
            .filter(|s| folders.iter().any(|f| f.meta.id == s.folder_id))
            .map(|s| SnippetDetail {
                id: s.meta.id.to_string(),
                folder_id: s.folder_id.to_string(),
                abbreviation: s.abbreviation.as_str().to_owned(),
                label: s.label,
                body: s.body,
                enabled: s.enabled,
            }))
    }

    /// Why `abbreviation` could not be saved for the snippet `id` (`None` for a new one) in
    /// `folder_id`, or `None` when it can: what the editor shows while the user types.
    ///
    /// # Errors
    /// The library could not be opened or read.
    pub fn abbreviation_problem(
        &self,
        abbreviation: String,
        folder_id: String,
        id: Option<String>,
    ) -> Result<Option<AbbreviationProblem>, FfiError> {
        let abbreviation = match Abbreviation::new(&abbreviation) {
            Ok(a) => a,
            Err(e) => return Ok(Some(model_problem(&e))),
        };
        let (store, profile) = self.open()?;
        let folders = personal_folders(&store, profile)?;
        let own = id.and_then(|id| id.parse::<Id>().ok());
        let existing = match own {
            Some(id) => store.get::<Snippet>(id).map_err(|e| library(&e))?,
            None => None,
        };
        let case = case_mode_for(existing.as_ref(), &folders, folder_id.parse().ok());
        taken(&store, &folders, &abbreviation, case, own)
    }

    /// Saves a new snippet or a change to one, in one transaction, and queues it for sync. A new
    /// snippet takes its folder's trigger and case defaults. A change keeps what the phone does not
    /// edit (trigger, case, tags, formatting); a snippet deleted meanwhile is saved as a new one,
    /// so the text the user wrote is not lost.
    ///
    /// # Errors
    /// [`FfiError::NotFound`] when the folder is not a folder of the personal profile (deleted
    /// meanwhile); [`FfiError::Library`] when the library could not be opened or written.
    pub fn save_snippet(&self, draft: SnippetDraft) -> Result<SaveOutcome, FfiError> {
        let abbreviation = match Abbreviation::new(&draft.abbreviation) {
            Ok(a) => a,
            Err(e) => {
                return Ok(SaveOutcome::Refused {
                    problem: model_problem(&e),
                });
            }
        };
        let (mut store, profile) = self.open()?;
        let folders = personal_folders(&store, profile)?;
        let folder = draft
            .folder_id
            .parse::<Id>()
            .ok()
            .and_then(|id| folders.iter().find(|f| f.meta.id == id))
            .ok_or_else(|| FfiError::NotFound(format!("folder {}", draft.folder_id)))?;
        let existing = match draft.id.as_deref().and_then(|id| id.parse::<Id>().ok()) {
            Some(id) => store
                .get::<Snippet>(id)
                .map_err(|e| library(&e))?
                .filter(|s| folders.iter().any(|f| f.meta.id == s.folder_id)),
            None => None,
        };
        let now = now();
        let snippet = if let Some(mut s) = existing {
            s.folder_id = folder.meta.id;
            s.abbreviation = abbreviation;
            s.label = draft.label;
            s.body = draft.body;
            s.enabled = draft.enabled;
            s
        } else {
            let mut s = Snippet::new_defaults(
                SyncMeta::new(new_id(), now),
                folder.meta.id,
                abbreviation,
                draft.label,
                draft.body,
                Some(&folder.defaults),
            );
            s.enabled = draft.enabled;
            s
        };
        match store.put(&snippet, now) {
            Ok(_) => Ok(SaveOutcome::Saved {
                id: snippet.meta.id.to_string(),
            }),
            Err(StoreError::AbbreviationConflict { existing, .. }) => {
                let other = store.get::<Snippet>(existing).map_err(|e| library(&e))?;
                Ok(SaveOutcome::Refused {
                    problem: taken_by(other.as_ref(), &folders),
                })
            }
            Err(e) => Err(library(&e)),
        }
    }

    /// Deletes a snippet of the personal profile and queues the deletion for sync. Deleting one
    /// that is gone already does nothing.
    ///
    /// # Errors
    /// The library could not be opened or written.
    pub fn delete_snippet(&self, id: String) -> Result<(), FfiError> {
        let Ok(id) = id.parse::<Id>() else {
            return Ok(());
        };
        let (mut store, profile) = self.open()?;
        let folders = personal_folders(&store, profile)?;
        let Some(snippet) = store.get::<Snippet>(id).map_err(|e| library(&e))? else {
            return Ok(());
        };
        if !folders.iter().any(|f| f.meta.id == snippet.folder_id) {
            return Ok(());
        }
        store.delete::<Snippet>(id, now()).map_err(|e| library(&e))
    }
}

/// The live folders of `profile`.
fn personal_folders(store: &Store, profile: Id) -> Result<Vec<Folder>, FfiError> {
    Ok(store
        .list::<Folder>(ListOptions::LIVE)
        .map_err(|e| library(&e))?
        .into_iter()
        .filter(|f| f.profile_id == profile)
        .collect())
}

/// `folders` as a tree, depth first. A folder whose parent is missing counts as a top folder.
fn folder_tree(folders: &[Folder]) -> Vec<LibraryFolder> {
    let known: Vec<Id> = folders.iter().map(|f| f.meta.id).collect();
    let mut children: BTreeMap<Option<Id>, Vec<&Folder>> = BTreeMap::new();
    for f in folders {
        let parent = f.parent_id.filter(|p| known.contains(p));
        children.entry(parent).or_default().push(f);
    }
    for list in children.values_mut() {
        list.sort_by_cached_key(|f| (f.position, f.name.to_lowercase(), f.meta.id));
    }
    let mut out = Vec::with_capacity(folders.len());
    // (folder, depth, path of its parent); a stack, so the tree is walked without recursion.
    let mut stack: Vec<(&Folder, u32, String)> = children
        .get(&None)
        .map(|top| top.iter().rev().map(|f| (*f, 0, String::new())).collect())
        .unwrap_or_default();
    while let Some((f, depth, parent_path)) = stack.pop() {
        if out.len() >= folders.len() {
            break; // A cycle in bad data: stop rather than loop.
        }
        let path = if parent_path.is_empty() {
            f.name.clone()
        } else {
            format!("{parent_path} / {}", f.name)
        };
        if let Some(kids) = children.get(&Some(f.meta.id)) {
            for k in kids.iter().rev() {
                stack.push((*k, depth + 1, path.clone()));
            }
        }
        out.push(LibraryFolder {
            id: f.meta.id.to_string(),
            name: f.name.clone(),
            path,
            depth,
            abbreviation_prefix: f.defaults.abbreviation_prefix.clone().unwrap_or_default(),
        });
    }
    out
}

/// The case mode a saved snippet would have: its own when it exists, else its folder's default.
fn case_mode_for(existing: Option<&Snippet>, folders: &[Folder], folder: Option<Id>) -> CaseMode {
    existing.map_or_else(
        || {
            folders
                .iter()
                .find(|f| Some(f.meta.id) == folder)
                .and_then(|f| f.defaults.case_mode)
                .unwrap_or(CaseMode::Insensitive)
        },
        |s| s.case_mode,
    )
}

/// The snippet of the personal profile, other than `own`, whose claim on an abbreviation collides
/// with `abbreviation` in `case` mode: the store's own uniqueness rule.
fn taken(
    store: &Store,
    folders: &[Folder],
    abbreviation: &Abbreviation,
    case: CaseMode,
    own: Option<Id>,
) -> Result<Option<AbbreviationProblem>, FfiError> {
    let key = abbreviation.claim_key(case);
    let other = store
        .list::<Snippet>(ListOptions::LIVE)
        .map_err(|e| library(&e))?
        .into_iter()
        .find(|s| {
            Some(s.meta.id) != own
                && folders.iter().any(|f| f.meta.id == s.folder_id)
                && s.abbreviation.claim_key(s.case_mode) == key
        });
    Ok(other.map(|s| taken_by(Some(&s), folders)))
}

/// [`AbbreviationProblem::Taken`] naming `other` and its folder.
fn taken_by(other: Option<&Snippet>, folders: &[Folder]) -> AbbreviationProblem {
    let Some(s) = other else {
        return AbbreviationProblem::Taken {
            id: String::new(),
            abbreviation: String::new(),
            name: String::new(),
            folder: String::new(),
        };
    };
    AbbreviationProblem::Taken {
        id: s.meta.id.to_string(),
        abbreviation: s.abbreviation.as_str().to_owned(),
        name: if s.label.trim().is_empty() {
            preview(&s.body)
        } else {
            s.label.clone()
        },
        folder: folders
            .iter()
            .find(|f| f.meta.id == s.folder_id)
            .map(|f| f.name.clone())
            .unwrap_or_default(),
    }
}

fn model_problem(e: &ModelError) -> AbbreviationProblem {
    match e {
        ModelError::AbbreviationEmpty => AbbreviationProblem::Empty,
        ModelError::AbbreviationWhitespace { .. } => AbbreviationProblem::Spaces,
        ModelError::AbbreviationTooLong { .. } => AbbreviationProblem::TooLong,
        _ => AbbreviationProblem::Unprintable,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{ImeAction, ImeEngine};

    fn library_in(dir: &tempfile::TempDir) -> Arc<SnippetLibrary> {
        SnippetLibrary::new(dir.path().join("library").to_string_lossy().into_owned())
    }

    fn draft(folder: &str, abbreviation: &str, body: &str) -> SnippetDraft {
        SnippetDraft {
            id: None,
            folder_id: folder.to_owned(),
            abbreviation: abbreviation.to_owned(),
            label: String::new(),
            body: body.to_owned(),
            enabled: true,
        }
    }

    fn saved(outcome: SaveOutcome) -> String {
        match outcome {
            SaveOutcome::Saved { id } => id,
            SaveOutcome::Refused { problem } => panic!("refused: {problem:?}"),
        }
    }

    fn expands(lib: &Arc<SnippetLibrary>, typed: &str) -> Option<String> {
        let engine = ImeEngine::from_library(Arc::clone(lib), None).expect("engine");
        engine.start_input("notes".into(), false);
        typed
            .chars()
            .flat_map(|c| engine.on_char(c.to_string()))
            .find_map(|a| match a {
                ImeAction::TypeText { text } => Some(text),
                _ => None,
            })
    }

    #[test]
    fn a_new_snippet_is_listed_expands_and_waits_for_sync() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let folders = lib.folders().expect("folders");
        assert_eq!(folders.len(), 1, "the root folder is made on first use");
        assert_eq!(folders[0].path, "Snippets");
        let id = saved(
            lib.save_snippet(draft(&folders[0].id, "ty", "thank you"))
                .expect("save"),
        );

        let listed = lib.snippets().expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        assert_eq!(listed[0].folder_id, folders[0].id);
        assert_eq!(expands(&lib, "ty ").as_deref(), Some("thank you"));

        let store = Store::open(&dir.path().join("library")).expect("open");
        let outbox = store.outbox_read(100).expect("outbox");
        assert!(
            outbox
                .iter()
                .any(|e| e.row_id == id.parse::<Id>().expect("id")),
            "the new snippet is queued for sync"
        );
    }

    #[test]
    fn a_change_keeps_what_the_phone_does_not_edit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let root = lib.folders().expect("folders").remove(0).id;
        let id = saved(lib.save_snippet(draft(&root, "sig", "Ana")).expect("save"));
        {
            let mut store = Store::open(&dir.path().join("library")).expect("open");
            let mut s = store
                .get::<Snippet>(id.parse().expect("id"))
                .expect("get")
                .expect("live");
            s.case_mode = CaseMode::Exact;
            store.put(&s, now()).expect("exact");
        }
        let mut detail = lib.snippet(id.clone()).expect("read").expect("live");
        assert_eq!(detail.body, "Ana");
        detail.body = "Best regards,\nAna".into();
        detail.label = "Signature".into();
        let again = saved(
            lib.save_snippet(SnippetDraft {
                id: Some(detail.id.clone()),
                folder_id: detail.folder_id.clone(),
                abbreviation: "Sig".into(),
                label: detail.label.clone(),
                body: detail.body.clone(),
                enabled: false,
            })
            .expect("save"),
        );
        assert_eq!(again, id, "the same snippet");
        let store = Store::open(&dir.path().join("library")).expect("open");
        let s = store
            .get::<Snippet>(id.parse().expect("id"))
            .expect("get")
            .expect("live");
        assert_eq!(s.case_mode, CaseMode::Exact);
        assert_eq!(s.abbreviation.as_str(), "Sig");
        assert_eq!(s.label, "Signature");
        assert!(!s.enabled);
    }

    #[test]
    fn a_taken_abbreviation_is_refused_and_names_the_other_snippet() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let root = lib.folders().expect("folders").remove(0).id;
        let mut first = draft(&root, ";rty", "Thanks for reaching out");
        first.label = "Reply thanks".into();
        let first_id = saved(lib.save_snippet(first).expect("save"));

        let want = AbbreviationProblem::Taken {
            id: first_id.clone(),
            abbreviation: ";rty".into(),
            name: "Reply thanks".into(),
            folder: "Snippets".into(),
        };
        assert_eq!(
            lib.abbreviation_problem(";RTY".into(), root.clone(), None)
                .expect("check"),
            Some(want.clone()),
            "case is ignored"
        );
        assert_eq!(
            lib.abbreviation_problem(";rty".into(), root.clone(), Some(first_id.clone()))
                .expect("check"),
            None,
            "a snippet does not collide with itself"
        );
        assert_eq!(
            lib.save_snippet(draft(&root, ";Rty", "other"))
                .expect("save"),
            SaveOutcome::Refused { problem: want }
        );
        assert_eq!(
            lib.snippets().expect("list").len(),
            1,
            "nothing was written"
        );
    }

    #[test]
    fn bad_abbreviations_are_refused_before_the_library_is_opened() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let root = lib.folders().expect("folders").remove(0).id;
        for (typed, problem) in [
            ("", AbbreviationProblem::Empty),
            ("a b", AbbreviationProblem::Spaces),
            ("a\u{7}", AbbreviationProblem::Unprintable),
            (&"x".repeat(65), AbbreviationProblem::TooLong),
        ] {
            assert_eq!(
                lib.abbreviation_problem(typed.to_owned(), root.clone(), None)
                    .expect("check"),
                Some(problem.clone())
            );
            assert_eq!(
                lib.save_snippet(draft(&root, typed, "x")).expect("save"),
                SaveOutcome::Refused { problem }
            );
        }
    }

    #[test]
    fn deleting_removes_it_and_a_deleted_snippet_saves_as_new() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let root = lib.folders().expect("folders").remove(0).id;
        let id = saved(
            lib.save_snippet(draft(&root, "brb", "be right back"))
                .expect("save"),
        );
        lib.delete_snippet(id.clone()).expect("delete");
        lib.delete_snippet(id.clone())
            .expect("deleting twice does nothing");
        assert!(lib.snippets().expect("list").is_empty());
        assert_eq!(lib.snippet(id.clone()).expect("read"), None);
        assert_eq!(expands(&lib, "brb "), None);

        let mut stale = draft(&root, "brb", "be right back!");
        stale.id = Some(id.clone());
        let fresh = saved(lib.save_snippet(stale).expect("save"));
        assert_ne!(fresh, id, "a new snippet, not the deleted one back");
        assert_eq!(expands(&lib, "brb ").as_deref(), Some("be right back!"));
    }

    #[test]
    fn an_unknown_folder_is_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let err = lib
            .save_snippet(draft(&new_id().to_string(), "x", "y"))
            .expect_err("refused");
        assert!(matches!(err, FfiError::NotFound(_)), "{err}");
    }

    #[test]
    fn folders_are_a_tree_and_new_snippets_take_their_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lib = library_in(&dir);
        let root = lib.folders().expect("folders").remove(0);
        let (work, replies) = {
            let mut store = Store::open(&dir.path().join("library")).expect("open");
            let root_folder = store
                .get::<Folder>(root.id.parse().expect("id"))
                .expect("get")
                .expect("live");
            let mut work = root_folder.clone();
            work.meta = SyncMeta::new(new_id(), now());
            work.parent_id = Some(root_folder.meta.id);
            work.name = "Work".into();
            work.position = 2;
            let mut replies = work.clone();
            replies.meta = SyncMeta::new(new_id(), now());
            replies.parent_id = Some(work.meta.id);
            replies.name = "Replies".into();
            replies.position = 0;
            replies.defaults.abbreviation_prefix = Some(";".into());
            replies.defaults.case_mode = Some(CaseMode::Exact);
            let mut admin = work.clone();
            admin.meta = SyncMeta::new(new_id(), now());
            admin.name = "Admin".into();
            admin.position = 1;
            store.put(&work, now()).expect("work");
            store.put(&replies, now()).expect("replies");
            store.put(&admin, now()).expect("admin");
            (work.meta.id.to_string(), replies.meta.id.to_string())
        };
        let folders = lib.folders().expect("folders");
        assert_eq!(
            folders
                .iter()
                .map(|f| (f.path.as_str(), f.depth))
                .collect::<Vec<_>>(),
            [
                ("Snippets", 0),
                ("Snippets / Admin", 1),
                ("Snippets / Work", 1),
                ("Snippets / Work / Replies", 2),
            ]
        );
        assert_eq!(folders[3].abbreviation_prefix, ";");
        assert_eq!(folders[2].id, work);

        // Replies defaults to exact case: ";Hi" and ";hi" may both exist there.
        let id = saved(
            lib.save_snippet(draft(&replies, ";Hi", "Hello"))
                .expect("save"),
        );
        let store = Store::open(&dir.path().join("library")).expect("open");
        let s = store
            .get::<Snippet>(id.parse().expect("id"))
            .expect("get")
            .expect("live");
        assert_eq!(s.case_mode, CaseMode::Exact, "the folder's default");
        drop(store);
        assert_eq!(
            lib.abbreviation_problem(";hi".into(), replies.clone(), None)
                .expect("check"),
            None,
            "two exact spellings may both exist"
        );
        assert!(
            lib.abbreviation_problem(";Hi".into(), replies, None)
                .expect("check")
                .is_some()
        );
    }
}
