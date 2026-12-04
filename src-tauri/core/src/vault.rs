use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::crypto::{self, CryptoError, KdfParams, Key, WrappedKey, NONCE_LEN, SALT_LEN};

pub const MIN_PASSCODE_LEN: usize = 4;
const HEADER_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("wrong passcode")]
    WrongPasscode,
    #[error("passcode already in use")]
    PasscodeInUse,
    #[error("passcode too short")]
    PasscodeTooShort,
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
}

/// Stored unencrypted. Contains nothing that identifies the profile or its contents.
#[derive(Serialize, Deserialize)]
struct HeaderFile {
    version: u32,
    salt: String,
    kdf: KdfParams,
    nonce: String,
    wrapped_key: String,
}

pub struct Unlocked {
    pub id: String,
    pub dir: PathBuf,
    pub master: Key,
    pub ephemeral: bool,
}

pub struct Vault {
    root: PathBuf,
    kdf: KdfParams,
}

fn new_id() -> String {
    hex::encode(crypto::random_bytes::<16>())
}

fn is_valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn check_length(passcode: &str) -> Result<(), VaultError> {
    if passcode.chars().count() < MIN_PASSCODE_LEN {
        return Err(VaultError::PasscodeTooShort);
    }
    Ok(())
}

fn remove_dir_if_exists(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl Vault {
    pub fn new(root: PathBuf, kdf: KdfParams) -> Self {
        Self { root, kdf }
    }

    fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }

    fn ephemeral_dir(&self) -> PathBuf {
        self.root.join("ephemeral")
    }

    fn profile_ids(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(self.profiles_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str() {
                if is_valid_id(name) && entry.path().is_dir() {
                    ids.push(name.to_string());
                }
            }
        }
        Ok(ids)
    }

    /// Returns the master key if `passcode` opens profile `id`. Any failure, including a
    /// missing or damaged header, is treated as "does not match".
    fn try_open(&self, id: &str, passcode: &str) -> Option<Key> {
        if !is_valid_id(id) {
            return None;
        }
        let text = fs::read_to_string(self.profiles_dir().join(id).join("header.json")).ok()?;
        let header: HeaderFile = serde_json::from_str(&text).ok()?;
        if header.version != HEADER_VERSION {
            return None;
        }
        let salt: [u8; SALT_LEN] = hex::decode(&header.salt).ok()?.try_into().ok()?;
        let nonce: [u8; NONCE_LEN] = hex::decode(&header.nonce).ok()?.try_into().ok()?;
        let ciphertext = hex::decode(&header.wrapped_key).ok()?;
        let kek = crypto::derive_kek(passcode, &salt, header.kdf).ok()?;
        crypto::unwrap_key(&kek, &WrappedKey { nonce, ciphertext }).ok()
    }

    fn write_header(&self, dir: &Path, passcode: &str, master: &Key) -> Result<(), VaultError> {
        let salt = crypto::random_bytes::<SALT_LEN>();
        let kek = crypto::derive_kek(passcode, &salt, self.kdf)?;
        let wrapped = crypto::wrap_key(&kek, master);
        let header = HeaderFile {
            version: HEADER_VERSION,
            salt: hex::encode(salt),
            kdf: self.kdf,
            nonce: hex::encode(wrapped.nonce),
            wrapped_key: hex::encode(&wrapped.ciphertext),
        };
        let json = serde_json::to_string(&header).map_err(io::Error::other)?;
        let tmp = dir.join("header.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, dir.join("header.json"))?;
        Ok(())
    }

    pub fn unlock(&self, passcode: &str) -> Result<Unlocked, VaultError> {
        for id in self.profile_ids()? {
            if let Some(master) = self.try_open(&id, passcode) {
                let dir = self.profiles_dir().join(&id);
                return Ok(Unlocked { id, dir, master, ephemeral: false });
            }
        }
        Err(VaultError::WrongPasscode)
    }

    /// The profiles on this PC, oldest first, so that each keeps its place in the list.
    pub fn profiles(&self) -> io::Result<Vec<String>> {
        let mut found: Vec<(std::time::SystemTime, String)> = self
            .profile_ids()?
            .into_iter()
            .map(|id| {
                let made = fs::metadata(self.profiles_dir().join(&id))
                    .and_then(|m| m.created().or_else(|_| m.modified()))
                    .unwrap_or(std::time::UNIX_EPOCH);
                (made, id)
            })
            .collect();
        found.sort();
        Ok(found.into_iter().map(|(_, id)| id).collect())
    }

    /// Opens profile `id` if `passcode` is its passcode.
    pub fn unlock_profile(&self, id: &str, passcode: &str) -> Result<Unlocked, VaultError> {
        let master = self.try_open(id, passcode).ok_or(VaultError::WrongPasscode)?;
        Ok(Unlocked { id: id.to_string(), dir: self.profiles_dir().join(id), master, ephemeral: false })
    }

    pub fn verify(&self, id: &str, passcode: &str) -> bool {
        self.try_open(id, passcode).is_some()
    }

    pub fn create_profile(&self, passcode: &str) -> Result<Unlocked, VaultError> {
        check_length(passcode)?;
        if self.unlock(passcode).is_ok() {
            return Err(VaultError::PasscodeInUse);
        }
        let id = new_id();
        let dir = self.profiles_dir().join(&id);
        fs::create_dir_all(&dir)?;
        let master = crypto::random_key();
        self.write_header(&dir, passcode, &master)?;
        Ok(Unlocked { id, dir, master, ephemeral: false })
    }

    pub fn change_passcode(&self, id: &str, old: &str, new: &str) -> Result<(), VaultError> {
        check_length(new)?;
        let master = self.try_open(id, old).ok_or(VaultError::WrongPasscode)?;
        if self.unlock(new).is_ok() {
            return Err(VaultError::PasscodeInUse);
        }
        self.write_header(&self.profiles_dir().join(id), new, &master)
    }

    pub fn delete_profile(&self, id: &str, passcode: &str) -> Result<(), VaultError> {
        if !self.verify(id, passcode) {
            return Err(VaultError::WrongPasscode);
        }
        remove_dir_if_exists(&self.profiles_dir().join(id))?;
        Ok(())
    }

    pub fn start_ephemeral(&self) -> Result<Unlocked, VaultError> {
        let id = new_id();
        let dir = self.ephemeral_dir().join(&id);
        fs::create_dir_all(&dir)?;
        Ok(Unlocked { id, dir, master: crypto::random_key(), ephemeral: true })
    }

    pub fn end_ephemeral(&self, id: &str) {
        if is_valid_id(id) {
            let _ = remove_dir_if_exists(&self.ephemeral_dir().join(id));
        }
    }

    pub fn purge_ephemeral(&self) -> io::Result<()> {
        remove_dir_if_exists(&self.ephemeral_dir())
    }

    pub fn reset_everything(&self) -> io::Result<()> {
        remove_dir_if_exists(&self.profiles_dir())?;
        remove_dir_if_exists(&self.ephemeral_dir())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::KdfParams;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::new(dir.path().to_path_buf(), KdfParams::TEST);
        (dir, vault)
    }

    #[test]
    fn profiles_are_listed_oldest_first_and_each_opens_only_with_its_own_passcode() {
        let (_d, v) = vault();
        assert!(v.profiles().unwrap().is_empty());
        let a = v.create_profile("aaaa").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = v.create_profile("bbbb").unwrap();
        assert_eq!(v.profiles().unwrap(), [a.id.clone(), b.id.clone()]);
        assert_eq!(v.unlock_profile(&b.id, "bbbb").unwrap().master, b.master);
        assert!(matches!(v.unlock_profile(&b.id, "aaaa"), Err(VaultError::WrongPasscode)), "another profile's passcode");
        assert!(matches!(v.unlock_profile("../x", "aaaa"), Err(VaultError::WrongPasscode)));
        v.delete_profile(&a.id, "aaaa").unwrap();
        assert_eq!(v.profiles().unwrap(), [b.id]);
    }

    #[test]
    fn unlock_with_no_profiles_is_wrong_passcode() {
        let (_d, v) = vault();
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
    }

    #[test]
    fn created_profile_unlocks_with_its_passcode_to_the_same_key() {
        let (_d, v) = vault();
        let created = v.create_profile("1234").unwrap();
        let opened = v.unlock("1234").unwrap();
        assert_eq!(created.id, opened.id);
        assert_eq!(*created.master, *opened.master);
        assert!(!opened.ephemeral);
        assert!(opened.dir.join("header.json").is_file());
    }

    #[test]
    fn wrong_passcode_is_rejected() {
        let (_d, v) = vault();
        v.create_profile("1234").unwrap();
        assert!(matches!(v.unlock("9999"), Err(VaultError::WrongPasscode)));
    }

    #[test]
    fn short_passcode_is_rejected() {
        let (_d, v) = vault();
        assert!(matches!(v.create_profile("123"), Err(VaultError::PasscodeTooShort)));
    }

    #[test]
    fn passcodes_must_be_unique_and_select_their_own_profile() {
        let (_d, v) = vault();
        let a = v.create_profile("aaaa").unwrap();
        let b = v.create_profile("bbbb").unwrap();
        assert!(matches!(v.create_profile("aaaa"), Err(VaultError::PasscodeInUse)));
        assert_ne!(a.id, b.id);
        assert_eq!(v.unlock("aaaa").unwrap().id, a.id);
        assert_eq!(v.unlock("bbbb").unwrap().id, b.id);
    }

    #[test]
    fn profile_folder_names_are_32_hex_characters() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        assert_eq!(p.id.len(), 32);
        assert!(p.id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(p.dir.file_name().unwrap().to_str().unwrap(), p.id);
    }

    #[test]
    fn change_passcode_keeps_the_master_key() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        v.change_passcode(&p.id, "1234", "5678").unwrap();
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
        assert_eq!(*v.unlock("5678").unwrap().master, *p.master);
    }

    #[test]
    fn change_passcode_checks_old_and_uniqueness_and_length() {
        let (_d, v) = vault();
        let a = v.create_profile("aaaa").unwrap();
        v.create_profile("bbbb").unwrap();
        assert!(matches!(v.change_passcode(&a.id, "zzzz", "cccc"), Err(VaultError::WrongPasscode)));
        assert!(matches!(v.change_passcode(&a.id, "aaaa", "bbbb"), Err(VaultError::PasscodeInUse)));
        assert!(matches!(v.change_passcode(&a.id, "aaaa", "cc"), Err(VaultError::PasscodeTooShort)));
        assert_eq!(v.unlock("aaaa").unwrap().id, a.id);
    }

    #[test]
    fn verify_reports_whether_the_passcode_opens_that_profile() {
        let (_d, v) = vault();
        let a = v.create_profile("aaaa").unwrap();
        let b = v.create_profile("bbbb").unwrap();
        assert!(v.verify(&a.id, "aaaa"));
        assert!(!v.verify(&a.id, "bbbb"));
        assert!(!v.verify(&b.id, "aaaa"));
        assert!(!v.verify("../../etc", "aaaa"));
    }

    #[test]
    fn delete_needs_the_passcode_and_removes_the_folder() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        assert!(matches!(v.delete_profile(&p.id, "9999"), Err(VaultError::WrongPasscode)));
        assert!(p.dir.exists());
        v.delete_profile(&p.id, "1234").unwrap();
        assert!(!p.dir.exists());
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
    }

    #[test]
    fn ephemeral_sessions_live_apart_and_are_removed() {
        let (d, v) = vault();
        let e = v.start_ephemeral().unwrap();
        assert!(e.ephemeral);
        assert!(e.dir.starts_with(d.path().join("ephemeral")));
        assert!(!e.dir.join("header.json").exists());
        v.end_ephemeral(&e.id);
        assert!(!e.dir.exists());
    }

    #[test]
    fn purge_ephemeral_leaves_profiles_alone() {
        let (d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        let e = v.start_ephemeral().unwrap();
        v.purge_ephemeral().unwrap();
        assert!(!e.dir.exists());
        assert!(!d.path().join("ephemeral").exists());
        assert!(p.dir.exists());
    }

    #[test]
    fn reset_everything_removes_all_profiles() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        let e = v.start_ephemeral().unwrap();
        v.reset_everything().unwrap();
        assert!(!p.dir.exists());
        assert!(!e.dir.exists());
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
    }
}
