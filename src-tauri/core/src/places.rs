//! Pure: bookmarks, visited pages, and the suggestions made from both. Works on any open
//! profile database.

use rusqlite::{params, Connection};
use serde::Serialize;

/// The most visited addresses a profile remembers. The least recently visited fall off.
pub const MAX_VISITS: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub url: String,
    pub title: String,
    pub bookmark: bool,
}

/// Only web pages are remembered.
pub fn is_recordable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Adds a bookmark, or changes the title of an existing one.
pub fn add_bookmark(conn: &Connection, url: &str, title: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO bookmarks (url, title, added_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(url) DO UPDATE SET title = excluded.title",
        params![url, title, now],
    )?;
    Ok(())
}

pub fn remove_bookmark(conn: &Connection, url: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM bookmarks WHERE url = ?1", [url])?;
    Ok(())
}

/// All bookmarks, oldest first.
pub fn bookmarks(conn: &Connection) -> rusqlite::Result<Vec<Bookmark>> {
    let mut statement = conn.prepare("SELECT url, title FROM bookmarks ORDER BY added_at, rowid")?;
    let rows = statement.query_map([], |row| Ok(Bookmark { url: row.get(0)?, title: row.get(1)? }))?;
    rows.collect()
}

/// Counts a visit to `url`. An empty `title` keeps the title already stored.
pub fn record_visit(conn: &Connection, url: &str, title: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO visits (url, title, last_visit, count) VALUES (?1, ?2, ?3, 1)
         ON CONFLICT(url) DO UPDATE SET
             title = CASE WHEN excluded.title = '' THEN visits.title ELSE excluded.title END,
             last_visit = excluded.last_visit,
             count = visits.count + 1",
        params![url, title, now],
    )?;
    conn.execute(
        "DELETE FROM visits WHERE url IN
             (SELECT url FROM visits ORDER BY last_visit DESC, rowid DESC LIMIT -1 OFFSET ?1)",
        [MAX_VISITS as i64],
    )?;
    Ok(())
}

/// Changes the title of a visited address without counting a visit.
pub fn set_visit_title(conn: &Connection, url: &str, title: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE visits SET title = ?2 WHERE url = ?1", params![url, title])?;
    Ok(())
}

pub fn visit_count(conn: &Connection) -> rusqlite::Result<u64> {
    conn.query_row("SELECT count(*) FROM visits", [], |row| row.get(0))
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub last_visit: i64,
    pub count: i64,
}

/// Visited pages, most recent first, whose address or title contains `text` (all if empty).
pub fn visits(conn: &Connection, text: &str, limit: usize) -> rusqlite::Result<Vec<Visit>> {
    let mut statement = conn.prepare(
        "SELECT url, title, last_visit, count FROM visits
             WHERE ?1 = '%%' OR url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
         ORDER BY last_visit DESC, rowid DESC LIMIT ?2",
    )?;
    let rows = statement.query_map(params![like_pattern(text.trim()), limit as i64], |row| {
        Ok(Visit { url: row.get(0)?, title: row.get(1)?, last_visit: row.get(2)?, count: row.get(3)? })
    })?;
    rows.collect()
}

pub fn remove_visit(conn: &Connection, url: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM visits WHERE url = ?1", [url])?;
    Ok(())
}

pub fn clear_visits(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM visits", [])?;
    Ok(())
}

/// `text` as a LIKE pattern that matches it anywhere, with LIKE's own wildcards made literal.
fn like_pattern(text: &str) -> String {
    let mut pattern = String::from("%");
    for c in text.chars() {
        if matches!(c, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

/// Up to `limit` bookmarks and visited pages whose address or title contains `text`.
/// Bookmarks first, then the most visited, then the most recent.
pub fn suggest(conn: &Connection, text: &str, limit: usize) -> rusqlite::Result<Vec<Suggestion>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT url, title, 1 AS bookmark, 0 AS visits, added_at AS recent FROM bookmarks
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
         UNION ALL
         SELECT url, title, 0, count, last_visit FROM visits
             WHERE (url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\')
               AND url NOT IN (SELECT url FROM bookmarks)
         ORDER BY bookmark DESC, visits DESC, recent DESC
         LIMIT ?2",
    )?;
    let rows = statement.query_map(params![like_pattern(text), limit as i64], |row| {
        Ok(Suggestion { url: row.get(0)?, title: row.get(1)?, bookmark: row.get::<_, i64>(2)? == 1 })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        conn
    }

    fn urls(found: &[Suggestion]) -> Vec<&str> {
        found.iter().map(|s| s.url.as_str()).collect()
    }

    #[test]
    fn history_lists_newest_first_filters_and_forgets_one_page() {
        let conn = conn();
        record_visit(&conn, "https://a.example/", "Alpha", 10).unwrap();
        record_visit(&conn, "https://b.example/100%", "Beta", 20).unwrap();
        record_visit(&conn, "https://a.example/", "", 30).unwrap();
        let all = visits(&conn, "", 50).unwrap();
        assert_eq!(all.iter().map(|v| v.url.as_str()).collect::<Vec<_>>(), ["https://a.example/", "https://b.example/100%"]);
        assert_eq!((all[0].title.as_str(), all[0].count, all[0].last_visit), ("Alpha", 2, 30));
        assert_eq!(visits(&conn, "beta", 50).unwrap().len(), 1);
        assert_eq!(visits(&conn, "0%", 50).unwrap().len(), 1, "a % is matched literally");
        assert_eq!(visits(&conn, "", 1).unwrap().len(), 1);
        remove_visit(&conn, "https://a.example/").unwrap();
        assert_eq!(visits(&conn, "", 50).unwrap().len(), 1);
    }

    #[test]
    fn only_web_pages_are_recordable() {
        assert!(is_recordable("https://example.com/") && is_recordable("HTTP://example.com"));
        for url in ["", "about:blank", "file:///C:/x", "edge://settings", "data:text/html,x"] {
            assert!(!is_recordable(url), "{url}");
        }
    }

    #[test]
    fn bookmarks_are_listed_oldest_first_and_have_one_entry_per_address() {
        let conn = conn();
        add_bookmark(&conn, "https://b.example/", "B", 20).unwrap();
        add_bookmark(&conn, "https://a.example/", "A", 10).unwrap();
        add_bookmark(&conn, "https://b.example/", "B renamed", 30).unwrap();
        let all = bookmarks(&conn).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].url.as_str(), all[0].title.as_str()), ("https://a.example/", "A"));
        assert_eq!(all[1].title, "B renamed");
        remove_bookmark(&conn, "https://a.example/").unwrap();
        remove_bookmark(&conn, "https://never.example/").unwrap();
        assert_eq!(bookmarks(&conn).unwrap().len(), 1);
    }

    #[test]
    fn visits_are_counted_per_address() {
        let conn = conn();
        record_visit(&conn, "https://a.example/", "A", 10).unwrap();
        record_visit(&conn, "https://a.example/", "", 20).unwrap();
        record_visit(&conn, "https://b.example/", "B", 30).unwrap();
        assert_eq!(visit_count(&conn).unwrap(), 2);
        let (title, last, count): (String, i64, i64) = conn
            .query_row("SELECT title, last_visit, count FROM visits WHERE url = 'https://a.example/'", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!((title.as_str(), last, count), ("A", 20, 2));
        set_visit_title(&conn, "https://a.example/", "A2").unwrap();
        assert_eq!(suggest(&conn, "A2", 5).unwrap().len(), 1);
        clear_visits(&conn).unwrap();
        assert_eq!(visit_count(&conn).unwrap(), 0);
    }

    #[test]
    fn the_oldest_visits_fall_off() {
        let conn = conn();
        for n in 0..MAX_VISITS + 3 {
            record_visit(&conn, &format!("https://n{n}.example/"), "", n as i64).unwrap();
        }
        assert_eq!(visit_count(&conn).unwrap(), MAX_VISITS as u64);
        assert!(suggest(&conn, "n0.example", 5).unwrap().is_empty());
        assert_eq!(suggest(&conn, &format!("n{}.example", MAX_VISITS + 2), 5).unwrap().len(), 1);
    }

    #[test]
    fn suggestions_match_address_or_title_and_rank_bookmarks_first() {
        let conn = conn();
        record_visit(&conn, "https://often.example/cats", "Often", 10).unwrap();
        record_visit(&conn, "https://often.example/cats", "Often", 11).unwrap();
        record_visit(&conn, "https://recent.example/cats", "Recent", 50).unwrap();
        record_visit(&conn, "https://older.example/cats", "Older", 40).unwrap();
        record_visit(&conn, "https://other.example/", "About Cats", 5).unwrap();
        record_visit(&conn, "https://dogs.example/", "Dogs", 60).unwrap();
        add_bookmark(&conn, "https://marked.example/", "My CATS page", 1).unwrap();
        let found = suggest(&conn, "cats", 10).unwrap();
        assert_eq!(
            urls(&found),
            [
                "https://marked.example/",
                "https://often.example/cats",
                "https://recent.example/cats",
                "https://older.example/cats",
                "https://other.example/",
            ]
        );
        assert!(found[0].bookmark && !found[1].bookmark);
        assert_eq!(suggest(&conn, "cats", 2).unwrap().len(), 2);
    }

    #[test]
    fn a_bookmarked_and_visited_address_is_suggested_once() {
        let conn = conn();
        record_visit(&conn, "https://both.example/", "Both", 10).unwrap();
        add_bookmark(&conn, "https://both.example/", "Both", 20).unwrap();
        let found = suggest(&conn, "both", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].bookmark);
    }

    #[test]
    fn blank_text_suggests_nothing_and_wildcards_are_literal() {
        let conn = conn();
        record_visit(&conn, "https://a.example/100%_done", "Percent", 10).unwrap();
        record_visit(&conn, "https://b.example/1000_done", "Plain", 20).unwrap();
        assert!(suggest(&conn, "", 10).unwrap().is_empty());
        assert!(suggest(&conn, "   ", 10).unwrap().is_empty());
        assert_eq!(urls(&suggest(&conn, "100%", 10).unwrap()), ["https://a.example/100%_done"]);
        // As a wildcard, `_` would also match the `%` in the first address.
        assert_eq!(urls(&suggest(&conn, "00_", 10).unwrap()), ["https://b.example/1000_done"]);
        assert_eq!(urls(&suggest(&conn, "%", 10).unwrap()), ["https://a.example/100%_done"]);
    }
}
