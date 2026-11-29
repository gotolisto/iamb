//! Where password values live (ADR-0032): the system's secret store.
//!
//! | System | Store | Entry |
//! | --- | --- | --- |
//! | Windows | Credential Manager, a generic credential | target `<id>.iamb-password` |
//! | macOS | the login Keychain, a generic password | service `iamb-password`, account `<id>` |
//! | Other (development and tests) | a file per password in `<data root>/passwords`, user-only | `<id>` |
//!
//! On other systems the value is only as protected as the user's files; the docs say so. The
//! service is the only reader and writer. A value never reaches a log, an IPC answer or the
//! database: it is read when the password is typed, held in a [`Sensitive`] and wiped after.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iamb_core::model::Id;
use iamb_core::sensitive::Sensitive;

/// The secret store's service name for passwords.
pub const SERVICE: &str = "iamb-password";

/// Reads and writes password values.
pub trait Vault: Send + Sync {
    /// The value of password `id`; `None` when the store has none.
    ///
    /// # Errors
    ///
    /// The store could not be read.
    fn read(&self, id: Id) -> io::Result<Option<Sensitive<String>>>;

    /// Sets the value of password `id`.
    ///
    /// # Errors
    ///
    /// The store could not be written.
    fn write(&self, id: Id, value: &Sensitive<String>) -> io::Result<()>;

    /// Removes the value of password `id`; nothing to remove is not an error.
    ///
    /// # Errors
    ///
    /// The store could not be written.
    fn remove(&self, id: Id) -> io::Result<()>;
}

/// The secret store of this system (module docs).
#[must_use]
pub fn platform_vault(data_root: &Path) -> Arc<dyn Vault> {
    #[cfg(any(target_os = "macos", windows))]
    {
        let _ = data_root;
        Arc::new(KeychainVault)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Arc::new(FileVault::new(data_root.join("passwords")))
    }
}

/// The Credential Manager (Windows) or the Keychain (macOS), through `keyring`.
#[cfg(any(target_os = "macos", windows))]
pub struct KeychainVault;

#[cfg(any(target_os = "macos", windows))]
impl KeychainVault {
    fn entry(id: Id) -> io::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, &id.to_string()).map_err(io::Error::other)
    }
}

#[cfg(any(target_os = "macos", windows))]
impl Vault for KeychainVault {
    fn read(&self, id: Id) -> io::Result<Option<Sensitive<String>>> {
        match Self::entry(id)?.get_password() {
            Ok(value) => Ok(Some(Sensitive::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(io::Error::other(e)),
        }
    }

    fn write(&self, id: Id, value: &Sensitive<String>) -> io::Result<()> {
        Self::entry(id)?
            .set_password(value.expose())
            .map_err(io::Error::other)
    }

    fn remove(&self, id: Id) -> io::Result<()> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(io::Error::other(e)),
        }
    }
}

/// One file per password in a user-only directory: for development and tests only.
pub struct FileVault {
    dir: PathBuf,
}

impl FileVault {
    /// A vault in `dir`, created (user-only) on the first write.
    #[must_use]
    pub const fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, id: Id) -> PathBuf {
        self.dir.join(id.to_string())
    }
}

impl Vault for FileVault {
    fn read(&self, id: Id) -> io::Result<Option<Sensitive<String>>> {
        match std::fs::read_to_string(self.path(id)) {
            Ok(value) => Ok(Some(Sensitive::new(value))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write(&self, id: Id, value: &Sensitive<String>) -> io::Result<()> {
        let mut dirs = std::fs::DirBuilder::new();
        dirs.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dirs.mode(0o700);
        }
        dirs.create(&self.dir)?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(self.path(id))?;
        io::Write::write_all(&mut file, value.expose().as_bytes())?;
        file.sync_all()
    }

    fn remove(&self, id: Id) -> io::Result<()> {
        match std::fs::remove_file(self.path(id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_vault_keeps_reads_and_removes_a_value() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = FileVault::new(dir.path().join("passwords"));
        let id = Id::from_bytes([3; 16]);
        assert!(vault.read(id).expect("read").is_none());
        vault
            .write(id, &Sensitive::new("hunter2".to_owned()))
            .expect("write");
        assert_eq!(
            vault.read(id).expect("read").map(Sensitive::into_inner),
            Some("hunter2".to_owned())
        );
        vault
            .write(id, &Sensitive::new("other".to_owned()))
            .expect("write");
        assert_eq!(
            vault.read(id).expect("read").map(Sensitive::into_inner),
            Some("other".to_owned())
        );
        vault.remove(id).expect("remove");
        vault.remove(id).expect("remove twice");
        assert!(vault.read(id).expect("read").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_vault_is_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = FileVault::new(dir.path().join("passwords"));
        let id = Id::from_bytes([4; 16]);
        vault
            .write(id, &Sensitive::new("x".to_owned()))
            .expect("write");
        let mode = |p: &Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("passwords")), 0o700);
        assert_eq!(mode(&vault.path(id)), 0o600);
    }
}
