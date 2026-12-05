//! The files block: reads files of the kinds an extension has `files:<ext>` for, in folders
//! the user named in its settings. Nothing else in those folders, and nothing outside them.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.files`).

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;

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
    answer(&ext.manifest, method, args)
}

/// The same, without the app: the files block needs nothing but the disk.
fn answer(manifest: &Manifest, method: &str, args: &Value) -> Result<Value, AppError> {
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
        _ => Err(AppError::NotAllowed),
    }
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
        assert!(matches!(answer(&manifest(&["storage", "stored-scripts"]), "files.list", &args), Err(AppError::NotAllowed)));
        let held = manifest(&["files:funscript", "files:txt"]);
        let found = answer(&held, "files.list", &args).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 3);
        assert_eq!(found[1]["name"], "notes.txt");
        assert!(found[1]["path"].as_str().unwrap().ends_with("notes.txt"));
        assert_eq!(answer(&held, "files.read", &json!({ "folder": root, "path": "notes.txt" })).unwrap(), json!("not a script"));
        assert_eq!(answer(&manifest(&["files:funscript"]), "files.read", &json!({ "folder": root, "path": "notes.txt" })).unwrap(), Value::Null);
        assert!(answer(&held, "files.read", &args).is_err(), "no path");
        assert!(answer(&held, "files.delete", &args).is_err());
    }
}
