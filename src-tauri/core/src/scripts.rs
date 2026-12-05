//! Pure: funscripts. A funscript is a list of positions over time that a device follows in
//! step with a video. Scripts attached to library videos are kept in the profile's encrypted
//! database.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// One point of a script: at `at` milliseconds into the video, be at `pos` (0 to 100).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Action {
    pub at: u64,
    pub pos: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    /// In time order, no two at the same moment.
    pub actions: Vec<Action>,
}

#[derive(Deserialize)]
struct File {
    actions: Vec<RawAction>,
    #[serde(default)]
    inverted: bool,
    #[serde(default = "full_range")]
    range: f64,
}

fn full_range() -> f64 {
    100.0
}

#[derive(Deserialize)]
struct RawAction {
    at: f64,
    pos: f64,
}

/// Reads a `.funscript` file. `None` if it is not one or has no actions.
pub fn parse(text: &str) -> Option<Script> {
    let file: File = serde_json::from_str(text).ok()?;
    let scale = if file.range > 0.0 && file.range != 100.0 { 100.0 / file.range } else { 1.0 };
    let mut actions: Vec<Action> = file
        .actions
        .into_iter()
        .filter(|a| a.at.is_finite() && a.pos.is_finite() && a.at >= 0.0)
        .map(|a| {
            let pos = (a.pos * scale).clamp(0.0, 100.0);
            let pos = if file.inverted { 100.0 - pos } else { pos };
            Action { at: a.at.round() as u64, pos: pos.round() as u8 }
        })
        .collect();
    actions.sort_by_key(|a| a.at);
    actions.dedup_by_key(|a| a.at);
    (!actions.is_empty()).then_some(Script { actions })
}

impl Script {
    pub fn duration_ms(&self) -> u64 {
        self.actions.last().map_or(0, |a| a.at)
    }
}

/// A script attached to a library video.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Attached {
    pub video: i64,
    /// The file it came from, to show.
    pub name: String,
    pub actions: usize,
    pub duration_ms: u64,
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS video_scripts (
            video INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            script TEXT NOT NULL
        ) STRICT;
        CREATE TABLE IF NOT EXISTS page_scripts (
            page TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            script TEXT NOT NULL
        ) STRICT;",
    )
}

/// The address a page script is kept under: the page without its `#` part, which players
/// change as the video plays.
pub fn page_key(url: &str) -> String {
    url.split('#').next().unwrap_or(url).to_string()
}

/// A script remembered for a web page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PageScript {
    pub page: String,
    pub name: String,
    pub actions: usize,
    pub duration_ms: u64,
}

/// Remembers `text`, a funscript, for the page at `url`. `None` if it is not a script.
pub fn attach_page(conn: &Connection, url: &str, name: &str, text: &str) -> rusqlite::Result<Option<(PageScript, Script)>> {
    let Some(script) = parse(text) else { return Ok(None) };
    let page = page_key(url);
    conn.execute(
        "INSERT INTO page_scripts (page, name, script) VALUES (?1, ?2, ?3)
         ON CONFLICT (page) DO UPDATE SET name = excluded.name, script = excluded.script",
        params![page, name, text],
    )?;
    let info = PageScript { page, name: name.to_string(), actions: script.actions.len(), duration_ms: script.duration_ms() };
    Ok(Some((info, script)))
}

/// The script remembered for the page at `url`, if any.
pub fn get_page(conn: &Connection, url: &str) -> rusqlite::Result<Option<(PageScript, Script)>> {
    let page = page_key(url);
    let row: Option<(String, String)> = conn
        .query_row("SELECT name, script FROM page_scripts WHERE page = ?1", [&page], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(row.and_then(|(name, text)| {
        parse(&text).map(|script| {
            (PageScript { page, name, actions: script.actions.len(), duration_ms: script.duration_ms() }, script)
        })
    }))
}

/// The name and text of the script remembered for the page at `url`, if any: to carry it over
/// to a video saved from that page, or to save it as a file.
pub fn page_text(conn: &Connection, url: &str) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row("SELECT name, script FROM page_scripts WHERE page = ?1", [page_key(url)], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
}

pub fn detach_page(conn: &Connection, url: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM page_scripts WHERE page = ?1", [page_key(url)]).map(|_| ())
}

/// Attaches `text`, a funscript, to `video`, replacing one already there. `None` if the text
/// is not a script.
pub fn attach(conn: &Connection, video: i64, name: &str, text: &str) -> rusqlite::Result<Option<Attached>> {
    let Some(script) = parse(text) else { return Ok(None) };
    conn.execute(
        "INSERT INTO video_scripts (video, name, script) VALUES (?1, ?2, ?3)
         ON CONFLICT (video) DO UPDATE SET name = excluded.name, script = excluded.script",
        params![video, name, text],
    )?;
    Ok(Some(Attached { video, name: name.to_string(), actions: script.actions.len(), duration_ms: script.duration_ms() }))
}

pub fn get(conn: &Connection, video: i64) -> rusqlite::Result<Option<(String, Script)>> {
    let row: Option<(String, String)> = conn
        .query_row("SELECT name, script FROM video_scripts WHERE video = ?1", [video], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(row.and_then(|(name, text)| parse(&text).map(|script| (name, script))))
}

/// Every attached script, briefly.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Attached>> {
    let mut statement = conn.prepare("SELECT video, name, script FROM video_scripts ORDER BY video")?;
    let rows = statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (video, name, text) = row?;
        if let Some(script) = parse(&text) {
            out.push(Attached { video, name, actions: script.actions.len(), duration_ms: script.duration_ms() });
        }
    }
    Ok(out)
}

pub fn detach(conn: &Connection, video: i64) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM video_scripts WHERE video = ?1", [video]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"{"version":"1.0","inverted":false,"range":100,"actions":[
        {"at":1000,"pos":0},{"at":500,"pos":100},{"at":1500,"pos":100},{"at":1500,"pos":20},{"at":2000,"pos":50.4}]}"#;

    #[test]
    fn a_script_is_read_in_time_order() {
        let script = parse(SCRIPT).unwrap();
        let times: Vec<u64> = script.actions.iter().map(|a| a.at).collect();
        assert_eq!(times, [500, 1000, 1500, 2000], "sorted, one action per moment");
        assert_eq!(script.actions[3].pos, 50);
        assert_eq!(script.duration_ms(), 2000);
        assert_eq!(parse("{}"), None);
        assert_eq!(parse(r#"{"actions":[]}"#), None);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn inverted_and_ranged_scripts_are_turned_into_plain_positions() {
        let script = parse(r#"{"inverted":true,"range":50,"actions":[{"at":0,"pos":10},{"at":100,"pos":50}]}"#).unwrap();
        assert_eq!(script.actions.iter().map(|a| a.pos).collect::<Vec<_>>(), [80, 0]);
    }

    #[test]
    fn scripts_are_attached_replaced_and_removed() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        assert_eq!(attach(&conn, 7, "bad.funscript", "nope").unwrap(), None);
        let attached = attach(&conn, 7, "a.funscript", SCRIPT).unwrap().unwrap();
        assert_eq!((attached.actions, attached.duration_ms), (4, 2000));
        attach(&conn, 7, "b.funscript", r#"{"actions":[{"at":0,"pos":0}]}"#).unwrap();
        let (name, script) = get(&conn, 7).unwrap().unwrap();
        assert_eq!((name.as_str(), script.actions.len()), ("b.funscript", 1));
        assert_eq!(list(&conn).unwrap().len(), 1);
        detach(&conn, 7).unwrap();
        assert_eq!(get(&conn, 7).unwrap(), None);
    }

    #[test]
    fn page_scripts_are_kept_by_address_without_the_fragment() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        assert_eq!(attach_page(&conn, "https://v.example/watch?v=1", "x", "nope").unwrap(), None);
        let (info, _) = attach_page(&conn, "https://v.example/watch?v=1#t=30", "a.funscript", SCRIPT).unwrap().unwrap();
        assert_eq!(info.page, "https://v.example/watch?v=1");
        let (found, script) = get_page(&conn, "https://v.example/watch?v=1#comments").unwrap().unwrap();
        assert_eq!((found.name.as_str(), script.actions.len()), ("a.funscript", 4));
        assert_eq!(get_page(&conn, "https://v.example/watch?v=2").unwrap(), None, "another video");
        detach_page(&conn, "https://v.example/watch?v=1").unwrap();
        assert_eq!(get_page(&conn, "https://v.example/watch?v=1").unwrap(), None);
    }
}
