//! `iamb remove`.

use std::path::Path;

use std::collections::BTreeMap;

use iamb_core::model::{Abbreviation, Folder, Id, Snippet};
use iamb_ipc::{RequestBody, ResponseBody};
use iamb_store::ListOptions;

use super::folders::{folder_map, folder_map_of};
use crate::cli::RemoveArgs;
use crate::error::CliError;
use crate::output;
use crate::service::{self, Backend, unexpected};

/// Runs the command.
pub fn run(data_dir: &Path, args: &RemoveArgs) -> Result<(), CliError> {
    let key = Abbreviation::new(&args.abbreviation)
        .map_err(|e| CliError::new(format!("invalid abbreviation {:?}: {e}", args.abbreviation)))?
        .fold_key();
    // The spelling as typed wins; otherwise the one snippet whose abbreviation folds alike. Two
    // `exact` snippets can differ only in case, and then the spelling has to say which.
    let find = |folders: &BTreeMap<Id, Folder>, snippets: Vec<Snippet>| {
        let mut alike: Vec<Snippet> = snippets
            .into_iter()
            .filter(|sn| folders.contains_key(&sn.folder_id) && sn.abbreviation.fold_key() == key)
            .collect();
        if let Some(i) = alike
            .iter()
            .position(|sn| sn.abbreviation.as_str() == args.abbreviation)
        {
            return Ok(alike.swap_remove(i));
        }
        match alike.len() {
            0 => Err(CliError::new(format!(
                "no snippet with abbreviation {:?}",
                args.abbreviation
            ))),
            1 => Ok(alike.swap_remove(0)),
            _ => {
                let mut spellings: Vec<String> = alike
                    .iter()
                    .map(|sn| format!("{:?}", sn.abbreviation.as_str()))
                    .collect();
                spellings.sort();
                Err(CliError::new(format!(
                    "{:?} fits several snippets ({}): type the abbreviation exactly as it is written",
                    args.abbreviation,
                    spellings.join(", ")
                )))
            }
        }
    };
    let snippet = match service::open(data_dir)? {
        Backend::Local(mut s) => {
            let folders = folder_map(&s)?;
            let snippet = find(&folders, s.store.list_snippets(ListOptions::LIVE)?)?;
            s.store.delete_snippet(snippet.meta.id, s.now)?;
            snippet
        }
        Backend::Service(mut r) => {
            let folders = folder_map_of(r.profile, r.folders()?);
            let snippet = find(&folders, r.snippets()?)?;
            match r.call(RequestBody::DeleteSnippet {
                id: snippet.meta.id,
            })? {
                ResponseBody::Done {} => {}
                _ => return Err(unexpected()),
            }
            snippet
        }
    };
    output::line(&format!("Removed {}", snippet.abbreviation.as_str()));
    Ok(())
}
