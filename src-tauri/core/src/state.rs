use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::crypto::KdfParams;
use crate::error::AppError;
use crate::session::{ProfileInfo, Session};
use crate::settings::{self, Settings};
use crate::vault::{Unlocked, Vault};

pub struct AppState {
    vault: Vault,
    session: Mutex<Option<Session>>,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    failed_unlocks: AtomicU32,
}

impl AppState {
    pub fn new(data_root: PathBuf, kdf: KdfParams) -> io::Result<Self> {
        let vault = Vault::new(data_root.join("data"), kdf);
        vault.purge_ephemeral()?;
        let settings_path = data_root.join("settings.json");
        let settings = settings::load(&settings_path);
        Ok(Self {
            vault,
            session: Mutex::new(None),
            settings: Mutex::new(settings),
            settings_path,
            failed_unlocks: AtomicU32::new(0),
        })
    }

    fn guard(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Closes whatever is open, then opens `unlocked` as the current session.
    fn install(&self, unlocked: Unlocked) -> Result<ProfileInfo, AppError> {
        self.lock();
        let session = Session::open(unlocked)?;
        let info = session.info()?;
        *self.guard() = Some(session);
        Ok(info)
    }

    pub fn status(&self) -> Result<Option<ProfileInfo>, AppError> {
        match self.guard().as_ref() {
            Some(session) => Ok(Some(session.info()?)),
            None => Ok(None),
        }
    }

    pub fn unlock(&self, passcode: &str) -> Result<ProfileInfo, AppError> {
        match self.vault.unlock(passcode) {
            Ok(unlocked) => {
                self.failed_unlocks.store(0, Ordering::Relaxed);
                self.install(unlocked)
            }
            Err(e) => {
                self.failed_unlocks.fetch_add(1, Ordering::Relaxed);
                Err(e.into())
            }
        }
    }

    pub fn profiles(&self) -> Result<Vec<String>, AppError> {
        Ok(self.vault.profiles()?)
    }

    pub fn unlock_profile(&self, id: &str, passcode: &str) -> Result<ProfileInfo, AppError> {
        match self.vault.unlock_profile(id, passcode) {
            Ok(unlocked) => {
                self.failed_unlocks.store(0, Ordering::Relaxed);
                self.install(unlocked)
            }
            Err(e) => {
                self.failed_unlocks.fetch_add(1, Ordering::Relaxed);
                Err(e.into())
            }
        }
    }

    /// Makes a new profile from the launch screen and opens it.
    pub fn create_and_open(&self, passcode: &str) -> Result<ProfileInfo, AppError> {
        let unlocked = self.vault.create_profile(passcode)?;
        self.install(unlocked)
    }

    pub fn start_ephemeral(&self) -> Result<ProfileInfo, AppError> {
        let unlocked = self.vault.start_ephemeral()?;
        self.install(unlocked)
    }

    /// Closes the current session. Returns true if one was open.
    pub fn lock(&self) -> bool {
        let Some(session) = self.guard().take() else {
            return false;
        };
        let ephemeral_id = session.is_ephemeral().then(|| session.id().to_string());
        // Drop first: Windows cannot delete a folder while the database file is open.
        drop(session);
        if let Some(id) = ephemeral_id {
            self.vault.end_ephemeral(&id);
        }
        true
    }

    pub fn with_session<T>(
        &self,
        f: impl FnOnce(&Session) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        match self.guard().as_ref() {
            Some(session) => f(session),
            None => Err(AppError::Locked),
        }
    }

    /// Id of the open profile, or an error if locked or ephemeral.
    fn persistent_id(&self) -> Result<String, AppError> {
        self.with_session(|session| {
            if session.is_ephemeral() {
                Err(AppError::Ephemeral)
            } else {
                Ok(session.id().to_string())
            }
        })
    }

    pub fn create_profile(&self, passcode: &str) -> Result<(), AppError> {
        self.with_session(|_| Ok(()))?;
        self.vault.create_profile(passcode)?;
        Ok(())
    }

    pub fn change_passcode(&self, old: &str, new: &str) -> Result<(), AppError> {
        let id = self.persistent_id()?;
        self.vault.change_passcode(&id, old, new)?;
        Ok(())
    }

    pub fn delete_current_profile(&self, passcode: &str) -> Result<(), AppError> {
        let id = self.persistent_id()?;
        if !self.vault.verify(&id, passcode) {
            return Err(AppError::WrongPasscode);
        }
        self.lock();
        self.vault.delete_profile(&id, passcode)?;
        Ok(())
    }

    pub fn reset_everything(&self) -> Result<(), AppError> {
        self.lock();
        self.vault.reset_everything()?;
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub fn update_settings(&self, settings: Settings) -> Result<(), AppError> {
        settings::save(&self.settings_path, &settings)?;
        *self.settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = settings;
        Ok(())
    }

    pub fn failed_unlocks(&self) -> u32 {
        self.failed_unlocks.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::KdfParams;

    fn state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::new(dir.path().to_path_buf(), KdfParams::TEST).unwrap();
        (dir, state)
    }

    /// Starts an ephemeral session, creates a profile with `passcode`, then locks.
    fn make_profile(state: &AppState, passcode: &str) {
        state.start_ephemeral().unwrap();
        state.create_profile(passcode).unwrap();
        state.lock();
    }

    #[test]
    fn starts_locked() {
        let (_d, s) = state();
        assert_eq!(s.status().unwrap(), None);
        assert!(matches!(s.with_session(|_| Ok(())), Err(AppError::Locked)));
        assert!(!s.lock());
    }

    #[test]
    fn creating_a_profile_needs_an_open_session() {
        let (_d, s) = state();
        assert!(matches!(s.create_profile("1234"), Err(AppError::Locked)));
    }

    #[test]
    fn unlock_opens_the_matching_profile_and_lock_closes_it() {
        let (_d, s) = state();
        make_profile(&s, "1234");
        let info = s.unlock("1234").unwrap();
        assert!(!info.ephemeral);
        assert_eq!(s.status().unwrap(), Some(info));
        assert!(s.lock());
        assert_eq!(s.status().unwrap(), None);
        assert!(matches!(s.with_session(|_| Ok(())), Err(AppError::Locked)));
    }

    #[test]
    fn wrong_passcodes_are_counted_and_reset_on_success() {
        let (_d, s) = state();
        make_profile(&s, "1234");
        assert!(matches!(s.unlock("0000"), Err(AppError::WrongPasscode)));
        assert!(matches!(s.unlock("1111"), Err(AppError::WrongPasscode)));
        assert_eq!(s.failed_unlocks(), 2);
        s.unlock("1234").unwrap();
        assert_eq!(s.failed_unlocks(), 0);
    }

    #[test]
    fn ephemeral_folder_is_removed_on_lock() {
        let (d, s) = state();
        let info = s.start_ephemeral().unwrap();
        assert!(info.ephemeral);
        let dir = d.path().join("data").join("ephemeral").join(&info.id);
        assert!(dir.is_dir());
        assert!(s.lock());
        assert!(!dir.exists());
    }

    #[test]
    fn leftover_ephemeral_folders_are_purged_at_startup() {
        let dir = tempfile::tempdir().unwrap();
        let leftover = dir.path().join("data").join("ephemeral").join("0".repeat(32));
        std::fs::create_dir_all(&leftover).unwrap();
        let _state = AppState::new(dir.path().to_path_buf(), KdfParams::TEST).unwrap();
        assert!(!leftover.exists());
    }

    #[test]
    fn unlocking_while_a_session_is_open_switches_profile() {
        let (_d, s) = state();
        make_profile(&s, "aaaa");
        make_profile(&s, "bbbb");
        let a = s.unlock("aaaa").unwrap();
        let b = s.unlock("bbbb").unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(s.status().unwrap().unwrap().id, b.id);
    }

    #[test]
    fn change_passcode_applies_to_the_open_profile() {
        let (_d, s) = state();
        make_profile(&s, "1234");
        let info = s.unlock("1234").unwrap();
        assert!(matches!(s.change_passcode("0000", "5678"), Err(AppError::WrongPasscode)));
        s.change_passcode("1234", "5678").unwrap();
        s.lock();
        assert!(matches!(s.unlock("1234"), Err(AppError::WrongPasscode)));
        assert_eq!(s.unlock("5678").unwrap().id, info.id);
    }

    #[test]
    fn ephemeral_sessions_cannot_change_passcode_or_be_deleted() {
        let (_d, s) = state();
        s.start_ephemeral().unwrap();
        assert!(matches!(s.change_passcode("1234", "5678"), Err(AppError::Ephemeral)));
        assert!(matches!(s.delete_current_profile("1234"), Err(AppError::Ephemeral)));
    }

    #[test]
    fn delete_current_profile_checks_the_passcode_then_locks_and_removes() {
        let (d, s) = state();
        make_profile(&s, "1234");
        let info = s.unlock("1234").unwrap();
        let dir = d.path().join("data").join("profiles").join(&info.id);
        assert!(matches!(s.delete_current_profile("0000"), Err(AppError::WrongPasscode)));
        assert!(s.status().unwrap().is_some());
        s.delete_current_profile("1234").unwrap();
        assert_eq!(s.status().unwrap(), None);
        assert!(!dir.exists());
    }

    #[test]
    fn reset_everything_locks_and_removes_all_profiles() {
        let (d, s) = state();
        make_profile(&s, "1234");
        s.unlock("1234").unwrap();
        s.reset_everything().unwrap();
        assert_eq!(s.status().unwrap(), None);
        assert!(!d.path().join("data").join("profiles").exists());
        assert!(matches!(s.unlock("1234"), Err(AppError::WrongPasscode)));
    }

    #[test]
    fn settings_update_is_saved_to_disk() {
        let (d, s) = state();
        let mut settings = s.settings();
        settings.idle_lock_secs = 60;
        s.update_settings(settings.clone()).unwrap();
        assert_eq!(s.settings(), settings);
        let reloaded = AppState::new(d.path().to_path_buf(), KdfParams::TEST).unwrap();
        assert_eq!(reloaded.settings().idle_lock_secs, 60);
    }
}
