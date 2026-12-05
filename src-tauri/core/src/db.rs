use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::crypto::Key;

/// Every table of a profile database. Safe to run on a database that already has them, which
/// is how a profile made by an earlier version gains the newer tables.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
    CREATE TABLE IF NOT EXISTS cookies (
        name TEXT NOT NULL,
        value TEXT NOT NULL,
        domain TEXT NOT NULL,
        path TEXT NOT NULL,
        expires INTEGER,
        http_only INTEGER NOT NULL,
        secure INTEGER NOT NULL,
        same_site INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS bookmarks (
        url TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        added_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS visits (
        url TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        last_visit INTEGER NOT NULL,
        count INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS videos (
        id INTEGER PRIMARY KEY,
        blob TEXT NOT NULL,
        thumb TEXT,
        title TEXT NOT NULL,
        page_url TEXT NOT NULL,
        site TEXT NOT NULL,
        duration_ms INTEGER NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        bytes INTEGER NOT NULL,
        mime TEXT NOT NULL,
        idx TEXT NOT NULL,
        added_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS playlists (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        created_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS playlist_items (
        playlist_id INTEGER NOT NULL,
        video_id INTEGER NOT NULL,
        position INTEGER NOT NULL,
        PRIMARY KEY (playlist_id, video_id)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS devices (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        key BLOB NOT NULL,
        added_at INTEGER NOT NULL,
        last_seen INTEGER
    ) STRICT;
";

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)?;
    crate::scripts::init(conn)?;
    crate::scriptindex::init(conn)?;
    crate::extensions::init(conn)?;
    crate::kept::init(conn)
}

pub fn open(path: &Path, key: &Key) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    let hex_key = Zeroizing::new(hex::encode(&key[..]));
    let pragma = Zeroizing::new(format!("x'{}'", hex_key.as_str()));
    conn.pragma_update(None, "key", pragma.as_str())?;
    // Keep SQLite's temporary tables and indices out of plaintext temp files.
    conn.execute_batch("PRAGMA temp_store = MEMORY;")?;
    // Fails with NotADatabase here if the key is wrong.
    init(&conn)?;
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

    #[test]
    fn a_new_database_has_every_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(&dir.path().join("t.db"), &random_key()).unwrap();
        for table in ["meta", "cookies", "bookmarks", "visits", "videos", "playlists", "playlist_items", "devices"] {
            let found: i64 = conn
                .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |row| row.get(0))
                .unwrap();
            assert_eq!(found, 1, "{table}");
        }
        // Opening again changes nothing and loses nothing.
        set_meta(&conn, "k", "v").unwrap();
        init(&conn).unwrap();
        assert_eq!(get_meta(&conn, "k").unwrap().as_deref(), Some("v"));
    }
}
