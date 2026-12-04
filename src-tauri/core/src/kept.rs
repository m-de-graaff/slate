//! Scripts the user keeps in the vault: a collection of its own, encrypted with the rest of
//! the profile, apart from the scripts attached to videos and pages. A script kept twice is
//! kept once.

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::scripts;

/// A kept script, without its text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Kept {
    pub id: i64,
    /// The file's name, to show and to export under.
    pub name: String,
    /// The page it was found for, if any.
    pub page: Option<String>,
    pub actions: usize,
    pub duration_ms: u64,
    pub added_at: i64,
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS kept_scripts (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            page TEXT,
            script TEXT NOT NULL,
            actions INTEGER NOT NULL,
            duration_ms INTEGER NOT NULL,
            added_at INTEGER NOT NULL
        ) STRICT;",
    )
}

fn row(row: &rusqlite::Row) -> rusqlite::Result<Kept> {
    Ok(Kept {
        id: row.get(0)?,
        name: row.get(1)?,
        page: row.get(2)?,
        actions: row.get::<_, i64>(3)?.max(0) as usize,
        duration_ms: row.get::<_, i64>(4)?.max(0) as u64,
        added_at: row.get(5)?,
    })
}

const COLUMNS: &str = "id, name, page, actions, duration_ms, added_at";

/// Keeps `text`, a funscript named `name`, found for `page`. The one already kept if the same
/// script is; `None` if `text` is not a script.
pub fn keep(conn: &Connection, name: &str, page: Option<&str>, text: &str, now: i64) -> rusqlite::Result<Option<Kept>> {
    let Some(script) = scripts::parse(text) else { return Ok(None) };
    let same: Option<i64> = conn.query_row("SELECT id FROM kept_scripts WHERE script = ?1", [text], |r| r.get(0)).optional()?;
    let id = match same {
        Some(id) => id,
        None => {
            conn.execute(
                "INSERT INTO kept_scripts (name, page, script, actions, duration_ms, added_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![name, page, text, script.actions.len() as i64, script.duration_ms() as i64, now],
            )?;
            conn.last_insert_rowid()
        }
    };
    get(conn, id)
}

pub fn get(conn: &Connection, id: i64) -> rusqlite::Result<Option<Kept>> {
    conn.query_row(&format!("SELECT {COLUMNS} FROM kept_scripts WHERE id = ?1"), [id], row).optional()
}

/// Everything kept, newest first.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Kept>> {
    let mut query = conn.prepare(&format!("SELECT {COLUMNS} FROM kept_scripts ORDER BY added_at DESC, id DESC"))?;
    let rows = query.query_map([], row)?;
    rows.collect()
}

/// A kept script's name and text.
pub fn text(conn: &Connection, id: i64) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row("SELECT name, script FROM kept_scripts WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()
}

pub fn delete(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM kept_scripts WHERE id = ?1", [id]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"{"actions":[{"at":0,"pos":0},{"at":1000,"pos":100},{"at":2000,"pos":0}]}"#;

    #[test]
    fn a_script_is_kept_once_and_can_be_read_back_and_deleted() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        let kept = keep(&conn, "Scene.funscript", Some("https://example.com/v/1"), SCRIPT, 10).unwrap().unwrap();
        assert_eq!((kept.actions, kept.duration_ms, kept.page.as_deref()), (3, 2000, Some("https://example.com/v/1")));
        let again = keep(&conn, "Other name.funscript", None, SCRIPT, 20).unwrap().unwrap();
        assert_eq!(again.id, kept.id, "the same script is kept once");
        assert_eq!(list(&conn).unwrap().len(), 1);
        assert_eq!(text(&conn, kept.id).unwrap().unwrap().1, SCRIPT);
        assert_eq!(keep(&conn, "x.funscript", None, "not a script", 30).unwrap(), None);
        delete(&conn, kept.id).unwrap();
        assert!(list(&conn).unwrap().is_empty());
    }
}
