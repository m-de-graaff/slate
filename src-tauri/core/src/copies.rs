//! Pure: the phone's side of the library. Copies of the desktop's videos kept on the phone,
//! as rows in the phone's encrypted database (their contents are blobs in its media store),
//! and the list the phone shows: the desktop's videos merged with those copies.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::videos::Video;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS phone_copies (
        id INTEGER NOT NULL,
        origin TEXT NOT NULL,
        blob TEXT NOT NULL,
        thumb TEXT,
        title TEXT NOT NULL,
        duration_ms INTEGER NOT NULL,
        width INTEGER NOT NULL,
        height INTEGER NOT NULL,
        bytes INTEGER NOT NULL,
        mime TEXT NOT NULL,
        added_at INTEGER NOT NULL,
        PRIMARY KEY (origin, id)
    ) STRICT;
";

/// A video kept on the phone. `id` is the desktop's id for it; `origin` the paired desktop
/// it came from, so that a different desktop's ids never match it.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub id: i64,
    pub origin: String,
    pub blob: String,
    pub thumb: Option<String>,
    pub title: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub mime: String,
}

/// A row of the phone's library, as its interface sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PhoneVideo {
    pub id: i64,
    pub title: String,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub has_poster: bool,
    pub on_phone: bool,
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

const COLUMNS: &str = "id, origin, blob, thumb, title, duration_ms, width, height, bytes, mime";

fn copy(row: &Row) -> rusqlite::Result<Copy> {
    Ok(Copy {
        id: row.get(0)?,
        origin: row.get(1)?,
        blob: row.get(2)?,
        thumb: row.get(3)?,
        title: row.get(4)?,
        duration_ms: row.get::<_, i64>(5)?.max(0) as u64,
        width: row.get(6)?,
        height: row.get(7)?,
        bytes: row.get::<_, i64>(8)?.max(0) as u64,
        mime: row.get(9)?,
    })
}

/// Keeps `c`, replacing a copy of the same video. Returns the blobs the old copy used.
pub fn put(conn: &Connection, c: &Copy, now: i64) -> rusqlite::Result<Vec<String>> {
    let old = get(conn, &c.origin, c.id)?;
    conn.execute(
        "INSERT OR REPLACE INTO phone_copies (id, origin, blob, thumb, title, duration_ms, width, height, bytes, mime, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![c.id, c.origin, c.blob, c.thumb, c.title, c.duration_ms as i64, c.width, c.height, c.bytes as i64, c.mime, now],
    )?;
    Ok(old.map(blobs).unwrap_or_default())
}

pub fn get(conn: &Connection, origin: &str, id: i64) -> rusqlite::Result<Option<Copy>> {
    conn.query_row(&format!("SELECT {COLUMNS} FROM phone_copies WHERE origin = ?1 AND id = ?2"), params![origin, id], copy)
        .optional()
}

/// The copies that came from `origin`, newest first.
pub fn list(conn: &Connection, origin: &str) -> rusqlite::Result<Vec<Copy>> {
    let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM phone_copies WHERE origin = ?1 ORDER BY added_at DESC, id DESC"))?;
    let rows = statement.query_map([origin], copy)?;
    rows.collect()
}

/// Forgets one copy. Returns the blobs to delete.
pub fn remove(conn: &Connection, origin: &str, id: i64) -> rusqlite::Result<Vec<String>> {
    let Some(old) = get(conn, origin, id)? else { return Ok(Vec::new()) };
    conn.execute("DELETE FROM phone_copies WHERE origin = ?1 AND id = ?2", params![origin, id])?;
    Ok(blobs(old))
}

/// Forgets every copy, from any desktop. Returns how many there were and the blobs to delete.
pub fn remove_all(conn: &Connection) -> rusqlite::Result<(usize, Vec<String>)> {
    let mut statement = conn.prepare("SELECT blob, thumb FROM phone_copies")?;
    let rows: Vec<(String, Option<String>)> = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<Result<_, _>>()?;
    conn.execute("DELETE FROM phone_copies", [])?;
    let count = rows.len();
    Ok((count, rows.into_iter().flat_map(|(blob, thumb)| std::iter::once(blob).chain(thumb)).collect()))
}

fn blobs(c: Copy) -> Vec<String> {
    std::iter::once(c.blob).chain(c.thumb).collect()
}

/// What the phone shows: the desktop's videos in its order, each marked if a copy is on the
/// phone, then the copies the desktop no longer has. With no desktop, only the copies.
pub fn merge(desktop: Option<&[Video]>, copies: &[Copy]) -> Vec<PhoneVideo> {
    let kept = |id: i64| copies.iter().any(|c| c.id == id);
    let mut out: Vec<PhoneVideo> = desktop
        .unwrap_or_default()
        .iter()
        .map(|v| PhoneVideo {
            id: v.id,
            title: v.title.clone(),
            duration_ms: v.duration_ms,
            width: v.width,
            height: v.height,
            bytes: v.bytes,
            has_poster: v.has_thumb,
            on_phone: kept(v.id),
        })
        .collect();
    for c in copies {
        if !out.iter().any(|v| v.id == c.id) {
            out.push(PhoneVideo {
                id: c.id,
                title: c.title.clone(),
                duration_ms: c.duration_ms,
                width: c.width,
                height: c.height,
                bytes: c.bytes,
                has_poster: c.thumb.is_some(),
                on_phone: true,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(id: i64, origin: &str, thumb: Option<&str>) -> Copy {
        Copy {
            id,
            origin: origin.into(),
            blob: format!("b{id}"),
            thumb: thumb.map(String::from),
            title: format!("Kept {id}"),
            duration_ms: 1000,
            width: 640,
            height: 360,
            bytes: 10,
            mime: "video/mp4".into(),
        }
    }

    fn desktop(id: i64) -> Video {
        Video {
            id,
            title: format!("Video {id}"),
            page_url: String::new(),
            site: String::new(),
            duration_ms: 2000,
            width: 1280,
            height: 720,
            bytes: 20,
            added_at: 0,
            has_thumb: true,
        }
    }

    #[test]
    fn copies_are_kept_per_desktop_and_give_back_their_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::db::open(&dir.path().join("t.db"), &crate::crypto::random_key()).unwrap();
        init(&conn).unwrap();
        assert!(put(&conn, &kept(1, "a", Some("t1")), 10).unwrap().is_empty());
        put(&conn, &kept(2, "a", None), 20).unwrap();
        put(&conn, &kept(1, "b", None), 30).unwrap();
        assert_eq!(list(&conn, "a").unwrap(), [kept(2, "a", None), kept(1, "a", Some("t1"))]);
        assert_eq!(get(&conn, "b", 1).unwrap(), Some(kept(1, "b", None)));
        // Keeping the same video again replaces it, and the old blobs are given back.
        let mut again = kept(1, "a", None);
        again.blob = "new".into();
        assert_eq!(put(&conn, &again, 40).unwrap(), ["b1", "t1"]);
        assert_eq!(remove(&conn, "a", 1).unwrap(), ["new"]);
        assert!(remove(&conn, "a", 1).unwrap().is_empty());
        assert_eq!(remove_all(&conn).unwrap(), (2, vec!["b2".to_string(), "b1".to_string()]));
        assert!(list(&conn, "a").unwrap().is_empty());
    }

    #[test]
    fn the_library_marks_copies_and_keeps_those_the_desktop_lost() {
        let copies = [kept(2, "a", None), kept(9, "a", Some("t"))];
        let merged = merge(Some(&[desktop(1), desktop(2)]), &copies);
        let marks: Vec<(i64, bool, bool)> = merged.iter().map(|v| (v.id, v.on_phone, v.has_poster)).collect();
        assert_eq!(marks, [(1, false, true), (2, true, true), (9, true, true)]);
        assert_eq!(merged[0].title, "Video 1");
        let offline = merge(None, &copies);
        assert_eq!(offline.iter().map(|v| v.id).collect::<Vec<_>>(), [2, 9]);
        assert!(offline.iter().all(|v| v.on_phone));
        assert!(!offline[0].has_poster);
    }
}
