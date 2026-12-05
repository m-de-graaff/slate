//! The stored scripts block: the scripts the profile keeps for its videos and pages, in their present tables.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.stored`); every call needs ``stored-scripts``.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use slate_core::extensions::{Installed, Permission};
use slate_core::{kept, scripts};
use tauri::{AppHandle, Manager};

use crate::error::AppError;
use crate::state::AppState;

/// Answers `method` (one of `stored.*`) for extension `ext`.
pub fn call(app: &AppHandle, ext: &Installed, method: &str, args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::StoredScripts) {
        return Err(AppError::NotAllowed);
    }
    // Asked for before the session is: only `stored.save` needs it, and it is cheap.
    let downloads = app.path().download_dir().ok();
    app.state::<AppState>().with_session(|session| {
        let here = Here { now: crate::browser::unix_now(), private: session.is_ephemeral(), downloads: downloads.as_deref() };
        answer(session.db(), method, args, &here)
    })
}

/// What a call needs to know besides the database.
struct Here<'a> {
    /// The time a script kept by this call is said to be added at.
    now: i64,
    /// The session keeps nothing: what would outlast it is refused, as the app's own keeping
    /// and exporting of scripts is.
    private: bool,
    /// The user's downloads folder, where `stored.save` writes.
    downloads: Option<&'a Path>,
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, AppError> {
    args.get(name).and_then(Value::as_str).ok_or(AppError::NotAllowed)
}

fn number(args: &Value, name: &str) -> Result<i64, AppError> {
    args.get(name).and_then(Value::as_i64).ok_or(AppError::NotAllowed)
}

/// A script's name as it is stored: what the app's own attaching keeps of one.
fn shown(name: &str) -> String {
    name.trim().chars().take(200).collect()
}

/// Answers `method` over the profile's database.
fn answer(conn: &Connection, method: &str, args: &Value, here: &Here) -> Result<Value, AppError> {
    // Refused before anything else is looked at, as the app's own keeping and exporting are.
    if here.private && matches!(method, "stored.keep" | "stored.save") {
        return Err(AppError::Ephemeral);
    }
    let stored = |found: Option<(String, String)>| json!(found.map(|(name, text)| json!({ "name": name, "text": text })));
    Ok(match method {
        "stored.forVideo" => stored(video_text(conn, number(args, "video")?)?),
        "stored.attachToVideo" => json!(scripts::attach(conn, number(args, "video")?, &shown(text(args, "name")?), text(args, "text")?)?.is_some()),
        "stored.detachFromVideo" => {
            scripts::detach(conn, number(args, "video")?)?;
            Value::Null
        }
        // The core functions put the page through `scripts::page_key` themselves.
        "stored.forPage" => stored(scripts::page_text(conn, text(args, "page")?)?),
        "stored.attachToPage" => json!(scripts::attach_page(conn, text(args, "page")?, &shown(text(args, "name")?), text(args, "text")?)?.is_some()),
        "stored.detachFromPage" => {
            scripts::detach_page(conn, text(args, "page")?)?;
            Value::Null
        }
        "stored.attached" => json!(scripts::list(conn)?),
        "stored.kept" => json!(kept::list(conn)?),
        "stored.keep" => {
            let page = args.get("page").and_then(Value::as_str).map(scripts::page_key);
            json!(kept::keep(conn, &shown(text(args, "name")?), page.as_deref(), text(args, "text")?, here.now)?)
        }
        "stored.keptText" => stored(kept::text(conn, number(args, "id")?)?),
        "stored.forget" => {
            kept::delete(conn, number(args, "id")?)?;
            Value::Null
        }
        "stored.save" => {
            let (name, script) = (text(args, "name")?, text(args, "text")?);
            // Only a script is written: the block is no way to put any file an extension likes on the disk.
            if scripts::parse(script).is_none() {
                return Err(AppError::NotAllowed);
            }
            let folder = here.downloads.ok_or_else(|| AppError::Internal("no downloads folder".to_string()))?;
            json!(save(folder, name, script)?)
        }
        // What device sync stored when it was built in, for an extension to take over once. Settings
        // are an object; anything else there is nothing to take over.
        "stored.formerSettings" => {
            let stored = slate_core::db::get_meta(conn, "haptics")?;
            stored.and_then(|text| serde_json::from_str::<Value>(&text).ok()).filter(Value::is_object).unwrap_or(Value::Null)
        }
        _ => return Err(AppError::NotAllowed),
    })
}

/// The name and text of the script attached to `video`, as it was stored. The core module
/// only gives it parsed, and an extension plays it from the text.
fn video_text(conn: &Connection, video: i64) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row("SELECT name, script FROM video_scripts WHERE video = ?1", [video], |r| Ok((r.get(0)?, r.get(1)?))).optional()
}

/// A file name made of `name` that Windows accepts, ending in `.funscript`. No part of it
/// names a folder, so the file lands where it is put.
fn file_name(name: &str) -> String {
    let stem = name.trim().strip_suffix(".funscript").unwrap_or(name.trim());
    let clean: String = stem.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).take(120).collect();
    let clean = clean.trim_matches([' ', '.']);
    format!("{}.funscript", if clean.is_empty() { "script" } else { clean })
}

/// Writes a script into `folder` (the user's downloads), next to any file of the same name
/// rather than over it. The file name it got.
fn save(folder: &Path, name: &str, text: &str) -> Result<String, AppError> {
    let wanted = file_name(name);
    let stem = wanted.trim_end_matches(".funscript").to_string();
    let mut got = wanted;
    let mut n = 1;
    loop {
        // Made only if it is not there: a file that appears meanwhile is not written over either.
        match OpenOptions::new().write(true).create_new(true).open(folder.join(&got)) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                return Ok(got);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 10_000 => {
                n += 1;
                got = format!("{stem} ({n}).funscript");
            }
            Err(e) => return Err(AppError::Internal(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"{"actions":[{"at":0,"pos":0},{"at":1000,"pos":100},{"at":2000,"pos":0}]}"#;
    const OTHER: &str = r#"{"actions":[{"at":0,"pos":50}]}"#;

    fn profile() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        slate_core::db::init(&conn).unwrap();
        scripts::init(&conn).unwrap();
        kept::init(&conn).unwrap();
        conn
    }

    fn ask(conn: &Connection, method: &str, args: Value) -> Value {
        answer(conn, method, &args, &Here { now: 100, private: false, downloads: None }).unwrap()
    }

    #[test]
    fn a_videos_script_is_attached_read_back_as_text_replaced_and_detached() {
        let conn = profile();
        assert_eq!(ask(&conn, "stored.forVideo", json!({ "video": 7 })), Value::Null);
        assert_eq!(ask(&conn, "stored.attachToVideo", json!({ "video": 7, "name": "bad.funscript", "text": "nope" })), json!(false), "not a script");
        assert_eq!(ask(&conn, "stored.attachToVideo", json!({ "video": 7, "name": " a.funscript ", "text": SCRIPT })), json!(true));
        assert_eq!(ask(&conn, "stored.forVideo", json!({ "video": 7 })), json!({ "name": "a.funscript", "text": SCRIPT }), "the text as it was given");
        assert_eq!(ask(&conn, "stored.attached", json!({})), json!([{ "video": 7, "name": "a.funscript", "actions": 3, "duration_ms": 2000 }]));
        ask(&conn, "stored.attachToVideo", json!({ "video": 7, "name": "b.funscript", "text": OTHER }));
        assert_eq!(ask(&conn, "stored.forVideo", json!({ "video": 7 }))["name"], "b.funscript");
        assert_eq!(ask(&conn, "stored.forVideo", json!({ "video": 8 })), Value::Null, "another video");
        assert_eq!(ask(&conn, "stored.detachFromVideo", json!({ "video": 7 })), Value::Null);
        assert_eq!(ask(&conn, "stored.forVideo", json!({ "video": 7 })), Value::Null);
        assert_eq!(ask(&conn, "stored.attached", json!({})), json!([]));
    }

    #[test]
    fn a_pages_script_is_kept_under_its_address_without_the_fragment() {
        let conn = profile();
        assert_eq!(ask(&conn, "stored.attachToPage", json!({ "page": "https://v.example/watch?v=1", "name": "x", "text": "nope" })), json!(false));
        assert_eq!(ask(&conn, "stored.attachToPage", json!({ "page": "https://v.example/watch?v=1#t=30", "name": "a.funscript", "text": SCRIPT })), json!(true));
        assert_eq!(ask(&conn, "stored.forPage", json!({ "page": "https://v.example/watch?v=1#comments" })), json!({ "name": "a.funscript", "text": SCRIPT }));
        assert_eq!(ask(&conn, "stored.forPage", json!({ "page": "https://v.example/watch?v=2" })), Value::Null, "another video");
        ask(&conn, "stored.detachFromPage", json!({ "page": "https://v.example/watch?v=1#t=99" }));
        assert_eq!(ask(&conn, "stored.forPage", json!({ "page": "https://v.example/watch?v=1" })), Value::Null);
    }

    #[test]
    fn scripts_are_kept_once_listed_read_back_and_forgotten() {
        let conn = profile();
        let kept = ask(&conn, "stored.keep", json!({ "name": "Scene.funscript", "page": "https://example.com/v/1#t=5", "text": SCRIPT }));
        assert_eq!(kept, json!({ "id": kept["id"], "name": "Scene.funscript", "page": "https://example.com/v/1", "actions": 3, "duration_ms": 2000, "added_at": 100 }));
        let again = ask(&conn, "stored.keep", json!({ "name": "Other name.funscript", "page": null, "text": SCRIPT }));
        assert_eq!(again["id"], kept["id"], "the same script is kept once");
        let loose = ask(&conn, "stored.keep", json!({ "name": "Loose.funscript", "page": null, "text": OTHER }));
        assert_eq!(loose["page"], Value::Null);
        assert_eq!(ask(&conn, "stored.keep", json!({ "name": "x.funscript", "page": null, "text": "not a script" })), Value::Null);
        assert_eq!(ask(&conn, "stored.kept", json!({})).as_array().unwrap().len(), 2);
        assert_eq!(ask(&conn, "stored.keptText", json!({ "id": kept["id"] })), json!({ "name": "Scene.funscript", "text": SCRIPT }));
        assert_eq!(ask(&conn, "stored.forget", json!({ "id": kept["id"] })), Value::Null);
        assert_eq!(ask(&conn, "stored.keptText", json!({ "id": kept["id"] })), Value::Null);
        assert_eq!(ask(&conn, "stored.kept", json!({})), json!([loose]));
    }

    #[test]
    fn a_call_that_is_not_one_of_the_blocks_or_lacks_what_it_needs_is_refused() {
        let conn = profile();
        for (method, args) in [
            ("stored.forVideo", json!({})),
            ("stored.forVideo", json!({ "video": "7" })),
            ("stored.attachToVideo", json!({ "video": 7, "name": "a" })),
            ("stored.forPage", json!({ "page": 1 })),
            ("stored.keep", json!({ "name": "a" })),
            ("stored.forget", json!({})),
            ("stored.drop", json!({})),
        ] {
            assert!(matches!(answer(&conn, method, &args, &Here { now: 0, private: false, downloads: None }), Err(AppError::NotAllowed)), "{method} {args}");
        }
    }

    #[test]
    fn a_script_is_saved_under_a_safe_name_beside_what_is_there() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(save(folder.path(), "Scene: one?.funscript", SCRIPT).unwrap(), "Scene_ one_.funscript");
        assert_eq!(std::fs::read_to_string(folder.path().join("Scene_ one_.funscript")).unwrap(), SCRIPT);
        assert_eq!(save(folder.path(), "Scene: one?", OTHER).unwrap(), "Scene_ one_ (2).funscript", "not over the first");
        assert_eq!(save(folder.path(), "Scene_ one_.funscript", OTHER).unwrap(), "Scene_ one_ (3).funscript");
        assert_eq!(std::fs::read_to_string(folder.path().join("Scene_ one_.funscript")).unwrap(), SCRIPT);
        assert_eq!(std::fs::read_to_string(folder.path().join("Scene_ one_ (2).funscript")).unwrap(), OTHER);

        // No name leads out of the folder.
        let inner = folder.path().join("downloads");
        std::fs::create_dir(&inner).unwrap();
        let got = save(&inner, r"..\..\evil", SCRIPT).unwrap();
        assert_eq!(got, "_.._evil.funscript");
        assert!(inner.join(&got).is_file());
        assert_eq!(save(&inner, "C:/Windows/x.funscript", SCRIPT).unwrap(), "C__Windows_x.funscript");
        assert_eq!(save(&inner, " .. ", SCRIPT).unwrap(), "script.funscript");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 4, "three scripts and the folder, nothing beside it");
    }

    #[test]
    fn a_script_is_saved_into_the_downloads_folder_only_if_it_is_one() {
        let conn = profile();
        let folder = tempfile::tempdir().unwrap();
        let here = Here { now: 100, private: false, downloads: Some(folder.path()) };
        assert_eq!(answer(&conn, "stored.save", &json!({ "name": "Scene", "text": SCRIPT }), &here).unwrap(), json!("Scene.funscript"));
        assert_eq!(std::fs::read_to_string(folder.path().join("Scene.funscript")).unwrap(), SCRIPT);
        assert!(matches!(answer(&conn, "stored.save", &json!({ "name": "run.bat", "text": "del /s" }), &here), Err(AppError::NotAllowed)), "the block writes scripts, not any file");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        let nowhere = Here { now: 100, private: false, downloads: None };
        assert!(matches!(answer(&conn, "stored.save", &json!({ "name": "Scene", "text": SCRIPT }), &nowhere), Err(AppError::Internal(_))), "no downloads folder to write to");
    }

    #[test]
    fn a_session_that_keeps_nothing_keeps_and_saves_no_script() {
        let conn = profile();
        let folder = tempfile::tempdir().unwrap();
        let private = Here { now: 100, private: true, downloads: Some(folder.path()) };
        let kept = answer(&conn, "stored.keep", &json!({ "name": "Scene.funscript", "page": null, "text": SCRIPT }), &private);
        assert!(matches!(kept, Err(AppError::Ephemeral)), "{kept:?}");
        let saved = answer(&conn, "stored.save", &json!({ "name": "Scene", "text": SCRIPT }), &private);
        assert!(matches!(saved, Err(AppError::Ephemeral)), "{saved:?}");
        assert_eq!(AppError::Ephemeral.code(), "ephemeral", "the word a page gets for it");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0, "nothing was written");
        assert_eq!(answer(&conn, "stored.kept", &json!({}), &private).unwrap(), json!([]), "nothing was kept");
        // What dies with the session is still its to do.
        assert_eq!(answer(&conn, "stored.attachToVideo", &json!({ "video": 7, "name": "a", "text": SCRIPT }), &private).unwrap(), json!(true));
        assert_eq!(answer(&conn, "stored.forVideo", &json!({ "video": 7 }), &private).unwrap()["text"], SCRIPT);
    }

    #[test]
    fn the_built_in_syncs_settings_are_handed_over_as_they_were_stored() {
        let conn = profile();
        assert_eq!(ask(&conn, "stored.formerSettings", json!({})), Value::Null, "it had none");
        slate_core::db::set_meta(&conn, "haptics", r#"{"address":"ws://127.0.0.1:12345","offset_ms":-40,"low":10,"high":90,"folder":"D:\\scripts","bluetooth":true}"#).unwrap();
        assert_eq!(ask(&conn, "stored.formerSettings", json!({})), json!({ "address": "ws://127.0.0.1:12345", "offset_ms": -40, "low": 10, "high": 90, "folder": "D:\\scripts", "bluetooth": true }));
        slate_core::db::set_meta(&conn, "haptics", "not json").unwrap();
        assert_eq!(ask(&conn, "stored.formerSettings", json!({})), Value::Null);
        slate_core::db::set_meta(&conn, "haptics", "[1, 2]").unwrap();
        assert_eq!(ask(&conn, "stored.formerSettings", json!({})), Value::Null, "settings are an object or nothing");
    }
}
