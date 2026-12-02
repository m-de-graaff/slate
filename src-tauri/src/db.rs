use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::crypto::Key;

pub fn open(path: &Path, key: &Key) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    let hex_key = Zeroizing::new(hex::encode(&key[..]));
    let pragma = Zeroizing::new(format!("x'{}'", hex_key.as_str()));
    conn.pragma_update(None, "key", pragma.as_str())?;
    // Keep SQLite's temporary tables and indices out of plaintext temp files.
    conn.execute_batch("PRAGMA temp_store = MEMORY;")?;
    // Fails with NotADatabase here if the key is wrong.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;",
    )?;
    Ok(conn)
}

pub fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0))
        .optional()
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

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
