//! Pure: the cookies of a profile as rows in its encrypted database.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use rusqlite::{params, Connection};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// As WebView2 reports it: with a leading dot when it applies to subdomains.
    pub domain: String,
    pub path: String,
    /// Seconds since 1970. `None` for a cookie that lasts until the browser closes; those are
    /// kept too, because for a profile the browser "closes" on every lock.
    pub expires: Option<i64>,
    pub http_only: bool,
    pub secure: bool,
    /// WebView2's number for the SameSite setting: 0 none, 1 lax, 2 strict.
    pub same_site: u8,
}

/// Replaces every stored cookie with `cookies`, all or nothing.
pub fn save(conn: &Connection, cookies: &[Cookie]) -> rusqlite::Result<()> {
    let transaction = conn.unchecked_transaction()?;
    transaction.execute("DELETE FROM cookies", [])?;
    {
        let mut insert = transaction.prepare(
            "INSERT INTO cookies (name, value, domain, path, expires, http_only, secure, same_site)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for c in cookies {
            insert.execute(params![c.name, c.value, c.domain, c.path, c.expires, c.http_only, c.secure, c.same_site])?;
        }
    }
    transaction.commit()
}

/// The stored cookies that have not expired at `now` (seconds since 1970).
pub fn load(conn: &Connection, now: i64) -> rusqlite::Result<Vec<Cookie>> {
    let mut statement = conn.prepare(
        "SELECT name, value, domain, path, expires, http_only, secure, same_site FROM cookies
         WHERE expires IS NULL OR expires > ?1 ORDER BY rowid",
    )?;
    let rows = statement.query_map([now], |row| {
        Ok(Cookie {
            name: row.get(0)?,
            value: row.get(1)?,
            domain: row.get(2)?,
            path: row.get(3)?,
            expires: row.get(4)?,
            http_only: row.get(5)?,
            secure: row.get(6)?,
            same_site: row.get(7)?,
        })
    })?;
    rows.collect()
}

pub fn clear(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM cookies", [])?;
    Ok(())
}

/// A number that changes when the set of cookies changes. Used to skip saving an unchanged set.
pub fn fingerprint(cookies: &[Cookie]) -> u64 {
    let mut hasher = DefaultHasher::new();
    cookies.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;
    use crate::db;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::init(&conn).unwrap();
        conn
    }

    fn cookie(name: &str, expires: Option<i64>) -> Cookie {
        Cookie {
            name: name.to_string(),
            value: format!("value-of-{name}"),
            domain: ".example.com".to_string(),
            path: "/".to_string(),
            expires,
            http_only: true,
            secure: true,
            same_site: 1,
        }
    }

    #[test]
    fn cookies_come_back_exactly_as_saved() {
        let conn = conn();
        let mut plain = cookie("plain", None);
        plain.http_only = false;
        plain.secure = false;
        plain.same_site = 0;
        plain.domain = "host.example.com".to_string();
        plain.path = "/a/b".to_string();
        let all = vec![cookie("sid", Some(2_000)), plain];
        save(&conn, &all).unwrap();
        assert_eq!(load(&conn, 1_000).unwrap(), all);
    }

    #[test]
    fn saving_replaces_what_was_stored() {
        let conn = conn();
        save(&conn, &[cookie("a", None), cookie("b", None)]).unwrap();
        save(&conn, &[cookie("c", None)]).unwrap();
        assert_eq!(load(&conn, 0).unwrap(), vec![cookie("c", None)]);
        save(&conn, &[]).unwrap();
        assert!(load(&conn, 0).unwrap().is_empty());
    }

    #[test]
    fn expired_cookies_are_not_loaded_and_session_cookies_are() {
        let conn = conn();
        save(&conn, &[cookie("old", Some(999)), cookie("edge", Some(1_000)), cookie("new", Some(1_001)), cookie("session", None)]).unwrap();
        let names: Vec<String> = load(&conn, 1_000).unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["new", "session"]);
    }

    #[test]
    fn clearing_removes_everything() {
        let conn = conn();
        save(&conn, &[cookie("a", None)]).unwrap();
        clear(&conn).unwrap();
        assert!(load(&conn, 0).unwrap().is_empty());
    }

    #[test]
    fn the_fingerprint_follows_the_contents() {
        let a = vec![cookie("a", None), cookie("b", Some(5))];
        let mut changed = a.clone();
        changed[1].value = "other".to_string();
        assert_eq!(fingerprint(&a), fingerprint(&a.clone()));
        assert_ne!(fingerprint(&a), fingerprint(&changed));
        assert_ne!(fingerprint(&a), fingerprint(&a[..1]));
    }

    #[test]
    fn cookie_values_are_not_readable_in_the_database_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let conn = db::open(&path, &random_key()).unwrap();
        let mut secret = cookie("sid", None);
        secret.value = "CANARY-COOKIE-VALUE-5d1e".to_string();
        secret.domain = "canary-domain.example".to_string();
        save(&conn, &[secret]).unwrap();
        drop(conn);
        let bytes = std::fs::read(&path).unwrap();
        for needle in ["CANARY-COOKIE-VALUE-5d1e", "canary-domain.example"] {
            assert!(!bytes.windows(needle.len()).any(|w| w == needle.as_bytes()), "{needle} is in the file");
        }
    }
}
