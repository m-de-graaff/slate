//! The files block: reads files of the kinds an extension has `files:<ext>` for, in folders
//! the user named in its settings. Nothing else in those folders, and nothing outside them.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.files`).

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use slate_core::extensions::{Installed, Manifest, Permission};
use tauri::AppHandle;

use crate::error::AppError;

/// How far below the folder files are looked for, and how many are listed: a folder that
/// turns out to be a whole disk does not hold the app up.
const MAX_DEPTH: usize = 8;
const MAX_FILES: usize = 50_000;
/// The largest file read. Scripts are far smaller; anything bigger is not one.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Answers `method` (one of `files.*`) for extension `ext`.
pub fn call(_app: &AppHandle, ext: &Installed, method: &str, args: &Value) -> Result<Value, AppError> {
    answer(&ext.manifest, &EXPECTING, method, args)
}

/// Ends what extension `id` expects of downloads, or what every extension does when `None`.
pub fn stop(_app: &AppHandle, id: Option<&str>) {
    EXPECTING.stop(id);
}

/// For the self-test, which has no extension page to ask: `id` expects a file of `kind` for
/// `seconds`, as `files.expect` sets it.
pub fn expect_for_selftest(id: &str, kind: &str, seconds: f64) {
    EXPECTING.set(id, BTreeSet::from([kind.to_string()]), seconds, Instant::now());
}

/// For the browser, when a tab starts a download: the kind of file it is, if an extension
/// is expecting one of that kind now. `texts` are the names the download goes by (its
/// address, what the server calls it, the file name the engine suggests). `None` means no
/// extension wants it.
pub fn wanted(texts: &[&str]) -> Option<String> {
    EXPECTING.wanted(texts, Instant::now())
}

/// For the browser, when a download `wanted` gave `kind` for has been read: hands it to every
/// extension expecting that kind. `tab` downloaded it while on the page at `url`.
pub fn deliver(app: &AppHandle, kind: &str, name: &str, text: &str, tab: u32, url: &str) {
    let Some(data) = downloaded(name, text, tab, url) else { return };
    for id in EXPECTING.takers(kind, Instant::now()) {
        crate::extensions::emit(app, &id, "files.downloaded", data.clone());
    }
}

/// The same, without the app: the files block needs nothing but the disk and who is expecting.
fn answer(manifest: &Manifest, expecting: &Expecting, method: &str, args: &Value) -> Result<Value, AppError> {
    let kinds = kinds(manifest);
    if kinds.is_empty() {
        return Err(AppError::NotAllowed);
    }
    let text = |name: &str| args.get(name).and_then(Value::as_str).ok_or(AppError::NotAllowed);
    match method {
        "files.list" => {
            let found: Vec<Value> = list(text("folder")?, &kinds).into_iter().map(|(path, name)| json!({ "path": path, "name": name })).collect();
            Ok(json!(found))
        }
        "files.read" => Ok(json!(read(text("folder")?, text("path")?, &kinds))),
        "files.expect" => {
            let seconds = args.get("seconds").and_then(Value::as_f64).ok_or(AppError::NotAllowed)?;
            expecting.set(&manifest.id, kinds, seconds, Instant::now());
            Ok(Value::Null)
        }
        _ => Err(AppError::NotAllowed),
    }
}

/// The longest a download is expected for, in seconds.
const MAX_EXPECT: f64 = 900.0;

/// Which extensions are expecting a download: the kinds of file each may take, and until when.
#[derive(Default)]
struct Expecting(Mutex<HashMap<String, (BTreeSet<String>, Instant)>>);

static EXPECTING: LazyLock<Expecting> = LazyLock::new(Expecting::default);

impl Expecting {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, (BTreeSet<String>, Instant)>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Extension `id` expects a file of one of `kinds` for `seconds` from `now`; none ends it.
    fn set(&self, id: &str, kinds: BTreeSet<String>, seconds: f64, now: Instant) {
        let seconds = if seconds.is_finite() { seconds.clamp(0.0, MAX_EXPECT) } else { 0.0 };
        let mut all = self.lock();
        if seconds > 0.0 {
            all.insert(id.to_string(), (kinds, now + Duration::from_secs_f64(seconds)));
        } else {
            all.remove(id);
        }
    }

    /// The kind of file a download going by `texts` is, if someone expects that kind at `now`.
    fn wanted(&self, texts: &[&str], now: Instant) -> Option<String> {
        let mut all = self.lock();
        // Whoever's time is up is no longer expecting: looked at here, where a download asks.
        all.retain(|_, (_, until)| now < *until);
        all.values().flat_map(|(kinds, _)| kinds).find(|kind| names_kind(texts, kind)).cloned()
    }

    /// The extensions expecting a file of `kind` at `now`.
    fn takers(&self, kind: &str, now: Instant) -> Vec<String> {
        let mut ids: Vec<String> = self.lock().iter().filter(|(_, (kinds, until))| now < *until && kinds.contains(kind)).map(|(id, _)| id.clone()).collect();
        ids.sort();
        ids
    }

    fn stop(&self, id: Option<&str>) {
        self.lock().retain(|held, _| id.is_some_and(|id| held != id));
    }
}

/// True if one of the names a download goes by ends in `.kind`: the address before its `?`,
/// the file name a server gives in quotes, or the name the engine suggests.
fn names_kind(texts: &[&str], kind: &str) -> bool {
    let (ending, quoted) = (format!(".{kind}"), format!(".{kind}\""));
    texts.iter().any(|text| {
        let text = text.to_ascii_lowercase();
        text.split(['?', '#']).next().is_some_and(|path| path.ends_with(&ending)) || text.contains(&quoted) || text.ends_with(&ending)
    })
}

/// What an extension is told of a download it was expecting, or `None` if it is too big to hand over.
fn downloaded(name: &str, text: &str, tab: u32, url: &str) -> Option<Value> {
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    Some(json!({ "name": name, "text": text, "tab": tab, "page": slate_core::scripts::page_key(url) }))
}

/// The kinds of file the extension may read: the `<ext>` of every `files:<ext>` it holds, in
/// lower case as a permission writes them.
fn kinds(manifest: &Manifest) -> BTreeSet<String> {
    manifest
        .permissions()
        .into_iter()
        .filter_map(|permission| match permission {
            Permission::Files(ext) => Some(ext),
            _ => None,
        })
        .collect()
}

/// True if the file's name ends in one of `kinds`, in any case.
fn permitted(path: &Path, kinds: &BTreeSet<String>) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| kinds.contains(&ext.to_ascii_lowercase()))
}

/// The folder as the user typed it, if it is a full path: a relative one would be read
/// against wherever the app happens to run from, which nobody chose.
fn typed(folder: &str) -> Option<&Path> {
    let folder = Path::new(folder.trim());
    folder.is_absolute().then_some(folder)
}

/// Every file of a permitted kind under `folder`, as (full path, name), within limits. Links
/// are not followed: what the folder points at elsewhere is not in the folder.
fn list(folder: &str, kinds: &BTreeSet<String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(root) = typed(folder) else { return out };
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    'folders: while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if out.len() >= MAX_FILES {
                break 'folders;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && depth < MAX_DEPTH {
                pending.push((path, depth + 1));
            } else if kind.is_file() && permitted(&path, kinds) {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                out.push((path.display().to_string(), name));
            }
        }
    }
    // The disk gives them in no order worth keeping.
    out.sort();
    out
}

/// The text of the file at `path`, if it is under `folder` once both are resolved (so no `..`
/// and no link leads out of it), of a permitted kind, and small enough. `path` is one that
/// `list` gave, or one relative to the folder.
fn read(folder: &str, path: &str, kinds: &BTreeSet<String>) -> Option<String> {
    let root = fs::canonicalize(typed(folder)?).ok()?;
    if !root.is_dir() {
        return None;
    }
    // Resolved before it is judged: what counts is the file that would be opened, not how
    // the path to it is written.
    let file = fs::canonicalize(root.join(path)).ok()?;
    if !file.starts_with(&root) || !permitted(&file, kinds) {
        return None;
    }
    // One byte past the most, to tell a file that is too big from one that just fits.
    let mut bytes = Vec::new();
    fs::File::open(&file).ok()?.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"{"actions":[{"at":0,"pos":0}]}"#;

    fn manifest(permissions: &[&str]) -> Manifest {
        slate_core::extensions::parse_manifest(&json!({ "manifest": 1, "id": "probe", "name": "Probe", "version": "1", "permissions": permissions }).to_string()).unwrap()
    }

    fn only(kind: &str) -> BTreeSet<String> {
        BTreeSet::from([kind.to_string()])
    }

    /// A folder of scripts with something else in it, next to a folder that is not the user's.
    fn folders() -> (tempfile::TempDir, String, String) {
        let base = tempfile::tempdir().unwrap();
        let (root, outside) = (base.path().join("scripts"), base.path().join("outside"));
        fs::create_dir_all(root.join("studio")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("studio").join("Jane Doe - Morning Swim.funscript"), SCRIPT).unwrap();
        fs::write(root.join("Other Scene.FunScript"), "{}").unwrap();
        fs::write(root.join("notes.txt"), "not a script").unwrap();
        fs::write(outside.join("secret.funscript"), "someone else's").unwrap();
        let (root, outside) = (root.display().to_string(), outside.display().to_string());
        (base, root, outside)
    }

    #[test]
    fn only_files_of_the_permitted_kinds_are_listed_and_read() {
        let (_base, root, _) = folders();
        let found = list(&root, &only("funscript"));
        let names: Vec<&str> = found.iter().map(|(_, name)| name.as_str()).collect();
        assert_eq!(names, ["Other Scene.FunScript", "Jane Doe - Morning Swim.funscript"], "whatever the case of the ending, and not the notes");
        let (path, _) = &found[1];
        assert!(Path::new(path).is_absolute() && path.ends_with("Morning Swim.funscript"), "{path}");
        assert_eq!(read(&root, path, &only("funscript")).as_deref(), Some(SCRIPT));
        assert_eq!(read(&root, "studio/Jane Doe - Morning Swim.funscript", &only("funscript")).as_deref(), Some(SCRIPT), "or by its place in the folder");

        let notes = Path::new(&root).join("notes.txt").display().to_string();
        assert_eq!(read(&root, &notes, &only("funscript")), None, "a file of another kind");
        assert_eq!(read(&root, &notes, &only("txt")).as_deref(), Some("not a script"), "unless that kind is the one permitted");
        assert_eq!(read(&root, path, &only("txt")), None);
        assert_eq!(list(&root, &only("txt")).len(), 1);
        assert_eq!(read(&root, "missing.funscript", &only("funscript")), None);
    }

    #[test]
    fn nothing_outside_the_folder_is_read() {
        let (_base, root, outside) = folders();
        let kinds = only("funscript");
        let secret = Path::new(&outside).join("secret.funscript").display().to_string();
        assert!(fs::read_to_string(&secret).is_ok(), "it is there to be read");
        assert_eq!(read(&root, &secret, &kinds), None, "by its own path");
        assert_eq!(read(&root, "../outside/secret.funscript", &kinds), None, "by climbing out");
        assert_eq!(read(&root, &format!("{root}/studio/../../outside/secret.funscript"), &kinds), None, "by a path that starts inside");
        assert_eq!(read(&outside, &secret, &kinds).as_deref(), Some("someone else's"), "only as a folder the user named");

        // A folder that is not a full path is no folder: it would be read against wherever the app runs.
        assert!(list("", &kinds).is_empty());
        assert!(list("scripts", &kinds).is_empty());
        assert_eq!(read("", &secret, &kinds), None);
        assert_eq!(read(".", "Cargo.toml", &only("toml")), None);
    }

    /// Links need a right on Windows that not every account has; where one can be made, it
    /// must not lead out of the folder.
    #[test]
    fn a_link_out_of_the_folder_is_not_followed() {
        let (_base, root, outside) = folders();
        let kinds = only("funscript");
        let link = Path::new(&root).join("linked.funscript");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(Path::new(&outside).join("secret.funscript"), &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(Path::new(&outside).join("secret.funscript"), &link);
        if made.is_err() {
            eprintln!("no link could be made here: not checked");
            return;
        }
        assert_eq!(fs::read_to_string(&link).unwrap(), "someone else's", "the link works");
        assert_eq!(read(&root, &link.display().to_string(), &kinds), None);
        assert!(list(&root, &kinds).iter().all(|(_, name)| name != "linked.funscript"));
    }

    #[test]
    fn the_folder_is_looked_through_only_so_deep_and_big_files_are_left() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().display().to_string();
        let kinds = only("funscript");
        let mut dir = base.path().to_path_buf();
        for depth in 1..=MAX_DEPTH + 1 {
            dir = dir.join(format!("d{depth}"));
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(format!("at{depth}.funscript")), SCRIPT).unwrap();
        }
        let mut names: Vec<String> = list(&root, &kinds).into_iter().map(|(_, name)| name).collect();
        names.sort();
        assert_eq!(names.len(), MAX_DEPTH, "{names:?}");
        assert!(!names.contains(&format!("at{}.funscript", MAX_DEPTH + 1)));

        fs::write(base.path().join("fits.funscript"), vec![b' '; MAX_BYTES as usize]).unwrap();
        fs::write(base.path().join("huge.funscript"), vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(read(&root, "fits.funscript", &kinds).map(|text| text.len()), Some(MAX_BYTES as usize));
        assert_eq!(read(&root, "huge.funscript", &kinds), None);
    }

    #[test]
    fn the_block_answers_only_an_extension_with_a_kind_of_file() {
        let (_base, root, _) = folders();
        let args = json!({ "folder": root });
        assert!(matches!(answer(&manifest(&["storage", "stored-scripts"]), &Expecting::default(), "files.list", &args), Err(AppError::NotAllowed)));
        let held = manifest(&["files:funscript", "files:txt"]);
        let found = answer(&held, &Expecting::default(), "files.list", &args).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 3);
        assert_eq!(found[1]["name"], "notes.txt");
        assert!(found[1]["path"].as_str().unwrap().ends_with("notes.txt"));
        assert_eq!(answer(&held, &Expecting::default(), "files.read", &json!({ "folder": root, "path": "notes.txt" })).unwrap(), json!("not a script"));
        assert_eq!(answer(&manifest(&["files:funscript"]), &Expecting::default(), "files.read", &json!({ "folder": root, "path": "notes.txt" })).unwrap(), Value::Null);
        assert!(answer(&held, &Expecting::default(), "files.read", &args).is_err(), "no path");
        assert!(answer(&held, &Expecting::default(), "files.delete", &args).is_err());
    }

    fn kinds_of(kinds: &[&str]) -> BTreeSet<String> {
        kinds.iter().map(|kind| kind.to_string()).collect()
    }

    #[test]
    fn a_download_is_taken_only_while_expected_and_only_of_a_permitted_kind() {
        let expecting = Expecting::default();
        let start = Instant::now();
        let after = |seconds: u64| start + Duration::from_secs(seconds);
        let by_address = ["https://cdn.example/s/Scene.FunScript?sig=1", "", ""];
        assert_eq!(expecting.wanted(&by_address, start), None, "nobody is expecting anything");

        expecting.set("one", kinds_of(&["funscript"]), 60.0, start);
        assert_eq!(expecting.wanted(&by_address, start).as_deref(), Some("funscript"));
        assert_eq!(expecting.wanted(&["https://cdn.example/dl/9", "attachment; filename=\"Scene one.funscript\"", ""], start).as_deref(), Some("funscript"));
        assert_eq!(expecting.wanted(&["", "", "Scene one.funscript"], start).as_deref(), Some("funscript"));
        assert_eq!(expecting.wanted(&["https://cdn.example/video.mp4", "attachment; filename=\"a.funscript.exe\"", "a.funscript.exe"], start), None);
        assert_eq!(expecting.wanted(&["https://cdn.example/notes.txt", "", "notes.txt"], start), None, "a kind it does not hold");
        assert_eq!(expecting.wanted(&["", "", ""], start), None);
        assert_eq!(expecting.takers("funscript", start), ["one"]);
        assert!(expecting.takers("txt", start).is_empty());

        // Another extension, for longer than is allowed: both take a script while both expect one.
        expecting.set("two", kinds_of(&["funscript", "txt"]), 5000.0, start);
        assert_eq!(expecting.takers("funscript", after(10)), ["one", "two"]);
        assert_eq!(expecting.takers("txt", after(10)), ["two"]);
        assert_eq!(expecting.wanted(&["", "", "notes.txt"], after(10)).as_deref(), Some("txt"));
        assert_eq!(expecting.takers("funscript", after(61)), ["two"], "the first one's minute is over");
        assert_eq!(expecting.wanted(&by_address, after(899)).as_deref(), Some("funscript"));
        assert_eq!(expecting.wanted(&by_address, after(901)), None, "never longer than a quarter of an hour");
        assert!(expecting.takers("funscript", after(901)).is_empty());

        // Ended by asking for no time, by the extension being stopped, and for all at once.
        expecting.set("one", kinds_of(&["funscript"]), 60.0, start);
        expecting.set("two", kinds_of(&["funscript"]), 0.0, start);
        assert_eq!(expecting.takers("funscript", start), ["one"]);
        expecting.set("two", kinds_of(&["funscript"]), 60.0, start);
        expecting.stop(Some("one"));
        assert_eq!(expecting.takers("funscript", start), ["two"]);
        expecting.set("one", kinds_of(&["funscript"]), -5.0, start);
        expecting.set("one", kinds_of(&["funscript"]), f64::NAN, start);
        assert_eq!(expecting.takers("funscript", start), ["two"], "no time is no time");
        expecting.stop(None);
        assert_eq!(expecting.wanted(&by_address, start), None);
    }

    #[test]
    fn a_download_is_handed_over_with_its_tab_and_page_unless_it_is_too_big() {
        assert_eq!(
            downloaded("Scene.funscript", SCRIPT, 3, "https://site.example/watch?v=1#t=30"),
            Some(json!({ "name": "Scene.funscript", "text": SCRIPT, "tab": 3, "page": "https://site.example/watch?v=1" }))
        );
        assert!(downloaded("fits.funscript", &" ".repeat(MAX_BYTES as usize), 3, "https://site.example/").is_some());
        assert_eq!(downloaded("huge.funscript", &" ".repeat(MAX_BYTES as usize + 1), 3, "https://site.example/"), None);
    }

    #[test]
    fn an_extension_expects_only_the_kinds_it_holds() {
        let expecting = Expecting::default();
        let held = manifest(&["files:funscript"]);
        assert_eq!(answer(&held, &expecting, "files.expect", &json!({ "seconds": 30 })).unwrap(), Value::Null);
        assert_eq!(expecting.takers("funscript", Instant::now()), ["probe"]);
        assert_eq!(expecting.wanted(&["", "", "notes.txt"], Instant::now()), None);
        assert_eq!(answer(&held, &expecting, "files.expect", &json!({ "seconds": 0 })).unwrap(), Value::Null);
        assert!(expecting.takers("funscript", Instant::now()).is_empty());
        assert!(answer(&held, &expecting, "files.expect", &json!({ "seconds": "long" })).is_err());
        assert!(answer(&held, &expecting, "files.expect", &json!({})).is_err());
        assert!(matches!(answer(&manifest(&["storage"]), &expecting, "files.expect", &json!({ "seconds": 30 })), Err(AppError::NotAllowed)));
        assert!(expecting.takers("funscript", Instant::now()).is_empty());
    }
}
