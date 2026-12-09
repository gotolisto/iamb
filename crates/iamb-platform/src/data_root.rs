//! The name of the default data root, and the move from the name it had before the app was
//! called lambexpand.
//!
//! The service, the UI host and the command-line interface each derive the default root from
//! the environment (`IAMB_DATA_DIR` and `--data-dir` are used as given and never moved). Each
//! then calls [`adopt_legacy_root`] with the root and the one the same system used before:
//!
//! - The root exists: it is used, and a legacy folder beside it is left alone (never merged).
//! - Only the legacy folder exists: it is renamed to the root. A rename within one directory
//!   is atomic, so a library is never half moved, and its permissions (mode `0700`, or the
//!   protected DACL on Windows) go with it.
//! - The rename fails: if another process has just made the root (two started at once), the
//!   root is used; otherwise (on Windows, a file inside is still open, say an older version is
//!   running) the legacy folder is used this time and the move is tried again at the next
//!   start. Every process decides the same way, so they agree on the root.

use std::fs;
use std::path::{Path, PathBuf};

/// The default root under the home directory on macOS.
pub const MAC_DIR: &str = "Library/Application Support/lambexpand";
/// The default root under the home directory on macOS, before the rename.
pub const MAC_LEGACY_DIR: &str = "Library/Application Support/Iamb";
/// The default root's name under the roaming `AppData` folder on Windows.
pub const WINDOWS_DIR: &str = "lambexpand";
/// The default root's name under the roaming `AppData` folder on Windows, before the rename.
pub const WINDOWS_LEGACY_DIR: &str = "Iamb";
/// The default root's name under `$XDG_DATA_HOME` (or `~/.local/share`) elsewhere.
pub const UNIX_DIR: &str = "lambexpand";
/// The default root's name under `$XDG_DATA_HOME` (or `~/.local/share`), before the rename.
pub const UNIX_LEGACY_DIR: &str = "iamb";

/// The root to use: `root`, after moving `legacy` there when only `legacy` exists (the
/// module's rules).
#[must_use]
pub fn adopt_legacy_root(root: PathBuf, legacy: &Path) -> PathBuf {
    let exists = |p: &Path| fs::symlink_metadata(p).is_ok();
    if exists(&root) || legacy == root {
        return root;
    }
    match fs::symlink_metadata(legacy) {
        Ok(meta) if meta.is_dir() => {}
        _ => return root,
    }
    match fs::rename(legacy, &root) {
        Ok(()) => root,
        Err(_) if exists(&root) => root,
        Err(_) => legacy.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::TempDir::new().expect("temp dir");
        let root = tmp.path().join("lambexpand");
        let legacy = tmp.path().join("Iamb");
        (tmp, root, legacy)
    }

    #[test]
    fn nothing_there_is_the_new_root_and_nothing_is_made() {
        let (_tmp, root, legacy) = dirs();
        assert_eq!(adopt_legacy_root(root.clone(), &legacy), root);
        assert!(!root.exists());
        assert!(!legacy.exists());
    }

    #[test]
    fn the_legacy_folder_is_moved_with_everything_in_it() {
        let (_tmp, root, legacy) = dirs();
        fs::create_dir_all(legacy.join("logs")).expect("mkdir");
        fs::write(legacy.join("library.db"), b"snippets").expect("write");
        assert_eq!(adopt_legacy_root(root.clone(), &legacy), root);
        assert!(!legacy.exists());
        assert_eq!(
            fs::read(root.join("library.db")).expect("read"),
            b"snippets"
        );
        assert!(root.join("logs").is_dir());
        // A second start finds the new root and does nothing.
        assert_eq!(adopt_legacy_root(root.clone(), &legacy), root);
    }

    #[test]
    fn an_existing_root_wins_and_the_legacy_folder_is_left_alone() {
        let (_tmp, root, legacy) = dirs();
        fs::create_dir_all(&root).expect("mkdir");
        fs::create_dir_all(&legacy).expect("mkdir");
        fs::write(legacy.join("library.db"), b"old").expect("write");
        assert_eq!(adopt_legacy_root(root.clone(), &legacy), root);
        assert!(!root.join("library.db").exists());
        assert_eq!(fs::read(legacy.join("library.db")).expect("read"), b"old");
    }

    #[test]
    fn a_legacy_file_that_is_not_a_folder_is_not_moved() {
        let (_tmp, root, legacy) = dirs();
        fs::write(&legacy, b"x").expect("write");
        assert_eq!(adopt_legacy_root(root.clone(), &legacy), root);
        assert!(legacy.is_file());
        assert!(!root.exists());
    }

    #[test]
    fn a_failed_move_keeps_the_legacy_folder() {
        // The root's parent is missing, so the rename fails and nothing makes the root.
        let (tmp, _, legacy) = dirs();
        fs::create_dir_all(&legacy).expect("mkdir");
        let root = tmp.path().join("missing").join("lambexpand");
        assert_eq!(adopt_legacy_root(root.clone(), &legacy), legacy);
        assert!(legacy.is_dir());
    }
}
