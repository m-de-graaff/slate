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
    /// The index of the first action strictly after `t`.
    fn next_index(&self, t: u64) -> usize {
        self.actions.partition_point(|a| a.at <= t)
    }

    /// The next action after `t`, if any.
    pub fn next_after(&self, t: u64) -> Option<Action> {
        self.actions.get(self.next_index(t)).copied()
    }

    /// Where the device should be at `t`: on the line between the actions around it.
    pub fn position_at(&self, t: u64) -> u8 {
        let i = self.next_index(t);
        match (i.checked_sub(1).map(|j| self.actions[j]), self.actions.get(i)) {
            (None, Some(next)) => next.pos,
            (Some(prev), None) => prev.pos,
            (Some(prev), Some(next)) => {
                let span = (next.at - prev.at) as f64;
                let done = (t - prev.at) as f64 / span;
                (prev.pos as f64 + (next.pos as f64 - prev.pos as f64) * done).round() as u8
            }
            (None, None) => 50,
        }
    }

    /// How fast the device moves between the actions around `t`, from 0 (still) to 1 (a full
    /// stroke in 150 ms or quicker). Drives devices that take an intensity instead of a place.
    pub fn speed_at(&self, t: u64) -> f64 {
        let i = self.next_index(t);
        let (Some(prev), Some(next)) = (i.checked_sub(1).map(|j| self.actions[j]), self.actions.get(i)) else {
            return 0.0;
        };
        let span = (next.at - prev.at).max(1) as f64;
        let distance = (next.pos as f64 - prev.pos as f64).abs();
        // Units of position per millisecond; 100 units in 150 ms is as fast as it goes.
        (distance / span / (100.0 / 150.0)).clamp(0.0, 1.0)
    }

    pub fn duration_ms(&self) -> u64 {
        self.actions.last().map_or(0, |a| a.at)
    }
}

/// Maps a script position (0 to 100) into the stroke range the user chose, as 0 to 1.
pub fn in_range(pos: u8, low: u8, high: u8) -> f64 {
    let (low, high) = (low.min(high) as f64, low.max(high) as f64);
    (low + (high - low) * pos as f64 / 100.0) / 100.0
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
    fn the_device_follows_the_line_between_actions() {
        let script = parse(SCRIPT).unwrap();
        assert_eq!(script.position_at(0), 100, "before the first action: wait there");
        assert_eq!(script.position_at(750), 50, "halfway from 100 down to 0");
        assert_eq!(script.position_at(5000), 50, "after the last: stay");
        assert_eq!(script.next_after(1000), Some(Action { at: 1500, pos: 100 }));
        assert_eq!(script.next_after(2000), None);
    }

    #[test]
    fn speed_is_how_fast_the_stroke_is() {
        let script = parse(r#"{"actions":[{"at":0,"pos":0},{"at":150,"pos":100},{"at":1150,"pos":50},{"at":2000,"pos":50}]}"#).unwrap();
        assert!((script.speed_at(50) - 1.0).abs() < 1e-9, "a full stroke in 150 ms");
        assert!((script.speed_at(500) - 0.075).abs() < 1e-9);
        assert_eq!(script.speed_at(1500), 0.0, "holding still");
        assert_eq!(script.speed_at(9000), 0.0);
    }

    #[test]
    fn positions_fit_the_chosen_stroke_range() {
        assert_eq!(in_range(0, 20, 80), 0.2);
        assert_eq!(in_range(100, 20, 80), 0.8);
        assert_eq!(in_range(50, 80, 20), 0.5);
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
