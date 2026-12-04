//! Pure: the saved videos of a profile as rows in its encrypted database. Their contents are
//! blobs in the profile's media store.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::fmp4::Index;

pub struct NewVideo {
    pub blob: String,
    pub thumb: Option<String>,
    pub title: String,
    pub page_url: String,
    pub site: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub mime: String,
    pub index: Index,
}

/// A saved video as the interface sees it.
#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Video {
    pub id: i64,
    pub title: String,
    pub page_url: String,
    pub site: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub added_at: i64,
    pub has_thumb: bool,
}

/// What a player needs to read a saved video. Never sent to the interface whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Stored {
    pub blob: String,
    pub thumb: Option<String>,
    pub mime: String,
    pub index: Index,
}

const COLUMNS: &str = "id, title, page_url, site, duration_ms, width, height, bytes, added_at, thumb IS NOT NULL";

fn video(row: &Row) -> rusqlite::Result<Video> {
    Ok(Video {
        id: row.get(0)?,
        title: row.get(1)?,
        page_url: row.get(2)?,
        site: row.get(3)?,
        duration_ms: row.get::<_, i64>(4)?.max(0) as u64,
        width: row.get(5)?,
        height: row.get(6)?,
        bytes: row.get::<_, i64>(7)?.max(0) as u64,
        added_at: row.get(8)?,
        has_thumb: row.get(9)?,
    })
}

pub fn insert(conn: &Connection, v: &NewVideo, now: i64) -> rusqlite::Result<i64> {
    let index = serde_json::to_string(&v.index).unwrap_or_default();
    conn.execute(
        "INSERT INTO videos (blob, thumb, title, page_url, site, duration_ms, width, height, bytes, mime, idx, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            v.blob,
            v.thumb,
            v.title,
            v.page_url,
            v.site,
            v.duration_ms as i64,
            v.width,
            v.height,
            v.bytes as i64,
            v.mime,
            index,
            now
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Newest first.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Video>> {
    let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM videos ORDER BY added_at DESC, id DESC"))?;
    let rows = statement.query_map([], video)?;
    rows.collect()
}

/// The sites the library's videos came from, each once.
pub fn sites(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare("SELECT DISTINCT site FROM videos WHERE site != '' ORDER BY site")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    rows.collect()
}

pub fn get(conn: &Connection, id: i64) -> rusqlite::Result<Option<Video>> {
    conn.query_row(&format!("SELECT {COLUMNS} FROM videos WHERE id = ?1"), [id], video).optional()
}

pub fn stored(conn: &Connection, id: i64) -> rusqlite::Result<Option<Stored>> {
    conn.query_row("SELECT blob, thumb, mime, idx FROM videos WHERE id = ?1", [id], |row| {
        let index: String = row.get(3)?;
        Ok(Stored {
            blob: row.get(0)?,
            thumb: row.get(1)?,
            mime: row.get(2)?,
            index: serde_json::from_str(&index).unwrap_or_default(),
        })
    })
    .optional()
}

pub fn rename(conn: &Connection, id: i64, title: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute("UPDATE videos SET title = ?2 WHERE id = ?1", params![id, title])? == 1)
}

/// Removes the row and returns the blobs it named, for the caller to delete.
pub fn remove(conn: &Connection, id: i64) -> rusqlite::Result<Option<Stored>> {
    let found = stored(conn, id)?;
    conn.execute("DELETE FROM videos WHERE id = ?1", [id])?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;

    fn new_video(title: &str) -> NewVideo {
        NewVideo {
            blob: "a".repeat(32),
            thumb: Some("b".repeat(32)),
            title: title.into(),
            page_url: "https://site.example/watch".into(),
            site: "site.example".into(),
            duration_ms: 62_000,
            width: 1280,
            height: 720,
            bytes: 9_000_000,
            mime: "video/mp4; codecs=\"avc1.640028, mp4a.40.2\"".into(),
            index: Index { init_len: 800, end: 9_000_000, fragments: vec![(800, 0), (5_000, 2_000)] },
        }
    }

    #[test]
    fn videos_are_listed_newest_first_and_read_back_whole() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db"), &random_key()).unwrap();
        let first = insert(&conn, &new_video("First"), 100).unwrap();
        let mut second = new_video("Second");
        second.thumb = None;
        let second = insert(&conn, &second, 200).unwrap();
        let listed = list(&conn).unwrap();
        assert_eq!(listed.iter().map(|v| v.id).collect::<Vec<_>>(), [second, first]);
        assert_eq!(listed[1].title, "First");
        assert_eq!((listed[1].duration_ms, listed[1].width, listed[1].bytes), (62_000, 1280, 9_000_000));
        assert!(listed[1].has_thumb && !listed[0].has_thumb);
        assert_eq!(sites(&conn).unwrap(), ["site.example"], "each site once");
        let stored = stored(&conn, first).unwrap().unwrap();
        assert_eq!(stored.index, new_video("x").index);
        assert!(stored.mime.contains("avc1.640028"));
        assert!(rename(&conn, first, "Renamed").unwrap());
        assert_eq!(get(&conn, first).unwrap().unwrap().title, "Renamed");
        assert_eq!(remove(&conn, first).unwrap().unwrap().blob, "a".repeat(32));
        assert_eq!(get(&conn, first).unwrap(), None);
        assert_eq!(remove(&conn, first).unwrap(), None);
        assert!(!rename(&conn, first, "x").unwrap());
    }
}
