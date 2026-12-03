//! Pure: a profile's playlists as rows in its encrypted database.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    /// Its videos, in playing order.
    pub videos: Vec<i64>,
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Playlist>> {
    let mut statement = conn.prepare("SELECT id, name FROM playlists ORDER BY name COLLATE NOCASE, id")?;
    let heads: Vec<(i64, String)> = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_, _>>()?;
    heads.into_iter().map(|(id, name)| Ok(Playlist { id, videos: items(conn, id)?, name })).collect()
}

pub fn items(conn: &Connection, playlist: i64) -> rusqlite::Result<Vec<i64>> {
    let mut statement = conn.prepare("SELECT video_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position")?;
    let rows = statement.query_map([playlist], |row| row.get(0))?;
    rows.collect()
}

pub fn create(conn: &Connection, name: &str, now: i64) -> rusqlite::Result<i64> {
    conn.execute("INSERT INTO playlists (name, created_at) VALUES (?1, ?2)", params![name, now])?;
    Ok(conn.last_insert_rowid())
}

pub fn rename(conn: &Connection, playlist: i64, name: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute("UPDATE playlists SET name = ?2 WHERE id = ?1", params![playlist, name])? == 1)
}

pub fn delete(conn: &Connection, playlist: i64) -> rusqlite::Result<()> {
    let transaction = conn.unchecked_transaction()?;
    transaction.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [playlist])?;
    transaction.execute("DELETE FROM playlists WHERE id = ?1", [playlist])?;
    transaction.commit()
}

fn exists(conn: &Connection, sql: &str, id: i64) -> rusqlite::Result<bool> {
    Ok(conn.query_row(sql, [id], |_| Ok(())).optional()?.is_some())
}

/// Puts the video at the end of the playlist. False if either does not exist or it is there.
pub fn add(conn: &Connection, playlist: i64, video: i64) -> rusqlite::Result<bool> {
    if !exists(conn, "SELECT 1 FROM playlists WHERE id = ?1", playlist)? || !exists(conn, "SELECT 1 FROM videos WHERE id = ?1", video)? {
        return Ok(false);
    }
    let added = conn.execute(
        "INSERT OR IGNORE INTO playlist_items (playlist_id, video_id, position)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_items WHERE playlist_id = ?1))",
        params![playlist, video],
    )?;
    Ok(added == 1)
}

/// Writes `order` as the playlist's positions.
fn renumber(conn: &Connection, playlist: i64, order: &[i64]) -> rusqlite::Result<()> {
    let transaction = conn.unchecked_transaction()?;
    for (position, video) in order.iter().enumerate() {
        transaction.execute(
            "UPDATE playlist_items SET position = ?3 WHERE playlist_id = ?1 AND video_id = ?2",
            params![playlist, video, position as i64],
        )?;
    }
    transaction.commit()
}

pub fn remove(conn: &Connection, playlist: i64, video: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM playlist_items WHERE playlist_id = ?1 AND video_id = ?2", params![playlist, video])?;
    renumber(conn, playlist, &items(conn, playlist)?)
}

/// Moves the video to position `to` (clamped to the end).
pub fn move_to(conn: &Connection, playlist: i64, video: i64, to: usize) -> rusqlite::Result<bool> {
    let mut order = items(conn, playlist)?;
    let Some(from) = order.iter().position(|v| *v == video) else { return Ok(false) };
    order.remove(from);
    order.insert(to.min(order.len()), video);
    renumber(conn, playlist, &order)?;
    Ok(true)
}

/// Takes a deleted video out of every playlist.
pub fn forget_video(conn: &Connection, video: i64) -> rusqlite::Result<()> {
    let mut statement = conn.prepare("SELECT playlist_id FROM playlist_items WHERE video_id = ?1")?;
    let lists: Vec<i64> = statement.query_map([video], |row| row.get(0))?.collect::<Result<_, _>>()?;
    for playlist in lists {
        remove(conn, playlist, video)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::fmp4::Index;
    use crate::capture::library::{insert, NewVideo};
    use crate::crypto::random_key;

    fn video(conn: &Connection) -> i64 {
        let v = NewVideo {
            blob: "a".repeat(32),
            thumb: None,
            title: "v".into(),
            page_url: String::new(),
            site: String::new(),
            duration_ms: 1,
            width: 1,
            height: 1,
            bytes: 1,
            mime: "video/mp4".into(),
            index: Index::default(),
        };
        insert(conn, &v, 0).unwrap()
    }

    #[test]
    fn playlists_keep_their_order_through_adds_moves_and_removals() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db"), &random_key()).unwrap();
        let (a, b, c) = (video(&conn), video(&conn), video(&conn));
        let walks = create(&conn, "walks", 1).unwrap();
        let other = create(&conn, "Another", 2).unwrap();
        assert!(add(&conn, walks, a).unwrap());
        assert!(add(&conn, walks, b).unwrap());
        assert!(add(&conn, walks, c).unwrap());
        assert!(!add(&conn, walks, b).unwrap(), "already there");
        assert!(!add(&conn, walks, 999).unwrap(), "no such video");
        assert!(!add(&conn, 999, a).unwrap(), "no such playlist");
        assert!(add(&conn, other, b).unwrap());
        assert_eq!(items(&conn, walks).unwrap(), [a, b, c]);
        assert!(move_to(&conn, walks, c, 0).unwrap());
        assert_eq!(items(&conn, walks).unwrap(), [c, a, b]);
        assert!(move_to(&conn, walks, c, 99).unwrap());
        assert_eq!(items(&conn, walks).unwrap(), [a, b, c]);
        assert!(!move_to(&conn, other, a, 0).unwrap());
        remove(&conn, walks, a).unwrap();
        assert_eq!(items(&conn, walks).unwrap(), [b, c]);
        assert!(add(&conn, walks, a).unwrap());
        assert_eq!(items(&conn, walks).unwrap(), [b, c, a]);
        // Sorted by name, case ignored.
        let all = list(&conn).unwrap();
        assert_eq!(all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Another", "walks"]);
        assert_eq!(all[1].videos, [b, c, a]);
        forget_video(&conn, b).unwrap();
        assert_eq!(items(&conn, walks).unwrap(), [c, a]);
        assert!(items(&conn, other).unwrap().is_empty());
        assert!(rename(&conn, other, "Renamed").unwrap());
        delete(&conn, walks).unwrap();
        assert_eq!(list(&conn).unwrap().len(), 1);
        assert!(items(&conn, walks).unwrap().is_empty());
    }
}
