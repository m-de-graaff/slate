#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;

    #[test]
    fn values_survive_reopening_with_the_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let key = random_key();
        {
            let conn = open(&path, &key).unwrap();
            assert_eq!(get_meta(&conn, "name").unwrap(), None);
            set_meta(&conn, "name", "first").unwrap();
            set_meta(&conn, "name", "second").unwrap();
        }
        let conn = open(&path, &key).unwrap();
        assert_eq!(get_meta(&conn, "name").unwrap(), Some("second".to_string()));
    }

    #[test]
    fn a_different_key_cannot_open_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        {
            let conn = open(&path, &random_key()).unwrap();
            set_meta(&conn, "name", "x").unwrap();
        }
        assert!(open(&path, &random_key()).is_err());
    }

    #[test]
    fn the_database_file_does_not_contain_stored_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let canary = "CANARY-DB-VALUE-0123456789";
        {
            let conn = open(&path, &random_key()).unwrap();
            set_meta(&conn, "canary", canary).unwrap();
        }
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(canary.len()).any(|w| w == canary.as_bytes()));
        assert!(!raw.starts_with(b"SQLite format 3"));
    }
}
