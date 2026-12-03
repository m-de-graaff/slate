//! Pure: the phones paired with a profile, as rows in its encrypted database.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::crypto::{self, Key, KEY_LEN};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub added_at: i64,
    pub last_seen: Option<i64>,
}

pub fn add(conn: &Connection, name: &str, now: i64) -> rusqlite::Result<([u8; 16], Key)> {
    let id = crypto::random_bytes::<16>();
    let key = crypto::random_key();
    conn.execute(
        "INSERT INTO devices (id, name, key, added_at) VALUES (?1, ?2, ?3, ?4)",
        params![hex::encode(id), name, &key[..], now],
    )?;
    Ok((id, key))
}

pub fn key(conn: &Connection, id: &[u8; 16]) -> rusqlite::Result<Option<Key>> {
    let found: Option<Vec<u8>> =
        conn.query_row("SELECT key FROM devices WHERE id = ?1", [hex::encode(id)], |row| row.get(0)).optional()?;
    Ok(found.and_then(|bytes| {
        let bytes = Zeroizing::new(bytes);
        (bytes.len() == KEY_LEN).then(|| {
            let mut key: Key = Zeroizing::new([0u8; KEY_LEN]);
            key.copy_from_slice(&bytes);
            key
        })
    }))
}

pub fn seen(conn: &Connection, id: &[u8; 16], now: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE devices SET last_seen = ?2 WHERE id = ?1", params![hex::encode(id), now])?;
    Ok(())
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Device>> {
    let mut statement = conn.prepare("SELECT id, name, added_at, last_seen FROM devices ORDER BY added_at, id")?;
    let rows = statement.query_map([], |row| Ok(Device { id: row.get(0)?, name: row.get(1)?, added_at: row.get(2)?, last_seen: row.get(3)? }))?;
    rows.collect()
}

pub fn remove(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM devices WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paired_phone_is_remembered_with_its_key_until_removed() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db"), &crypto::random_key()).unwrap();
        let (id, given) = add(&conn, "Pixel", 100).unwrap();
        assert_eq!(key(&conn, &id).unwrap().unwrap(), given);
        assert_eq!(key(&conn, &[0; 16]).unwrap(), None);
        seen(&conn, &id, 150).unwrap();
        let all = list(&conn).unwrap();
        assert_eq!(all, [Device { id: hex::encode(id), name: "Pixel".into(), added_at: 100, last_seen: Some(150) }]);
        remove(&conn, &hex::encode(id)).unwrap();
        assert_eq!(key(&conn, &id).unwrap(), None);
        assert!(list(&conn).unwrap().is_empty());
    }
}
