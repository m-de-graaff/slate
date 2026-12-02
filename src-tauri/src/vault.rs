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
