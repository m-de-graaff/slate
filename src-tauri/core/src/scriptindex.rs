//! Scripts seen online, kept in the profile's encrypted database so that a title asked for
//! again, or one a site names a little differently, is matched here without asking anyone.
//! Each search answer adds every script it lists, not only the ones that fit what was asked.

use rusqlite::{params, Connection};

/// A script a site lists: its page there, its title, and what the site says about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub url: String,
    pub site: String,
    pub title: String,
    pub actions: u64,
    pub duration_ms: u64,
}

/// The most kept; past it the longest unseen go.
pub const MAX_KEPT: usize = 50_000;

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    // An earlier build kept paid scripts too, under another name.
    conn.execute_batch(
        "DROP TABLE IF EXISTS script_index;
        CREATE TABLE IF NOT EXISTS seen_scripts (
            url TEXT PRIMARY KEY,
            site TEXT NOT NULL,
            title TEXT NOT NULL,
            actions INTEGER NOT NULL,
            duration_ms INTEGER NOT NULL,
            seen_at INTEGER NOT NULL
        ) STRICT;",
    )
}

/// Adds `seen`, or notes them seen again at `now` (seconds).
pub fn add(conn: &Connection, seen: &[Seen], now: i64) -> rusqlite::Result<()> {
    if seen.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    {
        let mut put = tx.prepare(
            "INSERT INTO seen_scripts (url, site, title, actions, duration_ms, seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (url) DO UPDATE SET site = ?2, title = ?3, actions = MAX(actions, ?4), duration_ms = MAX(duration_ms, ?5), seen_at = ?6",
        )?;
        for s in seen {
            put.execute(params![s.url, s.site, s.title, s.actions as i64, s.duration_ms as i64, now])?;
        }
    }
    tx.execute(
        "DELETE FROM seen_scripts WHERE url NOT IN (SELECT url FROM seen_scripts ORDER BY seen_at DESC LIMIT ?1)",
        params![MAX_KEPT as i64],
    )?;
    tx.commit()
}

/// Everything kept, most recently seen first.
pub fn all(conn: &Connection) -> rusqlite::Result<Vec<Seen>> {
    let mut query = conn.prepare("SELECT url, site, title, actions, duration_ms FROM seen_scripts ORDER BY seen_at DESC")?;
    let rows = query.query_map([], |row| {
        Ok(Seen {
            url: row.get(0)?,
            site: row.get(1)?,
            title: row.get(2)?,
            actions: row.get::<_, i64>(3)?.max(0) as u64,
            duration_ms: row.get::<_, i64>(4)?.max(0) as u64,
        })
    })?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(url: &str, title: &str, actions: u64) -> Seen {
        Seen { url: url.into(), site: "FapTap".into(), title: title.into(), actions, duration_ms: 0 }
    }

    #[test]
    fn scripts_seen_are_kept_once_and_freshened() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        add(&conn, &[seen("https://a/1", "One", 10), seen("https://a/2", "Two", 0)], 1).unwrap();
        add(&conn, &[seen("https://a/2", "Two again", 5), seen("https://a/1", "One", 0)], 2).unwrap();
        let all = all(&conn).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all.iter().find(|s| s.url == "https://a/1").unwrap().actions, 10, "a count once known is kept");
        assert_eq!(all.iter().find(|s| s.url == "https://a/2").unwrap().title, "Two again");
    }
}
