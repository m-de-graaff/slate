# Slate Piece 2c: Persistence — Implementation Plan

> **To execute:** use the `executing-plans` skill. Steps use `- [ ] ` for tracking.

**Goal:** A profile remembers what was asked for: site logins, open tabs, bookmarks and
history. Unlocking it brings back the tabs and the logins; the address bar suggests bookmarks
and visited pages; a start page shows the bookmarks. An ephemeral session still leaves nothing.

**Architecture:** Everything remembered lives in the profile's encrypted database, in three new
tables (`cookies`, `bookmarks`, `visits`) and one `meta` row (open tabs). Two pure modules read
and write them (`browser::cookies`, `browser::places`). Tabs stay InPrivate: cookies are copied
out of WebView2's memory through its cookie manager into the database (every 30 seconds, when
the last live tab closes, and on a normal lock) and copied back into the first tab a session
creates, before it loads anything. Restored tabs are list entries without a page until they are
shown. The React UI gains a bookmark button, a start page, suggestions under the address bar
and a privacy section in settings.

**Tech stack:** as plan 2b. No new dependencies.

**Starting point:** `main` at `c6e135d` ("Add blocking and hardening…"), which holds plan 2b.
`git switch main; git switch -c persistence`.

## What is already known

- Spike (`git show spike/webview-risks:src-tauri/src/rawtab.rs`, functions `cookies` and
  `set_cookie`): cookies read with `ICoreWebView2CookieManager::GetCookies` and written back
  with `CreateCookie` + `AddOrUpdateCookie` came back identical, including expiry and flags.
  **Where this plan disagrees with the spike on the shape of a COM call, the spike is right.**
- Checked against the installed `webview2-com-sys` 0.39.1 bindings: `ICoreWebView2Cookie::
  {SameSite, SetSameSite, SetExpires}`, `ICoreWebView2CookieManager::{GetCookies,
  AddOrUpdateCookie, CreateCookie, DeleteAllCookies}`, `GetCookiesCompletedHandler`,
  `COREWEBVIEW2_COOKIE_SAME_SITE_KIND_{NONE,LAX,STRICT}`.
- From plan 2a's verification: a page cannot be created from a plain (synchronous) Tauri
  command, because it runs inside a WebView2 callback of the app's own UI and WebView2 delivers
  no completion while a callback is on the stack. The same holds for `GetCookies`. Commands that
  may create a page or read cookies are `#[tauri::command(async)]`.
- **Not known, decided by the self-test in Task 4:** that `GetCookies` with an empty address
  returns every cookie of the profile (documented, never tried here), and that cookies added
  with `AddOrUpdateCookie` are already sent with a navigation started immediately afterwards.
  The task says what to do if either fails.

## Global Constraints

All constraints of plans 1, 2a and 2b still hold. In addition:

- Cookies, bookmarks, history and the saved tab list exist on disk only inside the profile's
  SQLCipher database. No other file, log or settings entry may hold any of them.
- Tabs stay InPrivate with their working folder deleted on lock. Persistence never means letting
  WebView2 keep a profile on disk.
- **No cross-profile leaks.** Per-session data is copied from the database into `Browser`, and
  from `Browser` or WebView2 into the database, only inside `AppState::with_session`, and writes
  additionally check that `Browser::generation()` is the one captured before the data was
  gathered (use `with_session_of`). `browser::shutdown` clears every per-session field.
- Lock order: the session mutex (`with_session`) may be held while taking a `Browser` mutex,
  never the other way round. The rules of plan 2b about the tab-list lock still apply.
- Nothing that waits for WebView2 (`engine::read_cookies`) may be called on the main thread.
  `browser::save_session` returns without saving cookies when called there.
- The panic key stays instant: it saves the tab list (a local write) but does not wait for
  cookies.
- An ephemeral session saves nothing of the above, and nothing is restored into it.
- Suggestions come only from the profile's own bookmarks and history. The address bar never
  sends what is typed anywhere.
- The self-test never touches the real vault (Task 1).
- The UI renders titles and URLs as text only.
- Git: never add a `Co-Authored-By:` trailer to any commit message.
- All commands are PowerShell, run from `D:\dev\vault`.

## File map

| File | Responsibility |
|---|---|
| `src-tauri/src/db.rs` | Adds the three tables to the schema. |
| `src-tauri/src/browser/cookies.rs` | New. Pure: the `Cookie` record, save, load, clear. |
| `src-tauri/src/browser/places.rs` | New. Pure: bookmarks, visits, suggestions. |
| `src-tauri/src/browser/model.rs` | Adds `SavedTab`, suspended tabs, save and restore of the list. |
| `src-tauri/src/browser/engine.rs` | Reads and restores cookies; records visits. |
| `src-tauri/src/browser/mod.rs` | Session data loading, `save_session`, `restore_session`, the new APIs. |
| `src-tauri/src/browser/commands.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` | New commands; `lock` and three tab commands become async; closing the window locks first. |
| `src-tauri/src/lockwatch.rs` | Saves before locking and every 30 seconds. |
| `src-tauri/src/browser/selftest.rs` | Own vault; a profile round trip. |
| `src/browser/api.ts`, `Toolbar.tsx`, `src/screens/Browser.tsx` | Restore, bookmark button, suggestions. |
| `src/browser/StartPage.tsx`, `src/browser/PrivacySettings.tsx` | New. |

The self-test is run with this command throughout ("the self-test command"):

```powershell
$env:SLATE_SELFTEST = "1"; cargo run --manifest-path src-tauri/Cargo.toml; $code = $LASTEXITCODE; Remove-Item Env:SLATE_SELFTEST; Get-Content "$env:TEMP\slate-selftest.log"; $code
```

---

## Task 1: The self-test gets its own vault

The self-test is about to create a profile. It must not do that in the real vault.

**Files:** modify `src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`.

**Interfaces**
- Produces: with `SLATE_SELFTEST` set in a debug build, the app's data root is
  `%TEMP%\slate-selftest-data` (emptied at start) and key derivation uses `KdfParams::TEST`.

- [ ] **Step 1: Write the failing check.** In `selftest.rs`, in `run`, directly after
  `report.check("ephemeral session starts", …);`:

```rust
    let own_vault = browser.data_root().starts_with(std::env::temp_dir())
        && browser.data_root().ends_with("slate-selftest-data");
    report.check("self-test uses its own data folder", own_vault, browser.data_root().display());
```

- [ ] **Step 2: Run the self-test command and see it fail.**
Expected: `FAIL self-test uses its own data folder: C:\Users\…\AppData\Local\app.slate.desktop`,
`RESULT FAIL`, exit code 1.

- [ ] **Step 3: Implement.** In `src-tauri/src/lib.rs`, in `setup`, replace

```rust
            let data_root = app.path().app_local_data_dir()?;
            let state = AppState::new(data_root.clone(), KdfParams::PRODUCTION)?;
```

with

```rust
            let data_root = app.path().app_local_data_dir()?;
            let kdf = KdfParams::PRODUCTION;
            // The self-test creates profiles. It gets a vault of its own, emptied on every
            // run, and fast key derivation. Never the real vault.
            #[cfg(debug_assertions)]
            let (data_root, kdf) = if std::env::var_os("SLATE_SELFTEST").is_some() {
                let root = std::env::temp_dir().join("slate-selftest-data");
                let _ = std::fs::remove_dir_all(&root);
                (root, KdfParams::TEST)
            } else {
                (data_root, kdf)
            };
            let state = AppState::new(data_root.clone(), kdf)?;
```

- [ ] **Step 4: Run the self-test command.**
Expected: `RESULT PASS`; the working-folder lines now show paths under
`…\Temp\slate-selftest-data\webview\`.

- [ ] **Step 5: Commit.**

```powershell
git add -A; git commit -m "Run the self-test against its own vault"
```

---

## Task 2: Schema, bookmarks, history and suggestions

**Files:** modify `src-tauri/src/db.rs`, `src-tauri/src/browser/mod.rs`; create
`src-tauri/src/browser/places.rs`.

**Interfaces**
- Produces: `db::init(conn)`; tables `cookies`, `bookmarks`, `visits`;
  `places::{Bookmark, Suggestion, MAX_VISITS, is_recordable, add_bookmark, remove_bookmark,
  bookmarks, record_visit, set_visit_title, visit_count, clear_visits, suggest}`.

- [ ] **Step 1: Write the failing schema test.** In `src-tauri/src/db.rs`, add to the tests:

```rust
    #[test]
    fn a_new_database_has_every_table() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(&dir.path().join("t.db"), &random_key()).unwrap();
        for table in ["meta", "cookies", "bookmarks", "visits"] {
            let found: i64 = conn
                .query_row("SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |row| row.get(0))
                .unwrap();
            assert_eq!(found, 1, "{table}");
        }
        // Opening again changes nothing and loses nothing.
        set_meta(&conn, "k", "v").unwrap();
        init(&conn).unwrap();
        assert_eq!(get_meta(&conn, "k").unwrap().as_deref(), Some("v"));
    }
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml db::`
Expected: compile error: `init` not found.

- [ ] **Step 2: Add the schema.** In `db.rs`, add above `open`:

```rust
/// Every table of a profile database. Safe to run on a database that already has them, which
/// is how a profile made by an earlier version gains the newer tables.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
    CREATE TABLE IF NOT EXISTS cookies (
        name TEXT NOT NULL,
        value TEXT NOT NULL,
        domain TEXT NOT NULL,
        path TEXT NOT NULL,
        expires INTEGER,
        http_only INTEGER NOT NULL,
        secure INTEGER NOT NULL,
        same_site INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS bookmarks (
        url TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        added_at INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS visits (
        url TEXT PRIMARY KEY,
        title TEXT NOT NULL,
        last_visit INTEGER NOT NULL,
        count INTEGER NOT NULL
    ) STRICT;
";

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}
```

and in `open`, replace the `conn.execute_batch("CREATE TABLE IF NOT EXISTS meta …")?;` statement
(keep its comment) with `init(&conn)?;`.

Run: `cargo test --manifest-path src-tauri/Cargo.toml db::`
Expected: all pass.

- [ ] **Step 3: Write `places.rs` with tests and stub bodies.** Add `pub mod places;` to
  `src-tauri/src/browser/mod.rs` (after `pub mod model;`). Create
  `src-tauri/src/browser/places.rs`:

```rust
//! Pure: bookmarks, visited pages, and the suggestions made from both. Works on any open
//! profile database.

use rusqlite::{params, Connection};
use serde::Serialize;

/// The most visited addresses a profile remembers. The least recently visited fall off.
pub const MAX_VISITS: usize = 5000;

#[derive(Clone, Debug, PartialEq, Serialize)]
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
    let _ = (conn, url, title, now);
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

pub fn clear_visits(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM visits", [])?;
    Ok(())
}

/// Up to `limit` bookmarks and visited pages whose address or title contains `text`.
/// Bookmarks first, then the most visited, then the most recent.
pub fn suggest(conn: &Connection, text: &str, limit: usize) -> rusqlite::Result<Vec<Suggestion>> {
    let _ = (conn, text, limit);
    Ok(Vec::new())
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
        assert_eq!(urls(&suggest(&conn, "0_d", 10).unwrap()).len(), 2);
        assert_eq!(urls(&suggest(&conn, "%", 10).unwrap()), ["https://a.example/100%_done"]);
    }
}
```

- [ ] **Step 4: Run the tests and see the right ones fail.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::places`
Expected: `only_web_pages…` and `bookmarks_are_listed…` pass; the other five fail on an assertion.

- [ ] **Step 5: Implement `record_visit` and `suggest`.** Replace the two stub functions:

```rust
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
```

```rust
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
```

- [ ] **Step 6: Run the tests.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::places`
Expected: 7 passed.

- [ ] **Step 7: Commit.**

```powershell
git add -A; git commit -m "Add bookmark, history and suggestion storage"
```

---

## Task 3: Cookie storage

**Files:** create `src-tauri/src/browser/cookies.rs`; modify `src-tauri/src/browser/mod.rs`.

**Interfaces**
- Produces: `cookies::Cookie { name, value, domain, path, expires: Option<i64>, http_only,
  secure, same_site: u8 }`, `cookies::{save, load, clear, fingerprint}`.

- [ ] **Step 1: Write the module with tests and stub bodies.** Add `pub mod cookies;` to
  `mod.rs` (after `pub mod commands;`). Create `src-tauri/src/browser/cookies.rs`:

```rust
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
    let _ = (conn, cookies);
    Ok(())
}

/// The stored cookies that have not expired at `now` (seconds since 1970).
pub fn load(conn: &Connection, now: i64) -> rusqlite::Result<Vec<Cookie>> {
    let _ = (conn, now);
    Ok(Vec::new())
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
```

- [ ] **Step 2: Run the tests and see them fail.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::cookies`
Expected: `cookies_come_back…`, `saving_replaces…` and `expired_cookies…` fail;
`clearing…`, `the_fingerprint…` and `cookie_values_are_not_readable…` pass (the last one
trivially, because nothing is written yet).

- [ ] **Step 3: Implement `save` and `load`.**

```rust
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
```

- [ ] **Step 4: Run the tests.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::cookies`
Expected: 6 passed.

- [ ] **Step 5: Commit.**

```powershell
git add -A; git commit -m "Add encrypted cookie storage"
```

---

## Task 4: Logins survive a lock

**Files:** modify `src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/mod.rs`,
`src-tauri/src/browser/commands.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lockwatch.rs`,
`src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`.

**Interfaces**
- Consumes: `cookies::*` (Task 3), `Browser::generation`.
- Produces: `browser::is_main_thread()`, `browser::unix_now()`,
  `browser::with_session_of(app, generation, f)`, `browser::save_session(app, with_cookies)`,
  `Browser::take_stored_cookies()`, `engine::{read_cookies, is_last_live}`; `lock_app` saves
  first; the commands `lock` and `browser_close` run off the main thread; closing the window
  locks before exiting.

When cookies are saved: every 30 seconds by the lock watcher, just before the last live tab is
closed, and on every lock except the panic key. All three happen on worker threads.

- [ ] **Step 1: Write the failing self-test.** In `selftest.rs`:

Add `use crate::browser::cookies;` to the imports and, below `COOKIE_CANARY`:

```rust
const SID_CANARY: &str = "CANARY-SID-77f1";
```

In `scan`, change the needle list to
`[PAGE_CANARY.as_bytes(), COOKIE_CANARY.as_bytes(), SID_CANARY.as_bytes()]`.

Replace the `SEEN` static and `seen` with:

```rust
/// Every request the test server received: (host without port, path, Referer, Cookie).
static SEEN: Mutex<Vec<(String, String, String, String)>> = Mutex::new(Vec::new());

/// The Referer headers of the requests received for `path` on `host`.
fn seen(host: &str, path: &str) -> Vec<String> {
    let seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.iter().filter(|(h, p, _, _)| h == host && p == path).map(|(_, _, r, _)| r.clone()).collect()
}

/// The Cookie headers of the requests received for `path` on `host`.
fn cookies_seen(host: &str, path: &str) -> Vec<String> {
    let seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.iter().filter(|(h, p, _, _)| h == host && p == path).map(|(_, _, _, c)| c.clone()).collect()
}
```

In `page`, add before the `_ =>` arm:

```rust
        "/login" => ("text/html", "<!doctype html><title>Selftest Login</title><body>in".into()),
        "/whoami" => ("text/html", "<!doctype html><title>Selftest Whoami</title><body>who".into()),
```

In `serve`, change the `SEEN…push((…))` call to push four fields, adding
`header(&request, "cookie"),` as the last, and replace the `let extra = …;` statement with:

```rust
                let extra = match path.as_str() {
                    "/download" => "Content-Disposition: attachment; filename=\"selftest.bin\"\r\n".to_string(),
                    // A login: one cookie that lasts until the browser closes and that scripts
                    // cannot read, one with an expiry.
                    "/login" => format!(
                        "Set-Cookie: sid={SID_CANARY}; HttpOnly; Path=/\r\nSet-Cookie: keep=yes; Max-Age=3600; Path=/\r\n"
                    ),
                    _ => String::new(),
                };
```

In `run`, add directly before the line
`report.lines.push(if report.failed { "RESULT FAIL".into() } else { "RESULT PASS".into() });`:

```rust
    // A profile remembers logins across a lock; they are stored encrypted.
    let passcode = "selftest-passcode";
    report.check("session for creating a profile", state.start_ephemeral().is_ok(), "");
    report.check("profile created", state.create_profile(passcode).is_ok(), "");
    lockwatch::lock_app(&app, false);
    report.check("profile unlocks", state.unlock(passcode).is_ok(), "");
    let login = browser::open_tab(&app, Some(&format!("{base}/login")), true).unwrap_or(0);
    report.check("login page loads", wait_for(30, || loaded(login, "Selftest Login")), format!("{:?}", title_of(login)));
    browser::save_session(&app, true);
    let stored = || state.with_session(|s| Ok(cookies::load(s.db(), 0)?)).unwrap_or_default();
    let names: Vec<String> = stored().into_iter().map(|c| c.name).collect();
    report.check(
        "a save stores every cookie of the profile",
        names.contains(&"sid".to_string()) && names.contains(&"keep".to_string()),
        format!("{names:?}"),
    );
    lockwatch::lock_app(&app, false);
    let (mut hits, mut unreadable) = (Vec::new(), Vec::new());
    wait_for(20, || {
        hits.clear();
        unreadable.clear();
        scan(browser.data_root(), &mut hits, &mut unreadable);
        unreadable.is_empty()
    });
    report.check("no cookie value readable on disk after lock", hits.is_empty(), format!("{hits:?}"));
    report.check("profile unlocks again", state.unlock(passcode).is_ok(), "");
    let who = browser::open_tab(&app, Some(&format!("{base}/whoami")), true).unwrap_or(0);
    report.check("page loads after unlock", wait_for(30, || loaded(who, "Selftest Whoami")), format!("{:?}", title_of(who)));
    let sent = cookies_seen("127.0.0.1", "/whoami").last().cloned().unwrap_or_default();
    report.check(
        "the saved login is sent with the first request after unlock",
        sent.contains(&format!("sid={SID_CANARY}")) && sent.contains("keep=yes"),
        &sent,
    );
    let visible = engine::eval(&app, who, "document.cookie");
    report.check("a restored HttpOnly cookie is still hidden from scripts", !visible.contains(SID_CANARY), &visible);
    lockwatch::lock_app(&app, false);

    // An ephemeral session gets none of it.
    report.check("ephemeral session after the profile", state.start_ephemeral().is_ok(), "");
    let e = browser::open_tab(&app, Some(&format!("{base}/whoami")), true).unwrap_or(0);
    wait_for(30, || loaded(e, "Selftest Whoami"));
    let sent = cookies_seen("127.0.0.1", "/whoami").last().cloned().unwrap_or_default();
    report.check("an ephemeral session receives no saved login", !sent.contains("sid="), &sent);
    lockwatch::lock_app(&app, false);
```

- [ ] **Step 2: See it fail to compile, then fail.** `browser::save_session` does not exist. Add
  a stub to `mod.rs` to see the real failure:

```rust
pub fn save_session(_app: &AppHandle, _with_cookies: bool) {}
```

Run the self-test command.
Expected: `FAIL a save stores every cookie of the profile: []`,
`FAIL the saved login is sent with the first request after unlock`, the other new checks
`PASS`, `RESULT FAIL`.

- [ ] **Step 3: Read and restore cookies in the engine.** In `engine.rs`:

Add `GetCookiesCompletedHandler` to the `webview2_com` import list,
`use std::time::Duration;` and `use crate::browser::cookies::Cookie;`.

Add `cookies_restored: bool,` to `struct Engine`.

Add above `load`:

```rust
unsafe fn cookie_manager(core: &ICoreWebView2) -> windows::core::Result<ICoreWebView2CookieManager> {
    core.cast::<ICoreWebView2_2>()?.CookieManager()
}

unsafe fn read_cookie(cookie: &ICoreWebView2Cookie) -> windows::core::Result<Cookie> {
    let (mut expires, mut session, mut http_only, mut secure) = (0f64, BOOL(0), BOOL(0), BOOL(0));
    let mut same_site = COREWEBVIEW2_COOKIE_SAME_SITE_KIND(0);
    cookie.Expires(&mut expires)?;
    cookie.IsSession(&mut session)?;
    cookie.IsHttpOnly(&mut http_only)?;
    cookie.IsSecure(&mut secure)?;
    cookie.SameSite(&mut same_site)?;
    Ok(Cookie {
        name: read_text(|p| cookie.Name(p)),
        value: read_text(|p| cookie.Value(p)),
        domain: read_text(|p| cookie.Domain(p)),
        path: read_text(|p| cookie.Path(p)),
        expires: (!session.as_bool()).then_some(expires as i64),
        http_only: http_only.as_bool(),
        secure: secure.as_bool(),
        same_site: same_site.0 as u8,
    })
}

/// Every cookie the session's tabs hold, or `None` when no tab has a live page (nothing can
/// have changed then) or WebView2 does not answer. Waits for WebView2: not for the main thread.
pub(super) fn read_cookies(app: &AppHandle) -> Option<Vec<Cookie>> {
    let (tx, rx) = mpsc::channel();
    let started = browser::on_main(app, move || {
        let Some(core) = engine(|e| e.tabs.values().next().map(|t| t.core.clone())) else {
            return false;
        };
        unsafe {
            let Ok(manager) = cookie_manager(&core) else { return false };
            manager
                .GetCookies(
                    // An empty address asks for the cookies of every site.
                    &HSTRING::new(),
                    &GetCookiesCompletedHandler::create(Box::new(move |err, list| {
                        let read = (|| -> windows::core::Result<Vec<Cookie>> {
                            err?;
                            let list = list.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                            let mut count = 0;
                            list.Count(&mut count)?;
                            let mut cookies = Vec::new();
                            for index in 0..count {
                                cookies.push(read_cookie(&list.GetValueAtIndex(index)?)?);
                            }
                            Ok(cookies)
                        })();
                        let _ = tx.send(read.ok());
                        Ok(())
                    })),
                )
                .is_ok()
        }
    })
    .unwrap_or(false);
    if !started {
        return None;
    }
    rx.recv_timeout(Duration::from_secs(10)).ok().flatten()
}

/// Puts stored cookies into the profile `core` belongs to. Returns how many were accepted.
unsafe fn restore_cookies(core: &ICoreWebView2, cookies: &[Cookie]) -> usize {
    let Ok(manager) = cookie_manager(core) else { return 0 };
    let mut restored = 0;
    for c in cookies {
        let added = (|| -> windows::core::Result<()> {
            let cookie = manager.CreateCookie(
                &HSTRING::from(c.name.as_str()),
                &HSTRING::from(c.value.as_str()),
                &HSTRING::from(c.domain.as_str()),
                &HSTRING::from(c.path.as_str()),
            )?;
            if let Some(expires) = c.expires {
                cookie.SetExpires(expires as f64)?;
            }
            cookie.SetIsHttpOnly(c.http_only)?;
            cookie.SetIsSecure(c.secure)?;
            cookie.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND(c.same_site as i32))?;
            manager.AddOrUpdateCookie(&cookie)
        })();
        restored += usize::from(added.is_ok());
    }
    restored
}

/// True if `id` is the only tab with a live page. Touches no COM object: safe from any thread.
pub(super) fn is_last_live(id: u32) -> bool {
    engine(|e| e.tabs.len() == 1 && e.tabs.contains_key(&id))
}
```

In `create`, directly after the `wire(app, id, &env, &controller, &core).map_err(internal)?;`
line:

```rust
    // The first page of a session receives the profile's saved cookies before it loads anything.
    if !engine(|e| std::mem::replace(&mut e.cookies_restored, true)) {
        restore_cookies(&core, &browser.take_stored_cookies());
    }
```

In `run_shortcut`, replace the `Shortcut::CloseTab` arm, so that closing does not run on the
main thread (closing the last live tab saves cookies first, which must not wait there):

```rust
        Shortcut::CloseTab => {
            if let Some(id) = active {
                let app = app.clone();
                thread::spawn(move || browser::close_tab(&app, id));
            }
        }
```

- [ ] **Step 4: Load, save and guard in `mod.rs`.**

Add to the imports: `use std::time::{SystemTime, UNIX_EPOCH};`, `use crate::session::Session;`
and `use cookies::Cookie;`.

Add below `on_main`:

```rust
pub fn is_main_thread() -> bool {
    MAIN_THREAD.get() == Some(&thread::current().id())
}

/// Seconds since 1970.
pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Runs `f` with the open session, but only if no lock has begun since `generation` was read.
/// Everything that writes data gathered earlier goes through here: it is what keeps one
/// profile's data out of another profile's database.
pub fn with_session_of<T>(
    app: &AppHandle,
    generation: u64,
    f: impl FnOnce(&Session) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let browser = app.state::<Browser>();
    app.state::<AppState>().with_session(|session| {
        if browser.generation() != generation {
            return Err(AppError::Locked);
        }
        f(session)
    })
}
```

Add to `struct Browser`:

```rust
    /// The profile's saved cookies, waiting for the session's first page.
    stored_cookies: Mutex<Vec<Cookie>>,
    /// Fingerprint of the cookies last written, to skip writing an unchanged set.
    cookie_print: Mutex<Option<u64>>,
```

with `stored_cookies: Mutex::new(Vec::new()),` and `cookie_print: Mutex::new(None),` in
`Browser::new`, and to `impl Browser`:

```rust
    /// Hands the saved cookies to the engine, once.
    pub fn take_stored_cookies(&self) -> Vec<Cookie> {
        std::mem::take(&mut *locked(&self.stored_cookies))
    }
```

Replace `load_sites_off` (function and doc comment) with:

```rust
/// Copies what the open session remembers into `Browser`, once per session: the switched-off
/// sites and the saved cookies. Does nothing while locked. The copying happens inside
/// `with_session`, so a lock cannot slip in between reading a profile and storing its data here.
fn load_session_data(app: &AppHandle) {
    let browser = app.state::<Browser>();
    if locked(&browser.sites_off).is_some() {
        return;
    }
    let now = unix_now();
    let _ = app.state::<AppState>().with_session(|session| {
        let sites: HashSet<String> = db::get_meta(session.db(), SITES_OFF_KEY)?
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        let saved = if session.is_ephemeral() { Vec::new() } else { cookies::load(session.db(), now)? };
        let first = {
            let mut guard = locked(&browser.sites_off);
            let first = guard.is_none();
            guard.get_or_insert(sites);
            first
        };
        if first {
            *locked(&browser.stored_cookies) = saved;
        }
        Ok(())
    });
}
```

and change its two callers (`set_site_blocking` and `navigate`) to call `load_session_data(app)`.

Replace the `save_session` stub with:

```rust
/// Writes what the open profile should remember into its database. `with_cookies` is false for
/// the panic key, which must not wait for WebView2. An ephemeral session saves nothing.
pub fn save_session(app: &AppHandle, with_cookies: bool) {
    let browser = app.state::<Browser>();
    let generation = browser.generation();
    let persistent = app.state::<AppState>().with_session(|session| Ok(!session.is_ephemeral())).unwrap_or(false);
    if !persistent {
        return;
    }
    if with_cookies && !is_main_thread() {
        save_cookies(app, generation);
    }
}

fn save_cookies(app: &AppHandle, generation: u64) {
    let browser = app.state::<Browser>();
    let Some(found) = engine::read_cookies(app) else { return };
    let print = cookies::fingerprint(&found);
    if *locked(&browser.cookie_print) == Some(print) {
        return;
    }
    let saved = with_session_of(app, generation, |session| Ok(cookies::save(session.db(), &found)?));
    if saved.is_ok() {
        *locked(&browser.cookie_print) = Some(print);
    }
}
```

In `close_tab`, add as the first statement:

```rust
    // The cookies live in the pages. Before the last one goes, write them down.
    if !is_main_thread() && engine::is_last_live(id) {
        save_session(app, true);
    }
```

In `shutdown`, next to the other clears:

```rust
    locked(&app.state::<Browser>().stored_cookies).clear();
    *locked(&app.state::<Browser>().cookie_print) = None;
```

- [ ] **Step 5: Save on lock, every 30 seconds, and on closing the window.**

In `lockwatch.rs`, in `lock_app`, add before the first `crate::browser::shutdown(app);`:

```rust
    // Hidden first when the panic key was pressed; then remember, then destroy.
    crate::browser::save_session(app, !hide);
```

Update `lock_app`'s doc comment to begin
`/// The single path by which the app locks: hide (for the panic key), save what the profile remembers, destroy every tab …`.

Add `pub const SAVE_EVERY_TICKS: u32 = 6;` below `POLL_SECS` with the comment
`/// The profile's cookies and tabs are saved every this many polls (30 seconds).`
In `spawn`, add `let mut ticks = 0u32;` next to `let mut last_tick`, and at the end of the loop
body (after the `if decide(…)` block):

```rust
            ticks = ticks.wrapping_add(1);
            if ticks % SAVE_EVERY_TICKS == 0 {
                crate::browser::save_session(&app, true);
            }
```

In `src-tauri/src/commands.rs`, change the `lock` command to run on a worker thread:

```rust
// `async` attribute: locking saves cookies first, which waits for WebView2 and cannot be done
// from inside a callback of the app's own UI.
#[tauri::command(async)]
pub fn lock(app: AppHandle) {
    lockwatch::lock_app(&app, false);
}
```

In `src-tauri/src/browser/commands.rs`, change `#[tauri::command]` above `browser_close` to
`#[tauri::command(async)]` with the comment
`// `async`: closing the last live tab saves cookies first; see `lock`.`

In `src-tauri/src/lib.rs`, replace the whole `.on_window_event(…)` call with:

```rust
        .on_window_event(|window, event| match event {
            WindowEvent::Resized(_) => {
                if window.is_minimized().unwrap_or(false) {
                    let app = window.app_handle().clone();
                    if app.state::<AppState>().settings().lock_on_minimize {
                        // On a worker thread: locking saves cookies, which waits for WebView2.
                        std::thread::spawn(move || lockwatch::lock_app(&app, false));
                    }
                }
            }
            // Closing the window locks first, so that logins and tabs are saved, then exits.
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
                let app = window.app_handle().clone();
                std::thread::spawn(move || {
                    lockwatch::lock_app(&app, false);
                    app.exit(0);
                });
            }
            _ => {}
        })
```

- [ ] **Step 6: Run everything.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test command.
Expected: `RESULT PASS`.

**If `a save stores every cookie of the profile` fails with an empty list** while the login
page loaded: `GetCookies` with an empty address does not return everything in this WebView2.
Stop and report; the design then needs the list of sites to ask for, which is a change to this
plan.

**If only `the saved login is sent with the first request after unlock` fails** (the save check
passed): cookies added with `AddOrUpdateCookie` are not in place when the navigation starts.
Then, in `engine::create`, after `restore_cookies`, wait for one `GetCookies` round trip before
returning: create an `mpsc::channel`, call `manager.GetCookies(&HSTRING::new(), handler)` with
a handler that sends `()`, and `webview2_com::wait_with_pump(rx)` (the `ENGINE` mutex is not
held there). Record it as a deviation. If it still fails, stop and report.

- [ ] **Step 7: Check closing the window by hand.** Run `pnpm tauri dev`, create a profile, log
  in to any site, close the window with the X within a few seconds, start again, unlock.
Expected: the app exits within a second or two of the click, leaves no `slate.exe` or
`msedgewebview2.exe` behind (`Get-Process slate, msedgewebview2 -ErrorAction SilentlyContinue`),
and the site is still logged in after the unlock.

- [ ] **Step 8: Commit.**

```powershell
git add -A; git commit -m "Remember site logins in the profile"
```

---

## Task 5: Tabs come back

**Files:** modify `src-tauri/src/browser/model.rs`, `src-tauri/src/browser/mod.rs`,
`src-tauri/src/browser/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`,
`src/browser/api.ts`, `src/screens/Browser.tsx`, `src/screens/Browser.test.tsx`,
`src/App.test.tsx`.

**Interfaces**
- Produces: `model::SavedTab { url, title, active }`, `TabInfo::suspended`,
  `TabList::{to_saved, restore, wake}`, `browser::restore_session(app) -> Result<BrowserSnapshot, AppError>`,
  command `browser_restore`, `browserApi.restore()`. `browser_activate` and `browser_cycle`
  become async. `save_session` also writes the tab list.

A restored tab is an entry in the list with an address and a title and no page ("suspended").
It gets its page the first time it becomes the active tab.

- [ ] **Step 1: Write the failing model tests.** In `model.rs`, add to the tests:

```rust
    #[test]
    fn the_list_is_saved_without_blank_tabs() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let _blank = list.open(false).unwrap();
        let c = list.open(true).unwrap();
        list.update(a, |t| { t.url = "https://a.example/".into(); t.title = "A".into(); });
        list.update(c, |t| { t.url = "https://c.example/".into(); t.title = "C".into(); });
        assert_eq!(
            list.to_saved(),
            vec![
                SavedTab { url: "https://a.example/".into(), title: "A".into(), active: false },
                SavedTab { url: "https://c.example/".into(), title: "C".into(), active: true },
            ]
        );
    }

    #[test]
    fn restored_tabs_are_suspended_until_woken() {
        let saved = vec![
            SavedTab { url: "https://www.a.example/x".into(), title: "A".into(), active: false },
            SavedTab { url: "https://b.example/".into(), title: "B".into(), active: true },
        ];
        let mut list = TabList::default();
        let active = list.restore(&saved).unwrap();
        let snapshot = list.snapshot();
        assert_eq!(snapshot.tabs.len(), 2);
        assert_eq!(snapshot.active, Some(active));
        assert_eq!(list.get(active).unwrap().url, "https://b.example/");
        let first = &snapshot.tabs[0];
        assert_eq!((first.title.as_str(), first.site.as_str(), first.loading, first.suspended), ("A", "a.example", false, true));
        // Waking hands out the address once.
        assert_eq!(list.wake(active).as_deref(), Some("https://b.example/"));
        assert_eq!(list.wake(active), None);
        assert_eq!(list.wake(9999), None);
        // What is saved again is the same list.
        assert_eq!(list.to_saved(), saved);
    }

    #[test]
    fn restoring_needs_an_empty_list_and_something_to_restore() {
        let saved = vec![SavedTab { url: "https://a.example/".into(), title: "A".into(), active: false }];
        let mut list = TabList::default();
        assert_eq!(list.restore(&[]), None);
        // No tab was marked active: the first one is.
        let active = list.restore(&saved).unwrap();
        assert_eq!(list.active(), Some(active));
        assert_eq!(list.restore(&saved), None, "restored on top of existing tabs");
        assert_eq!(list.snapshot().tabs.len(), 1);
        let many: Vec<SavedTab> = (0..MAX_TABS + 5)
            .map(|n| SavedTab { url: format!("https://n{n}.example/"), title: String::new(), active: false })
            .collect();
        let mut list = TabList::default();
        list.restore(&many);
        assert_eq!(list.snapshot().tabs.len(), MAX_TABS);
    }
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::model`
Expected: compile errors: `SavedTab`, `to_saved`, `restore`, `wake` not found.

- [ ] **Step 2: Implement in the model.** In `model.rs`:

Change the first line to `use serde::{Deserialize, Serialize};` and add
`use crate::browser::blocker;`. Add above `struct TabInfo`:

```rust
/// One tab as a profile remembers it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
    pub active: bool,
}
```

Add to `struct TabInfo` (before `playing`):

```rust
    /// Restored from the profile and not loaded yet. It gets a page when it is first shown.
    #[serde(skip)]
    pub suspended: bool,
```

and `suspended: false,` to the literal in `TabList::open`. Add to `impl TabList`:

```rust
    /// The tabs worth remembering: those that have an address.
    pub fn to_saved(&self) -> Vec<SavedTab> {
        self.tabs
            .iter()
            .filter(|tab| !tab.url.is_empty())
            .map(|tab| SavedTab { url: tab.url.clone(), title: tab.title.clone(), active: self.active == Some(tab.id) })
            .collect()
    }

    /// Fills an empty list with remembered tabs, none of them loaded. Returns the active tab.
    pub fn restore(&mut self, saved: &[SavedTab]) -> Option<u32> {
        if !self.tabs.is_empty() {
            return None;
        }
        let mut active = None;
        for tab in saved.iter().take(MAX_TABS) {
            let Some(id) = self.open(false) else { break };
            self.update(id, |info| {
                info.url = tab.url.clone();
                info.title = if tab.title.is_empty() { tab.url.clone() } else { tab.title.clone() };
                info.site = blocker::site_of(&tab.url).unwrap_or_default();
                info.suspended = true;
            });
            if tab.active {
                active = Some(id);
            }
        }
        let active = active.or(self.tabs.first().map(|tab| tab.id))?;
        self.active = Some(active);
        Some(active)
    }

    /// If tab `id` is suspended, marks it as no longer so and returns the address to load.
    pub fn wake(&mut self, id: u32) -> Option<String> {
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id && tab.suspended)?;
        tab.suspended = false;
        Some(tab.url.clone())
    }
```

Run:
`cargo test --manifest-path src-tauri/Cargo.toml browser::model`
Expected: all pass.

- [ ] **Step 3: Write the failing self-test checks.** In `selftest.rs`, in the profile part
  added in Task 4:

Directly after the `login page loads` check, open a second tab so there are two to remember:

```rust
    let two = browser::open_tab(&app, Some(&format!("{base}/two")), false).unwrap_or(0);
    report.check("background tab loads", wait_for(30, || loaded(two, "Selftest Two")), format!("{:?}", title_of(two)));
```

Directly after the `profile unlocks again` check:

```rust
    // The tabs come back: the active one loads, the other waits until it is shown.
    let restored = browser::restore_session(&app);
    let tabs = browser.snapshot().tabs;
    let listed: Vec<(String, String)> = tabs.iter().map(|t| (t.url.clone(), t.title.clone())).collect();
    report.check(
        "tabs are restored with their addresses and titles",
        restored.is_ok()
            && listed == vec![(format!("{base}/login"), "Selftest Login".to_string()), (format!("{base}/two"), "Selftest Two".to_string())],
        format!("{listed:?}"),
    );
    let (first, second) = (tabs.first().map(|t| t.id).unwrap_or(0), tabs.get(1).map(|t| t.id).unwrap_or(0));
    report.check("the tab that was active is active again", browser.snapshot().active == Some(first), format!("{:?}", browser.snapshot().active));
    report.check("only the active tab gets a page", wait_for(30, || engine::live_count() == 1), engine::live_count());
    // The restored tab reloads the login page. Its request was made before that page could set
    // anything, so a login cookie in it can only have come from the profile.
    wait_for(30, || loaded(first, "Selftest Login"));
    let sent = cookies_seen("127.0.0.1", "/login").last().cloned().unwrap_or_default();
    report.check("a restored tab's first request carries the saved login", sent.contains(&format!("sid={SID_CANARY}")), &sent);
    browser::activate_tab(&app, second);
    report.check("a restored tab loads when it is shown", wait_for(30, || engine::live_count() == 2 && loaded(second, "Selftest Two")), engine::live_count());
    let _ = browser::restore_session(&app);
    report.check("restoring twice adds nothing", browser.snapshot().tabs.len() == 2, browser.snapshot().tabs.len());
```

and, in the ephemeral part, after `ephemeral session after the profile`:

```rust
    let _ = browser::restore_session(&app);
    let fresh = browser.snapshot().tabs;
    report.check("an ephemeral session starts with one blank tab", fresh.len() == 1 && fresh[0].url.is_empty(), format!("{}", fresh.len()));
```

- [ ] **Step 4: Implement saving and restoring in `mod.rs`.**

Add to `struct Browser`:

```rust
    /// True once the open session's saved tabs have been put back (or found absent).
    restored: AtomicBool,
```

with `restored: AtomicBool::new(false),` in `Browser::new`, and
`app.state::<Browser>().restored.store(false, Ordering::SeqCst);` next to the other clears in
`shutdown`.

Add below `SITES_OFF_KEY`:

```rust
/// Where the profile keeps its open tabs: a JSON array of `SavedTab`.
const TABS_KEY: &str = "open_tabs";
```

In `save_session`, add before the `if with_cookies …` block:

```rust
    let tabs = browser.with_list(|list| list.to_saved());
    if let Ok(json) = serde_json::to_string(&tabs) {
        let _ = with_session_of(app, generation, |session| Ok(db::set_meta(session.db(), TABS_KEY, &json)?));
    }
```

Add below `save_cookies`:

```rust
/// Gives a suspended tab its page.
fn wake(app: &AppHandle, id: u32) {
    if let Some(url) = app.state::<Browser>().with_list(|list| list.wake(id)) {
        let _ = navigate(app, id, &url);
    }
}

/// Called by the UI when the browser screen appears. The first call in a session puts back the
/// tabs the profile remembers; a session with no tabs gets one blank tab. Creates a page: not
/// for a plain (synchronous) command.
pub fn restore_session(app: &AppHandle) -> Result<BrowserSnapshot, AppError> {
    let browser = app.state::<Browser>();
    app.state::<AppState>().with_session(|session| {
        if browser.restored.swap(true, Ordering::SeqCst) || session.is_ephemeral() {
            return Ok(());
        }
        let saved: Vec<model::SavedTab> = db::get_meta(session.db(), TABS_KEY)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        browser.with_list(|list| list.restore(&saved));
        Ok(())
    })?;
    match browser.snapshot().active {
        Some(active) => wake(app, active),
        None => {
            open_tab(app, None, true)?;
        }
    }
    emit_tabs(app);
    Ok(browser.full_snapshot())
}
```

Wake the tab that becomes active:

- in `activate_tab`, add `wake(app, id);` as the first statement inside the `if`;
- in `cycle`, add `wake(app, id);` as the first statement inside the `if let`;
- in `close_tab`, after `app.state::<Browser>().with_list(|list| list.close(id));`, add

```rust
    if let Some(next) = app.state::<Browser>().snapshot().active {
        wake(app, next);
    }
```

In `navigate`, in the `list.update(id, |tab| { … })` closure, add `tab.suspended = false;`.

In `commands.rs` add:

```rust
#[tauri::command(async)]
pub fn browser_restore(app: AppHandle) -> CmdResult<BrowserSnapshot> {
    browser::restore_session(&app)
}
```

change `#[tauri::command]` above `browser_activate` and `browser_cycle` to
`#[tauri::command(async)]` (comment: `// `async`: showing a restored tab creates its page.`), and
register `browser::commands::browser_restore,` in `generate_handler!` in `lib.rs`.

- [ ] **Step 5: Run the Rust side.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test command.
Expected: `RESULT PASS`.

- [ ] **Step 6: Make the UI ask for a restore.** In `src/browser/api.ts`, add to `browserApi`:

```ts
  /** Puts back the profile's tabs (first call in a session), or opens a first blank tab. */
  restore: () => invoke<TabsSnapshot>("browser_restore"),
```

In `src/screens/Browser.test.tsx`: add `restore: vi.fn(),` to the mocked `browserApi`; replace
every `mockedBrowser.tabs.mockResolvedValue(` with `mockedBrowser.restore.mockResolvedValue(`;
delete the tests `opens a first tab when there are none` and
`shows existing tabs without opening another`; and add:

```tsx
test("asks the backend to restore the session and shows what comes back", async () => {
  mockedBrowser.restore.mockResolvedValue(oneTab);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  expect(await screen.findByRole("button", { name: "Example" })).toBeInTheDocument();
  expect(mockedBrowser.restore).toHaveBeenCalledTimes(1);
  expect(mockedBrowser.open).not.toHaveBeenCalled();
});
```

Run: `pnpm test src/screens/Browser.test.tsx`
Expected: the new test and the tests that relied on `tabs` fail.

In `src/screens/Browser.tsx`, replace

```tsx
    void browserApi.tabs().then((current) => {
      if (cancelled) return;
      setSnapshot(current);
      if (current.tabs.length === 0) void browserApi.open();
    });
```

with

```tsx
    void browserApi.restore().then((current) => {
      if (!cancelled) setSnapshot(current);
    });
```

and change the comment above that effect to
`// Put back the profile's tabs (or get a first blank one), and follow backend events.`

`src/App.test.tsx` mocks the browser API for the same screen: give its mock a `restore` that
resolves to the snapshot it gave `tabs`.

Run: `pnpm build`
Expected: no type errors.
Run: `pnpm test`
Expected: 53 passed (one fewer than before: two tests replaced by one).

- [ ] **Step 7: Commit.**

```powershell
git add -A; git commit -m "Restore a profile's tabs after unlock"
```

---

## Task 6: History, and a privacy section in settings

**Files:** modify `src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/engine.rs`,
`src-tauri/src/browser/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`,
`src/browser/api.ts`, `src/screens/Browser.tsx`, `src/screens/Browser.test.tsx`; create
`src/browser/PrivacySettings.tsx`, `src/browser/PrivacySettings.test.tsx`.

**Interfaces**
- Consumes: `places::*` (Task 2), `with_session_of`.
- Produces: `Browser::history_on()`, `browser::{record_visit, retitle_visit, HistoryStatus,
  history_status, set_history_enabled, clear_history, clear_cookies}`,
  `engine::delete_cookies()`, commands `history_status`, `history_set_enabled { enabled }`,
  `history_clear`, `cookies_clear`, the matching `browserApi` functions, `<PrivacySettings />`.

A page is remembered when its top-level load succeeds. History can be switched off per profile
(`meta` key `history_enabled`, `"0"` for off) and cleared. An ephemeral session records history
into its own database, which is deleted with the session.

- [ ] **Step 1: Write the failing self-test checks.** In `selftest.rs`, add
  `use crate::browser::places;` and, in the profile part, directly after the
  `a restored tab loads when it is shown` check from Task 5:

```rust
    // Pages are remembered once loaded, unless history is switched off.
    let visits = || state.with_session(|s| Ok(places::visit_count(s.db())?)).unwrap_or(0);
    let found = |text: &str| state.with_session(|s| Ok(places::suggest(s.db(), text, 5)?)).unwrap_or_default();
    report.check("loaded pages are in the history", wait_for(10, || visits() >= 2), visits());
    let two_url = format!("{base}/two");
    let titled = || found("Selftest Two");
    report.check(
        "a visit is stored with its title",
        wait_for(10, || titled().len() == 1 && titled()[0].url == two_url),
        format!("{:?}", titled()),
    );
    report.check("history switched off", browser::set_history_enabled(&app, false).is_ok(), "");
    let before = visits();
    let _ = browser::navigate(&app, second, &format!("{base}/perm"));
    wait_for(30, || loaded(second, "Selftest Perm"));
    thread::sleep(Duration::from_secs(1));
    report.check("nothing is recorded while history is off", visits() == before, visits());
    report.check("history switched on", browser::set_history_enabled(&app, true).is_ok(), "");
    report.check("history cleared", browser::clear_history(&app).is_ok() && visits() == 0, visits());
    report.check("saved logins cleared", browser::clear_cookies(&app).is_ok(), "");
    let _ = browser::navigate(&app, second, &format!("{base}/whoami"));
    wait_for(30, || loaded(second, "Selftest Whoami"));
    let sent = cookies_seen("127.0.0.1", "/whoami").last().cloned().unwrap_or_default();
    report.check("after clearing, no login is sent", !sent.contains("sid="), &sent);
    let left = state.with_session(|s| Ok(cookies::load(s.db(), 0)?.len())).unwrap_or(99);
    report.check("after clearing, no login is stored", left == 0, left);
```

The later check `the saved login is sent with the first request after unlock` needs the login
back. Directly after the block above, log in again:

```rust
    let _ = browser::navigate(&app, second, &format!("{base}/login"));
    wait_for(30, || loaded(second, "Selftest Login"));
```

From here on, `the saved login is sent with the first request after unlock` only confirms that
a login made in this session is sent. What proves that a login survives a lock is Task 5's
check `a restored tab's first request carries the saved login`, which runs before any of this.

- [ ] **Step 2: Implement in the backend.** In `mod.rs`:

Add `history_on: AtomicBool,` to `struct Browser`, `history_on: AtomicBool::new(true),` to
`Browser::new`, and to `impl Browser`:

```rust
    /// False when the open profile has history switched off.
    pub fn history_on(&self) -> bool {
        self.history_on.load(Ordering::Relaxed)
    }
```

Add below `TABS_KEY`:

```rust
/// "0" when the profile has history switched off. Absent means on.
const HISTORY_KEY: &str = "history_enabled";
```

In `load_session_data`, inside the `with_session` closure, read the switch next to `sites`:

```rust
        let history_on = db::get_meta(session.db(), HISTORY_KEY)?.as_deref() != Some("0");
```

and store it inside the `if first { … }` block:
`browser.history_on.store(history_on, Ordering::Relaxed);`. In `shutdown`, next to the other
clears: `app.state::<Browser>().history_on.store(true, Ordering::Relaxed);`.

Add below `restore_session`:

```rust
/// Remembers that tab `id` finished loading its page. Safe from an event handler: the write
/// happens on another thread, and only into the session the page belonged to.
pub fn record_visit(app: &AppHandle, id: u32) {
    let browser = app.state::<Browser>();
    if !browser.history_on() {
        return;
    }
    let Some((url, title)) = browser.with_list(|list| list.get(id).map(|tab| (tab.url.clone(), tab.title.clone()))) else {
        return;
    };
    if !places::is_recordable(&url) {
        return;
    }
    let title = if title == url { String::new() } else { title };
    let (app, generation) = (app.clone(), browser.generation());
    thread::spawn(move || {
        let _ = with_session_of(&app, generation, |session| {
            Ok(places::record_visit(session.db(), &url, &title, unix_now())?)
        });
    });
}

/// The page in tab `id` changed its title: correct the remembered one. No visit is counted.
pub fn retitle_visit(app: &AppHandle, id: u32) {
    let browser = app.state::<Browser>();
    if !browser.history_on() {
        return;
    }
    let Some((url, title)) = browser.with_list(|list| list.get(id).map(|tab| (tab.url.clone(), tab.title.clone()))) else {
        return;
    };
    if title.is_empty() || title == url || !places::is_recordable(&url) {
        return;
    }
    let (app, generation) = (app.clone(), browser.generation());
    thread::spawn(move || {
        let _ = with_session_of(&app, generation, |session| Ok(places::set_visit_title(session.db(), &url, &title)?));
    });
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryStatus {
    pub enabled: bool,
    /// How many addresses the profile remembers.
    pub count: u64,
}

pub fn history_status(app: &AppHandle) -> Result<HistoryStatus, AppError> {
    load_session_data(app);
    let count = app.state::<AppState>().with_session(|session| Ok(places::visit_count(session.db())?))?;
    Ok(HistoryStatus { enabled: app.state::<Browser>().history_on(), count })
}

pub fn set_history_enabled(app: &AppHandle, enabled: bool) -> Result<HistoryStatus, AppError> {
    load_session_data(app);
    let browser = app.state::<Browser>();
    app.state::<AppState>().with_session(|session| {
        db::set_meta(session.db(), HISTORY_KEY, if enabled { "1" } else { "0" })?;
        browser.history_on.store(enabled, Ordering::Relaxed);
        Ok(())
    })?;
    history_status(app)
}

pub fn clear_history(app: &AppHandle) -> Result<HistoryStatus, AppError> {
    app.state::<AppState>().with_session(|session| Ok(places::clear_visits(session.db())?))?;
    history_status(app)
}

/// Signs out everywhere: removes every cookie from the live pages and from the profile.
pub fn clear_cookies(app: &AppHandle) -> Result<(), AppError> {
    let browser = app.state::<Browser>();
    let generation = browser.generation();
    on_main(app, engine::delete_cookies);
    locked(&browser.stored_cookies).clear();
    *locked(&browser.cookie_print) = None;
    with_session_of(app, generation, |session| Ok(cookies::clear(session.db())?))
}
```

In `engine.rs`:

Add below `restore_cookies`:

```rust
/// Main thread only. Removes every cookie the session's pages hold.
pub(super) fn delete_cookies() {
    if let Some(core) = engine(|e| e.tabs.values().next().map(|t| t.core.clone())) {
        unsafe {
            if let Ok(manager) = cookie_manager(&core) {
                let _ = manager.DeleteAllCookies();
            }
        }
    }
}
```

In the `NavigationCompleted` handler, replace

```rust
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
```

with

```rust
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            if success.as_bool() {
                browser::record_visit(&handle, id);
            }
            Ok(())
```

and in the `DocumentTitleChanged` handler, add `browser::retitle_visit(&handle, id);` after the
`sync(&handle, id, &core);` call, inside the `if let`.

In `commands.rs` add (import `HistoryStatus` from `crate::browser`):

```rust
#[tauri::command]
pub fn history_status(app: AppHandle) -> CmdResult<HistoryStatus> {
    browser::history_status(&app)
}

#[tauri::command]
pub fn history_set_enabled(app: AppHandle, enabled: bool) -> CmdResult<HistoryStatus> {
    browser::set_history_enabled(&app, enabled)
}

#[tauri::command]
pub fn history_clear(app: AppHandle) -> CmdResult<HistoryStatus> {
    browser::clear_history(&app)
}

#[tauri::command]
pub fn cookies_clear(app: AppHandle) -> CmdResult<()> {
    browser::clear_cookies(&app)
}
```

and register the four in `generate_handler!` in `lib.rs`.

- [ ] **Step 3: Run the Rust side.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test command.
Expected: `RESULT PASS`.

- [ ] **Step 4: Write the failing component tests.** In `src/browser/api.ts` add:

```ts
export type HistoryStatus = { enabled: boolean; count: number };
```

and to `browserApi`:

```ts
  historyStatus: () => invoke<HistoryStatus>("history_status"),
  setHistoryEnabled: (enabled: boolean) => invoke<HistoryStatus>("history_set_enabled", { enabled }),
  clearHistory: () => invoke<HistoryStatus>("history_clear"),
  clearCookies: () => invoke<void>("cookies_clear"),
```

Create `src/browser/PrivacySettings.test.tsx`:

```tsx
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import PrivacySettings from "./PrivacySettings";
import { browserApi } from "./api";

vi.mock("./api", () => ({
  browserApi: {
    historyStatus: vi.fn(),
    setHistoryEnabled: vi.fn(),
    clearHistory: vi.fn(),
    clearCookies: vi.fn(),
  },
}));

const mocked = vi.mocked(browserApi);

beforeEach(() => {
  vi.clearAllMocks();
  mocked.historyStatus.mockResolvedValue({ enabled: true, count: 3 });
});

test("shows whether history is kept and how much", async () => {
  render(<PrivacySettings ephemeral={false} />);
  expect(await screen.findByRole("checkbox", { name: "Remember visited pages" })).toBeChecked();
  expect(screen.getByText("3 pages remembered.")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Privacy" })).toBeInTheDocument();
});

test("history can be switched off and cleared", async () => {
  mocked.setHistoryEnabled.mockResolvedValue({ enabled: false, count: 3 });
  mocked.clearHistory.mockResolvedValue({ enabled: false, count: 0 });
  render(<PrivacySettings ephemeral={false} />);
  await userEvent.click(await screen.findByRole("checkbox", { name: "Remember visited pages" }));
  expect(mocked.setHistoryEnabled).toHaveBeenCalledWith(false);
  expect(await screen.findByRole("checkbox", { name: "Remember visited pages" })).not.toBeChecked();
  await userEvent.click(screen.getByRole("button", { name: "Clear history" }));
  expect(await screen.findByText("0 pages remembered.")).toBeInTheDocument();
});

test("signing out everywhere says when it is done", async () => {
  mocked.clearCookies.mockResolvedValue();
  render(<PrivacySettings ephemeral={false} />);
  await userEvent.click(await screen.findByRole("button", { name: "Sign out of all sites" }));
  expect(mocked.clearCookies).toHaveBeenCalled();
  expect(await screen.findByRole("status")).toHaveTextContent("Signed out of all sites.");
});

test("an ephemeral session is told that nothing is kept", async () => {
  render(<PrivacySettings ephemeral={true} />);
  expect(await screen.findByText(/Nothing from this session is kept/)).toBeInTheDocument();
});

test("a failure is reported", async () => {
  mocked.clearHistory.mockRejectedValue("locked");
  render(<PrivacySettings ephemeral={false} />);
  await userEvent.click(await screen.findByRole("button", { name: "Clear history" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The session is locked.");
});
```

Run: `pnpm test src/browser/PrivacySettings.test.tsx`
Expected: fails: cannot find `./PrivacySettings`.

- [ ] **Step 5: Write the component.** Create `src/browser/PrivacySettings.tsx`:

```tsx
import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi, type HistoryStatus } from "./api";

type Props = { ephemeral: boolean };

export default function PrivacySettings({ ephemeral }: Props) {
  const [status, setStatus] = useState<HistoryStatus | null>(null);
  const [done, setDone] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void browserApi.historyStatus().then((current) => {
      if (!cancelled) setStatus(current);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function run(action: () => Promise<HistoryStatus | void>, message = "") {
    setError("");
    setDone("");
    try {
      const next = await action();
      if (next) setStatus(next);
      setDone(message);
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <section className="privacy-settings">
      <h2>Privacy</h2>
      {ephemeral && (
        <p className="note">Nothing from this session is kept: it is erased when the app locks.</p>
      )}
      {status && (
        <>
          <label className="check">
            <input
              type="checkbox"
              checked={status.enabled}
              onChange={(e) => void run(() => browserApi.setHistoryEnabled(e.target.checked))}
            />
            Remember visited pages
          </label>
          <p>{status.count === 1 ? "1 page remembered." : `${status.count} pages remembered.`}</p>
        </>
      )}
      <div className="row">
        <button type="button" onClick={() => void run(() => browserApi.clearHistory())}>
          Clear history
        </button>
        <button type="button" onClick={() => void run(() => browserApi.clearCookies(), "Signed out of all sites.")}>
          Sign out of all sites
        </button>
      </div>
      <p className="note">Signing out removes every saved login. Open pages stay open until reloaded.</p>
      {done && <p role="status">{done}</p>}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
```

In `src/screens/Browser.tsx`, import it and render
`<PrivacySettings ephemeral={profile.ephemeral} />` directly before `<BlockingSettings />`. In
`src/screens/Browser.test.tsx`, add to the mocked `browserApi`:
`historyStatus: vi.fn().mockResolvedValue({ enabled: true, count: 0 }), setHistoryEnabled: vi.fn(), clearHistory: vi.fn(), clearCookies: vi.fn(),`.

In `src/styles.css` add: `.privacy-settings { max-width: 520px; margin-top: 24px; }`

Run: `pnpm build`
Expected: no type errors.
Run: `pnpm test`
Expected: 58 passed.

- [ ] **Step 6: Commit.**

```powershell
git add -A; git commit -m "Remember visited pages, with a switch, and add privacy settings"
```

---

## Task 7: Bookmarks and the start page

**Files:** modify `src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/commands.rs`,
`src-tauri/src/lib.rs`, `src/browser/api.ts`, `src/browser/Toolbar.tsx`,
`src/browser/Toolbar.test.tsx`, `src/screens/Browser.tsx`, `src/screens/Browser.test.tsx`,
`src/styles.css`; create `src/browser/StartPage.tsx`, `src/browser/StartPage.test.tsx`.

**Interfaces**
- Produces: `browser::{bookmarks, add_bookmark, remove_bookmark}` (each returns the new list),
  commands `bookmarks_list`, `bookmark_add { url, title }`, `bookmark_remove { url }`,
  `browserApi.{bookmarks, addBookmark, removeBookmark}`, type `Bookmark`, Toolbar props
  `bookmarked` and `onToggleBookmark`, `<StartPage bookmarks onOpen onRemove />`.

- [ ] **Step 1: Add the backend.** In `mod.rs`, below `clear_cookies`:

```rust
pub fn bookmarks(app: &AppHandle) -> Result<Vec<places::Bookmark>, AppError> {
    app.state::<AppState>().with_session(|session| Ok(places::bookmarks(session.db())?))
}

pub fn add_bookmark(app: &AppHandle, url: &str, title: &str) -> Result<Vec<places::Bookmark>, AppError> {
    if !places::is_recordable(url) {
        return Err(AppError::InvalidAddress);
    }
    let title = if title.trim().is_empty() { url } else { title.trim() };
    app.state::<AppState>().with_session(|session| {
        places::add_bookmark(session.db(), url, title, unix_now())?;
        Ok(places::bookmarks(session.db())?)
    })
}

pub fn remove_bookmark(app: &AppHandle, url: &str) -> Result<Vec<places::Bookmark>, AppError> {
    app.state::<AppState>().with_session(|session| {
        places::remove_bookmark(session.db(), url)?;
        Ok(places::bookmarks(session.db())?)
    })
}
```

In `commands.rs` (import `crate::browser::places::Bookmark`):

```rust
#[tauri::command]
pub fn bookmarks_list(app: AppHandle) -> CmdResult<Vec<Bookmark>> {
    browser::bookmarks(&app)
}

#[tauri::command]
pub fn bookmark_add(app: AppHandle, url: String, title: String) -> CmdResult<Vec<Bookmark>> {
    browser::add_bookmark(&app, &url, &title)
}

#[tauri::command]
pub fn bookmark_remove(app: AppHandle, url: String) -> CmdResult<Vec<Bookmark>> {
    browser::remove_bookmark(&app, &url)
}
```

Register the three in `generate_handler!` in `lib.rs`.

Add to the self-test, in the profile part directly after the `history cleared` check:

```rust
    let marks = browser::add_bookmark(&app, &format!("{base}/two"), "Two").map(|all| all.len());
    report.check("a bookmark is added", matches!(marks, Ok(1)), format!("{marks:?}"));
    report.check("only web pages can be bookmarked", browser::add_bookmark(&app, "about:blank", "x").is_err(), "");
```

and, to show that it survives a lock, directly after the `lockwatch::lock_app(&app, false);`
line that follows the `a restored HttpOnly cookie is still hidden from scripts` check:

```rust
    report.check("profile unlocks a third time", state.unlock(passcode).is_ok(), "");
    let kept = browser::bookmarks(&app).unwrap_or_default();
    report.check("bookmarks survive a lock", kept.len() == 1 && kept[0].title == "Two", format!("{kept:?}"));
    lockwatch::lock_app(&app, false);
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test command.
Expected: `RESULT PASS`.

- [ ] **Step 2: Write the failing frontend tests.** In `src/browser/api.ts` add:

```ts
export type Bookmark = { url: string; title: string };
```

and to `browserApi`:

```ts
  bookmarks: () => invoke<Bookmark[]>("bookmarks_list"),
  addBookmark: (url: string, title: string) => invoke<Bookmark[]>("bookmark_add", { url, title }),
  removeBookmark: (url: string) => invoke<Bookmark[]>("bookmark_remove", { url }),
```

Create `src/browser/StartPage.test.tsx`:

```tsx
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import StartPage from "./StartPage";

const bookmarks = [
  { url: "https://www.example.com/a", title: "Example A" },
  { url: "https://other.example/", title: "Other" },
];

test("without bookmarks there is only the hint", () => {
  render(<StartPage bookmarks={[]} onOpen={() => {}} onRemove={() => {}} />);
  expect(screen.getByText("Type an address or a search above.")).toBeInTheDocument();
  expect(screen.queryByRole("list", { name: "Bookmarks" })).not.toBeInTheDocument();
});

test("bookmarks are listed with their title and host, and open on click", async () => {
  const onOpen = vi.fn();
  render(<StartPage bookmarks={bookmarks} onOpen={onOpen} onRemove={() => {}} />);
  expect(screen.getByRole("list", { name: "Bookmarks" })).toBeInTheDocument();
  const first = screen.getByRole("button", { name: "Example A, www.example.com" });
  await userEvent.click(first);
  expect(onOpen).toHaveBeenCalledWith("https://www.example.com/a");
});

test("each bookmark can be removed", async () => {
  const onRemove = vi.fn();
  render(<StartPage bookmarks={bookmarks} onOpen={() => {}} onRemove={onRemove} />);
  await userEvent.click(screen.getByRole("button", { name: "Remove bookmark Other" }));
  expect(onRemove).toHaveBeenCalledWith("https://other.example/");
});
```

In `src/browser/Toolbar.test.tsx`, change `renderToolbar` to pass the two new props and expose
the callback:

```tsx
function renderToolbar(tab: TabInfo | null = base, sitesOff: string[] = [], bookmarked = false) {
  const addressRef = createRef<HTMLInputElement>();
  const onToggleBookmark = vi.fn();
  const view = render(
    <Toolbar
      tab={tab}
      addressRef={addressRef}
      sitesOff={sitesOff}
      bookmarked={bookmarked}
      onToggleBookmark={onToggleBookmark}
    />,
  );
  return { addressRef, onToggleBookmark, ...view };
}
```

give the existing `rerender(<Toolbar … />)` calls `bookmarked={false} onToggleBookmark={() => {}}`,
and add:

```tsx
test("the bookmark button says what it will do and reports the click", async () => {
  const { onToggleBookmark } = renderToolbar();
  const button = screen.getByRole("button", { name: "Bookmark this page" });
  expect(button).toHaveAttribute("aria-pressed", "false");
  await userEvent.click(button);
  expect(onToggleBookmark).toHaveBeenCalledTimes(1);
});

test("a bookmarked page offers to remove the bookmark; a blank tab cannot be bookmarked", () => {
  const { unmount } = renderToolbar(base, [], true);
  expect(screen.getByRole("button", { name: "Remove bookmark" })).toHaveAttribute("aria-pressed", "true");
  unmount();
  renderToolbar({ ...base, url: "", site: "" });
  expect(screen.getByRole("button", { name: "Bookmark this page" })).toBeDisabled();
});
```

In `src/screens/Browser.test.tsx`, add to the mocked `browserApi`:
`bookmarks: vi.fn().mockResolvedValue([]), addBookmark: vi.fn(), removeBookmark: vi.fn(),` and add:

```tsx
test("the bookmark button adds the page, and the start page lists and opens bookmarks", async () => {
  const saved = [{ url: "https://example.com/", title: "Example" }];
  mockedBrowser.restore.mockResolvedValue(oneTab);
  mockedBrowser.bookmarks.mockResolvedValue([]);
  mockedBrowser.addBookmark.mockResolvedValue(saved);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  await userEvent.click(await screen.findByRole("button", { name: "Bookmark this page" }));
  expect(mockedBrowser.addBookmark).toHaveBeenCalledWith("https://example.com/", "Example");
  expect(await screen.findByRole("button", { name: "Remove bookmark" })).toBeInTheDocument();
  // A blank tab shows the bookmark on the start page.
  act(() => tabsHandler?.(blankTab));
  await userEvent.click(await screen.findByRole("button", { name: "Example, example.com" }));
  expect(mockedBrowser.navigate).toHaveBeenCalledWith(blankTab.active, "https://example.com/");
});
```

Run: `pnpm test`
Expected: the six new tests fail (three of them because `./StartPage` does not exist).

- [ ] **Step 3: Implement.** Create `src/browser/StartPage.tsx`:

```tsx
import type { Bookmark } from "./api";

type Props = {
  bookmarks: Bookmark[];
  onOpen: (url: string) => void;
  onRemove: (url: string) => void;
};

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

export default function StartPage({ bookmarks, onOpen, onRemove }: Props) {
  return (
    <div className="start-page">
      <p>Type an address or a search above.</p>
      {bookmarks.length > 0 && (
        <ul className="bookmark-grid" aria-label="Bookmarks">
          {bookmarks.map((bookmark) => {
            const host = hostOf(bookmark.url);
            return (
              <li key={bookmark.url} className="bookmark">
                <button
                  type="button"
                  className="bookmark-open"
                  aria-label={`${bookmark.title}, ${host}`}
                  title={bookmark.url}
                  onClick={() => onOpen(bookmark.url)}
                >
                  <span aria-hidden="true" className="bookmark-letter">
                    {(bookmark.title || host).slice(0, 1).toUpperCase()}
                  </span>
                  <span aria-hidden="true" className="bookmark-title">
                    {bookmark.title}
                  </span>
                  <span aria-hidden="true" className="bookmark-host">
                    {host}
                  </span>
                </button>
                <button
                  type="button"
                  className="bookmark-remove"
                  aria-label={`Remove bookmark ${bookmark.title}`}
                  onClick={() => onRemove(bookmark.url)}
                >
                  <span aria-hidden="true">×</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
```

In `src/browser/Toolbar.tsx`, add `bookmarked: boolean;` and `onToggleBookmark: () => void;` to
`Props` and the parameter list, and add directly before the blocking `<button>`:

```tsx
      <button
        type="button"
        aria-label={bookmarked ? "Remove bookmark" : "Bookmark this page"}
        aria-pressed={bookmarked}
        disabled={!tab || tab.url === ""}
        onClick={onToggleBookmark}
      >
        <span aria-hidden="true">{bookmarked ? "★" : "☆"}</span>
      </button>
```

In `src/screens/Browser.tsx`:

Import `StartPage` and the `Bookmark` type. Add state and loading next to the other state:

```tsx
  const [bookmarks, setBookmarks] = useState<Bookmark[]>([]);
```

```tsx
  useEffect(() => {
    let cancelled = false;
    void browserApi.bookmarks().then((all) => {
      if (!cancelled) setBookmarks(all);
    });
    return () => {
      cancelled = true;
    };
  }, []);
```

Add below `const activeTab = …`:

```tsx
  const bookmarked = activeTab !== null && bookmarks.some((bookmark) => bookmark.url === activeTab.url);

  async function toggleBookmark() {
    if (!activeTab || activeTab.url === "") return;
    setBookmarks(
      bookmarked
        ? await browserApi.removeBookmark(activeTab.url)
        : await browserApi.addBookmark(activeTab.url, activeTab.title),
    );
  }
```

Pass `bookmarked={bookmarked} onToggleBookmark={() => void toggleBookmark()}` to `<Toolbar>`,
and replace

```tsx
          {view === "page" && activeTab?.url === "" && (
            <p className="start-page">Type an address or a search above.</p>
          )}
```

with

```tsx
          {view === "page" && activeTab && activeTab.url === "" && (
            <StartPage
              bookmarks={bookmarks}
              onOpen={(url) => void browserApi.navigate(activeTab.id, url)}
              onRemove={(url) => void browserApi.removeBookmark(url).then(setBookmarks)}
            />
          )}
```

In `src/styles.css`, replace the `.start-page` rule with:

```css
.start-page { color: #a8aebb; text-align: center; margin-top: 12vh; padding: 0 24px; }
.bookmark-grid {
  list-style: none; margin: 32px auto 0; padding: 0; max-width: 760px;
  display: grid; grid-template-columns: repeat(auto-fill, minmax(140px, 1fr)); gap: 12px;
}
.bookmark { position: relative; }
.bookmark-open {
  width: 100%; margin: 0; padding: 16px 8px 12px; display: flex; flex-direction: column;
  align-items: center; gap: 6px; color: inherit;
}
.bookmark-letter {
  width: 40px; height: 40px; border-radius: 10px; background: #2f3542; color: #e6e8ee;
  display: flex; align-items: center; justify-content: center; font-size: 18px;
}
.bookmark-title, .bookmark-host { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.bookmark-title { color: #e6e8ee; }
.bookmark-host { font-size: 12px; }
.bookmark-remove {
  position: absolute; top: 4px; right: 4px; margin: 0; padding: 2px 8px;
  border: none; background: transparent; color: #a8aebb;
}
.bookmark-remove:hover, .bookmark-remove:focus-visible { color: #ff8787; }
```

Run: `pnpm build`
Expected: no type errors.
Run: `pnpm test`
Expected: 64 passed.

- [ ] **Step 4: Commit.**

```powershell
git add -A; git commit -m "Add bookmarks, a bookmark button and a start page"
```

---

## Task 8: Address suggestions

**Files:** modify `src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/commands.rs`,
`src-tauri/src/lib.rs`, `src/browser/api.ts`, `src/browser/Toolbar.tsx`,
`src/browser/Toolbar.test.tsx`, `src/screens/Browser.test.tsx`, `src/styles.css`.

**Interfaces**
- Produces: `browser::suggest(app, text) -> Result<Vec<places::Suggestion>, AppError>`, command
  `browser_suggest { text }`, `browserApi.suggest(text)`, type `Suggestion`.

The list sits in the normal flow under the toolbar, so the page area shrinks and the native tab
moves down (the page area already reports its size on every change). It never floats over the
page, which a list drawn by the app could not do above a native tab anyway.

- [ ] **Step 1: Add the backend.** In `mod.rs`, below `remove_bookmark`:

```rust
/// How many suggestions the address bar shows.
pub const MAX_SUGGESTIONS: usize = 6;

pub fn suggest(app: &AppHandle, text: &str) -> Result<Vec<places::Suggestion>, AppError> {
    app.state::<AppState>().with_session(|session| Ok(places::suggest(session.db(), text, MAX_SUGGESTIONS)?))
}
```

In `commands.rs` (import `Suggestion` next to `Bookmark`):

```rust
#[tauri::command]
pub fn browser_suggest(app: AppHandle, text: String) -> CmdResult<Vec<Suggestion>> {
    browser::suggest(&app, &text)
}
```

Register it in `generate_handler!` in `lib.rs`.

Run: `cargo build --manifest-path src-tauri/Cargo.toml`
Expected: builds.

- [ ] **Step 2: Write the failing tests.** In `src/browser/api.ts` add:

```ts
export type Suggestion = { url: string; title: string; bookmark: boolean };
```

and to `browserApi`:

```ts
  suggest: (text: string) => invoke<Suggestion[]>("browser_suggest", { text }),
```

In `src/browser/Toolbar.test.tsx`: add `suggest: vi.fn(),` to the mocked `browserApi`, add
`mocked.suggest.mockResolvedValue([]);` to `beforeEach`, and add:

```tsx
const found = [
  { url: "https://cats.example/", title: "Cats", bookmark: true },
  { url: "https://example.org/cats", title: "More cats", bookmark: false },
];

test("typing lists suggestions under the address bar", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  expect(address).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(address);
  await userEvent.keyboard("cat");
  expect(mocked.suggest).toHaveBeenLastCalledWith("cat");
  const options = await screen.findAllByRole("option");
  expect(options.map((option) => option.textContent)).toEqual([
    "Cats — https://cats.example/ (bookmark)",
    "More cats — https://example.org/cats",
  ]);
  expect(address).toHaveAttribute("aria-expanded", "true");
  expect(address).toHaveAttribute("aria-controls", screen.getByRole("listbox").id);
});

test("arrow keys choose a suggestion and Enter opens it", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  await userEvent.click(address);
  await userEvent.keyboard("cat");
  await screen.findAllByRole("option");
  await userEvent.keyboard("{ArrowDown}{ArrowDown}");
  const options = screen.getAllByRole("option");
  expect(options[1]).toHaveAttribute("aria-selected", "true");
  expect(address).toHaveAttribute("aria-activedescendant", options[1].id);
  await userEvent.keyboard("{ArrowUp}{Enter}");
  expect(mocked.navigate).toHaveBeenCalledWith(7, "https://cats.example/");
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
});

test("Enter without a chosen suggestion loads what was typed; clicking one opens it", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  await userEvent.click(address);
  await userEvent.keyboard("cat{Enter}");
  expect(mocked.navigate).toHaveBeenCalledWith(7, "cat");
  await userEvent.click(address);
  await userEvent.keyboard("s");
  await userEvent.click((await screen.findAllByRole("option"))[1]);
  expect(mocked.navigate).toHaveBeenLastCalledWith(7, "https://example.org/cats");
});

test("Escape and leaving the field close the list", async () => {
  mocked.suggest.mockResolvedValue(found);
  renderToolbar();
  const address = screen.getByRole("combobox", { name: "Address or search" });
  await userEvent.click(address);
  await userEvent.keyboard("cat");
  await screen.findAllByRole("option");
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  await userEvent.click(address);
  await userEvent.keyboard("c");
  await screen.findAllByRole("option");
  await userEvent.tab();
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
});
```

Existing tests in this file and in `Browser.test.tsx` find the field with
`getByLabelText("Address or search")`; that keeps working. In `src/screens/Browser.test.tsx`,
add `suggest: vi.fn().mockResolvedValue([]),` to the mocked `browserApi`.

Run: `pnpm test src/browser/Toolbar.test.tsx`
Expected: the four new tests fail (no element with role `combobox`).

- [ ] **Step 3: Implement.** Replace `src/browser/Toolbar.tsx` with:

```tsx
import { useId, useRef, useState, type FormEvent, type KeyboardEvent, type RefObject } from "react";
import { errorMessage } from "../api";
import { browserApi, type Suggestion, type TabInfo } from "./api";

type Props = {
  tab: TabInfo | null;
  addressRef: RefObject<HTMLInputElement | null>;
  sitesOff: string[];
  bookmarked: boolean;
  onToggleBookmark: () => void;
};

export default function Toolbar({ tab, addressRef, sitesOff, bookmarked, onToggleBookmark }: Props) {
  // While the field has focus it shows what the user is typing; otherwise the tab's address.
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [suggestions, setSuggestions] = useState<Suggestion[]>([]);
  // Index of the suggestion chosen with the arrow keys, or -1 for what was typed.
  const [chosen, setChosen] = useState(-1);
  // Answers can arrive out of order; only the answer to the latest question is shown.
  const asked = useRef(0);
  const listId = useId();
  const value = draft ?? tab?.url ?? "";

  function closeSuggestions() {
    asked.current += 1;
    setSuggestions([]);
    setChosen(-1);
  }

  function ask(text: string) {
    const question = ++asked.current;
    setChosen(-1);
    if (text.trim() === "") {
      setSuggestions([]);
      return;
    }
    void browserApi
      .suggest(text)
      .then((found) => {
        if (asked.current === question) setSuggestions(found);
      })
      .catch(() => {
        if (asked.current === question) setSuggestions([]);
      });
  }

  async function go(input: string) {
    if (!tab) return;
    setError("");
    closeSuggestions();
    try {
      await browserApi.navigate(tab.id, input);
      setDraft(null);
      addressRef.current?.blur();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void go(chosen >= 0 && suggestions[chosen] ? suggestions[chosen].url : value);
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      if (suggestions.length > 0) {
        closeSuggestions();
        return;
      }
      setDraft(null);
      setError("");
      event.currentTarget.blur();
    } else if (event.key === "ArrowDown" && suggestions.length > 0) {
      event.preventDefault();
      setChosen((index) => (index + 1 >= suggestions.length ? -1 : index + 1));
    } else if (event.key === "ArrowUp" && suggestions.length > 0) {
      event.preventDefault();
      setChosen((index) => (index < 0 ? suggestions.length - 1 : index - 1));
    }
  }

  const site = tab?.site ?? "";
  const blockingOff = site !== "" && sitesOff.includes(site);
  const blockingLabel =
    site === ""
      ? "Blocking"
      : blockingOff
        ? `Blocking is off for ${site}`
        : `Blocking is on for ${site}, ${tab?.blocked ?? 0} blocked`;
  const open = suggestions.length > 0;

  return (
    <>
      <form className="toolbar" onSubmit={submit}>
        <button
          type="button"
          aria-label="Back"
          disabled={!tab?.can_go_back}
          onClick={() => tab && void browserApi.back(tab.id)}
        >
          <span aria-hidden="true">←</span>
        </button>
        <button
          type="button"
          aria-label="Forward"
          disabled={!tab?.can_go_forward}
          onClick={() => tab && void browserApi.forward(tab.id)}
        >
          <span aria-hidden="true">→</span>
        </button>
        {tab?.loading ? (
          <button type="button" aria-label="Stop" onClick={() => void browserApi.stop(tab.id)}>
            <span aria-hidden="true">✕</span>
          </button>
        ) : (
          <button
            type="button"
            aria-label="Reload"
            disabled={!tab || tab.url === ""}
            onClick={() => tab && void browserApi.reload(tab.id)}
          >
            <span aria-hidden="true">⟳</span>
          </button>
        )}
        <input
          ref={addressRef}
          type="text"
          className="address"
          role="combobox"
          aria-label="Address or search"
          aria-autocomplete="list"
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          aria-activedescendant={open && chosen >= 0 ? `${listId}-${chosen}` : undefined}
          placeholder="Search or enter address"
          autoComplete="off"
          spellCheck={false}
          disabled={!tab}
          value={value}
          onFocus={(e) => {
            setDraft(tab?.url ?? "");
            e.currentTarget.select();
          }}
          onBlur={() => {
            setDraft(null);
            closeSuggestions();
          }}
          onChange={(e) => {
            setDraft(e.target.value);
            ask(e.target.value);
          }}
          onKeyDown={onKeyDown}
        />
        <button
          type="button"
          aria-label={bookmarked ? "Remove bookmark" : "Bookmark this page"}
          aria-pressed={bookmarked}
          disabled={!tab || tab.url === ""}
          onClick={onToggleBookmark}
        >
          <span aria-hidden="true">{bookmarked ? "★" : "☆"}</span>
        </button>
        <button
          type="button"
          className={blockingOff ? "blocking off" : "blocking"}
          aria-label={blockingLabel}
          aria-pressed={site === "" ? undefined : !blockingOff}
          title={blockingLabel}
          disabled={!tab || site === ""}
          onClick={() => tab && void browserApi.setSiteBlocking(tab.id, blockingOff)}
        >
          <span aria-hidden="true">{blockingOff ? "Off" : `Blocked ${tab?.blocked ?? 0}`}</span>
        </button>
        {error && (
          <span className="toolbar-error" role="alert">
            {error}
          </span>
        )}
      </form>
      {open && (
        <ul id={listId} className="suggestions" role="listbox" aria-label="Suggestions">
          {suggestions.map((suggestion, index) => (
            <li
              key={suggestion.url}
              id={`${listId}-${index}`}
              role="option"
              aria-selected={index === chosen}
              className={index === chosen ? "suggestion chosen" : "suggestion"}
              // Keep the focus in the address bar: losing it would close the list before the click.
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => void go(suggestion.url)}
            >
              {suggestion.title || suggestion.url} — {suggestion.url}
              {suggestion.bookmark ? " (bookmark)" : ""}
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
```

Before replacing, compare with the file as it is: if plan 2b's execution left anything in
`Toolbar.tsx` that is not in the version above (it should not have), keep it.

In `src/styles.css` add:

```css
.suggestions { list-style: none; margin: 0; padding: 4px 8px 8px; border-bottom: 1px solid #2a2e37; }
.suggestion { padding: 6px 10px; border-radius: 6px; cursor: default; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.suggestion:hover { background: #2a2e37; }
.suggestion.chosen { background: #2f3542; outline: 2px solid #5c7cfa; outline-offset: -2px; }
```

Run: `pnpm build`
Expected: no type errors.
Run: `pnpm test`
Expected: 68 passed.

- [ ] **Step 4: Check the page moving down by hand.** Run `pnpm tauri dev`, unlock a profile,
  visit two or three sites, then type a few letters of one of them in the address bar.
Expected: the list appears under the toolbar and the page moves down by the list's height
without a gap or overlap; choosing an entry (keyboard and mouse) loads it and the page moves
back up; clicking into the page closes the list.

- [ ] **Step 5: Commit.**

```powershell
git add -A; git commit -m "Suggest bookmarks and visited pages in the address bar"
```

---

## Task 9: Verify on the release build

**Files:** create `docs/verification/2026-12-03-persistence.md`.

- [ ] **Step 1: Run every automated check and record the counts.**

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
```
```powershell
pnpm build
```
```powershell
pnpm test
```

Then the self-test command. Expected: all pass, `RESULT PASS`. Run the self-test three times in
a row: the profile part must pass each time (the vault is emptied at each start).

- [ ] **Step 2: Build the release and use a real profile.**

```powershell
pnpm tauri build
```

Start `src-tauri\target\release\slate.exe`, create a profile, and record for each:

1. Log in to a site, open three tabs, bookmark one page, lock with the Lock button, unlock:
   the three tabs are listed, only the active one loads until the others are clicked, the site
   is still logged in, the bookmark is on the start page of a new tab.
2. The same, ending the session by closing the window with the X, then starting the app again.
3. The same, ending the session with the panic key within a few seconds of logging in: tabs are
   back; whether the login survived depends on the last 30-second save. Record what happened.
4. Wait for the idle lock (or set it to one minute): same result as the Lock button.
5. End the process from Task Manager one minute after logging in, start again, unlock: tabs and
   login from the last 30-second save are back.
6. Type part of a visited site's name: suggestions appear, the page moves down, keyboard and
   mouse both open an entry.
7. Settings → Privacy: switch history off, visit a new site, confirm it is not suggested;
   "Clear history" empties the suggestions that are not bookmarks; "Sign out of all sites"
   followed by a reload shows the site logged out, and it stays logged out after lock and unlock.
8. An ephemeral session right after: no tabs restored, no suggestions from the profile, the
   site is logged out, the start page shows no bookmarks.
9. A second profile with a different passcode: none of the first profile's tabs, logins,
   bookmarks or history.
10. With the app locked, search the data folder for the name of the site you logged in to and
    for the title of the bookmarked page:

```powershell
Get-ChildItem "$env:LOCALAPPDATA\app.slate.desktop" -Recurse -File | Select-String -Pattern "<site name>", "<bookmark title>" -List | Select-Object Path
```

    Expected: no output, apart from the public filter lists if the site happens to be on them.
11. Memory at the launch screen and with one tab, compared with plan 2b's 401 MB and 1,359 MB.

- [ ] **Step 3: Write the verification document** in the form of
  `docs/verification/2026-12-03-blocking-hardening.md`: counts, self-test log, the eleven
  observations, deviations with their reasons, what was not verified, and the known gaps:
  logins that a site keeps in local storage or IndexedDB instead of cookies are not remembered;
  the panic key and a crash can lose up to 30 seconds of cookie changes; there is no page that
  lists the history; restored tabs come back at their address, not with their back/forward
  history or scroll position.

- [ ] **Step 4: Commit.**

```powershell
git add -A; git commit -m "Record persistence verification results"
```

---

## Self-review

- **Coverage of the 2c outline and of what the user asked a profile to remember:** site logins
  (Tasks 3, 4), open tabs (5), bookmarks with a start-page grid (2, 7), history with an off
  switch and clear (2, 6), address suggestions that push the page down (2, 8). Cookie snapshots
  every 30 seconds and on normal lock, restored before the first tab loads (4).
- **Cross-profile safety:** every write of gathered data (`save_cookies`, the tab list,
  `record_visit`, `retitle_visit`, `clear_cookies`) goes through `with_session_of`; every copy
  into `Browser` (`load_session_data`, `restore_session`, `set_history_enabled`) happens inside
  `with_session`; `shutdown` clears `stored_cookies`, `cookie_print`, `restored`, `history_on`.
- **Main-thread rule:** `read_cookies` is reached only from `save_session`, which skips cookies
  on the main thread. Its callers: the lock watcher (worker), `lock_app` from the async `lock`
  command, the lock watcher, the minimise and close handlers (now on worker threads) and the
  self-test thread; `close_tab` from the async `browser_close` and from the `Ctrl+W` thread. The
  panic key passes `with_cookies = false`.
- **Page creation from commands:** `wake` can create a page, and is reached from
  `browser_restore`, `browser_activate`, `browser_cycle` and `browser_close`, all async now.
- **Names agree across tasks:** `with_session_of`, `unix_now`, `is_main_thread`, `save_session`
  (4) used in 5 and 6; `cookies_seen`, `passcode`, `second`, `visits` in the self-test are
  defined before use in task order.
- **Frontend test counts:** 54 → 53 (Task 5) → 58 (6) → 64 (7) → 68 (8).
- **Uncertain points are fenced:** `GetCookies("")` returning everything and the timing of
  `AddOrUpdateCookie` each have a check and a stated fallback or stop in Task 4.

## Open questions for the user

1. **Logins kept outside cookies are not remembered.** Some sites store their login token in
   local storage or IndexedDB. Tabs stay InPrivate, so that storage is gone on every lock, and
   such sites will ask you to log in again. Remembering it would need script injected into
   pages or a persistent WebView2 profile on disk; both were ruled out so far.
2. **The panic key does not wait for cookies.** It saves the tab list and locks at once, so a
   login made in the last 30 seconds before a panic lock can be lost. The alternative is a
   panic key that hides the window instantly but keeps the session open for up to a second
   while cookies are written.
3. **There is no history page.** History shows up as suggestions and can be switched off or
   cleared, but cannot be browsed or deleted entry by entry. Say if you want that list.
4. **The search engine setting is still not here.** Plan 2a said it would arrive with 2c; this
   plan was already large, so DuckDuckGo stays fixed. It is a small plan of its own, or can ride
   with 2d.
5. **Closing the window now locks first**, which is what saves logins and tabs on exit. The
   window disappears at once; the process ends a moment later.

## Handoff

Execute with the `executing-plans` skill, one task at a time, on branch `persistence` created
from `main`. Tasks 1 to 3 change nothing a user can see; Tasks 4 to 8 each add one
remembered thing and end with a passing self-test or component suite.
