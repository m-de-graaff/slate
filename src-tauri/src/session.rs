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
