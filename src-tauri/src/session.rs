use std::io;

use rusqlite::Connection;
use serde::Serialize;

use crate::crypto::{self, Key};
use crate::db;
use crate::media::MediaStore;
use crate::names;
use crate::vault::Unlocked;

pub const MAX_NAME_LEN: usize = 40;
const DB_KEY_INFO: &str = "slate/db/v1";
const MEDIA_KEY_INFO: &str = "slate/media/v1";

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("invalid profile name")]
    InvalidName,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    pub ephemeral: bool,
}

/// An unlocked profile. Dropping it closes the database and wipes the keys from memory.
pub struct Session {
    id: String,
    ephemeral: bool,
    master: Key,
    db: Connection,
    media: MediaStore,
}

impl Session {
    pub fn open(unlocked: Unlocked) -> Result<Self, SessionError> {
        let db = db::open(
            &unlocked.dir.join("library.db"),
            &crypto::subkey(&unlocked.master, DB_KEY_INFO),
        )?;
        let media = MediaStore::new(
            unlocked.dir.join("media"),
            crypto::subkey(&unlocked.master, MEDIA_KEY_INFO),
        )?;
        // A download the app could not finish (it was killed) leaves a partial blob.
        media.remove_partials();
        if db::get_meta(&db, "name")?.is_none() {
            db::set_meta(&db, "name", &names::generate())?;
        }
        Ok(Self {
            id: unlocked.id,
            ephemeral: unlocked.ephemeral,
            master: unlocked.master,
            db,
            media,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_ephemeral(&self) -> bool {
        self.ephemeral
    }

    pub fn info(&self) -> Result<ProfileInfo, SessionError> {
        Ok(ProfileInfo {
            id: self.id.clone(),
            name: db::get_meta(&self.db, "name")?.unwrap_or_default(),
            ephemeral: self.ephemeral,
        })
    }

    pub fn rename(&self, name: &str) -> Result<(), SessionError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
            return Err(SessionError::InvalidName);
        }
        db::set_meta(&self.db, "name", name)?;
        Ok(())
    }

    pub fn db(&self) -> &Connection {
        &self.db
    }

    pub fn media(&self) -> &MediaStore {
        &self.media
    }

    /// For later pieces that need their own key (saved logins use "slate/cookies/v1").
    pub fn subkey(&self, info: &str) -> Key {
        crypto::subkey(&self.master, info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::KdfParams;
    use crate::names::NAMES;
    use crate::vault::Vault;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::new(dir.path().to_path_buf(), KdfParams::TEST);
        (dir, vault)
    }

    #[test]
    fn a_new_profile_gets_a_neutral_name_that_persists() {
        let (_d, v) = vault();
        let first = Session::open(v.create_profile("1234").unwrap()).unwrap();
        let info = first.info().unwrap();
        assert!(NAMES.contains(&info.name.as_str()));
        assert!(!info.ephemeral);
        assert_eq!(info.id, first.id());
        drop(first);
        let again = Session::open(v.unlock("1234").unwrap()).unwrap();
        assert_eq!(again.info().unwrap(), info);
    }

    #[test]
    fn rename_trims_and_persists() {
        let (_d, v) = vault();
        let s = Session::open(v.create_profile("1234").unwrap()).unwrap();
        s.rename("  Reading list  ").unwrap();
        drop(s);
        let s = Session::open(v.unlock("1234").unwrap()).unwrap();
        assert_eq!(s.info().unwrap().name, "Reading list");
    }

    #[test]
    fn rename_rejects_empty_and_overlong_names() {
        let (_d, v) = vault();
        let s = Session::open(v.create_profile("1234").unwrap()).unwrap();
        assert!(matches!(s.rename("   "), Err(SessionError::InvalidName)));
        assert!(matches!(s.rename(&"x".repeat(41)), Err(SessionError::InvalidName)));
        s.rename(&"x".repeat(40)).unwrap();
    }

    #[test]
    fn media_written_in_one_session_is_readable_in_the_next() {
        let (_d, v) = vault();
        let s = Session::open(v.create_profile("1234").unwrap()).unwrap();
        let id = s.media().put(&b"clip"[..]).unwrap();
        drop(s);
        let s = Session::open(v.unlock("1234").unwrap()).unwrap();
        assert_eq!(s.media().read_range(&id, 0, 10).unwrap(), b"clip");
    }

    #[test]
    fn ephemeral_sessions_work_and_report_ephemeral() {
        let (_d, v) = vault();
        let s = Session::open(v.start_ephemeral().unwrap()).unwrap();
        assert!(s.is_ephemeral());
        assert!(s.info().unwrap().ephemeral);
        let id = s.media().put(&b"clip"[..]).unwrap();
        assert_eq!(s.media().read_range(&id, 0, 10).unwrap(), b"clip");
    }
}
