//! The personal profile and the engine's view of it, shared by the desktop service and the phone
//! (`iamb-ffi`), so both build the same reference set from the same library (architecture §2:
//! one engine on every platform).

use std::collections::{BTreeMap, BTreeSet};

use iamb_core::datetime::{Format, Locale};
use iamb_core::engine::EngineSettings;
use iamb_core::matcher::Delimiters;
use iamb_core::model::{
    Folder, FolderDefaults, Id, Profile, ProfileKind, Snippet, SyncMeta, Timestamp,
};

use crate::{ListOptions, Store, StoreError};

/// Name of the root folder created on first use (the command-line tool uses the same).
pub const ROOT_FOLDER: &str = "Snippets";

/// The snippets of `snippets` that live in one of `folders`, in precedence order: by creation
/// time, then id (the order the command-line tool uses).
#[must_use]
pub fn reference_order(snippets: Vec<Snippet>, folders: &BTreeSet<Id>) -> Vec<Snippet> {
    let mut snippets: Vec<Snippet> = snippets
        .into_iter()
        .filter(|s| folders.contains(&s.folder_id))
        .collect();
    snippets.sort_by_key(|s| (s.meta.created_at, s.meta.id));
    snippets
}

/// The personal profile's snippets in precedence order and the engine settings: what an engine
/// is built from, without passwords.
///
/// # Errors
///
/// Store errors; an invalid setting is reported as [`StoreError::InvalidData`].
pub fn reference_set(
    store: &Store,
    profile: Id,
) -> Result<(Vec<Snippet>, EngineSettings), StoreError> {
    let lib = store.load_library()?;
    let folders: BTreeSet<Id> = lib
        .folders
        .iter()
        .filter(|f| f.profile_id == profile)
        .map(|f| f.meta.id)
        .collect();
    let settings = engine_settings(&store.list_settings()?).map_err(StoreError::InvalidData)?;
    Ok((reference_order(lib.snippets, &folders), settings))
}

/// Engine settings from the store's `date_format`, `time_format`, `locale` and `delimiters`
/// settings; defaults where absent (the command-line tool reads them the same way).
///
/// # Errors
///
/// A readable message when a stored value is invalid.
pub fn engine_settings(map: &BTreeMap<String, String>) -> Result<EngineSettings, String> {
    let mut s = EngineSettings::default();
    if let Some(v) = map.get("date_format") {
        s.date_format = Format::parse(v).map_err(|_| "invalid date_format setting".to_owned())?;
    }
    if let Some(v) = map.get("time_format") {
        s.time_format = Format::parse(v).map_err(|_| "invalid time_format setting".to_owned())?;
    }
    if let Some(v) = map.get("locale") {
        s.locale = Locale::from_tag(v);
    }
    if let Some(v) = map.get("delimiters") {
        s.delimiters = Delimiters::new(v.chars());
    }
    Ok(s)
}

/// Makes sure a personal profile and its root folder exist, and returns the profile's id.
///
/// # Errors
///
/// Store errors.
pub fn ensure_personal_profile(
    store: &mut Store,
    new_id: &mut dyn FnMut() -> Id,
    now: Timestamp,
) -> Result<Id, StoreError> {
    let existing = store
        .list_profiles(ListOptions::LIVE)?
        .into_iter()
        .find(|p| p.kind == ProfileKind::Personal);
    let profile = if let Some(p) = existing {
        p.meta.id
    } else {
        let id = new_id();
        store.put_profile(
            &Profile {
                meta: SyncMeta::new(id, now),
                kind: ProfileKind::Personal,
                name: "Personal".to_owned(),
                owner_user_id: new_id(),
            },
            now,
        )?;
        id
    };
    let has_root = store
        .list_folders(ListOptions::LIVE)?
        .iter()
        .any(|f| f.profile_id == profile && f.parent_id.is_none());
    if !has_root {
        let folder = Folder {
            meta: SyncMeta::new(new_id(), now),
            profile_id: profile,
            parent_id: None,
            name: ROOT_FOLDER.to_owned(),
            position: 0,
            member_permission: None,
            defaults: FolderDefaults::default(),
        };
        store.put_folder(&folder, now)?;
    }
    Ok(profile)
}
