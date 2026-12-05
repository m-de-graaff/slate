//! The user's own folder of scripts: looked through by name, to mark the videos on a page that
//! one of them fits, without asking anyone online.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use slate_core::matching;

pub struct Entry {
    pub name: String,
    words: HashSet<String>,
}

const MAX_DEPTH: usize = 8;
const MAX_FILES: usize = 50_000;
/// How long a look through the folder is trusted before it is looked through again.
const FRESH: Duration = Duration::from_secs(30);

fn is_script(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("funscript"))
}

/// Every `.funscript` under `root`, within limits.
pub fn scan(root: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if out.len() >= MAX_FILES {
                return out;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && depth < MAX_DEPTH {
                pending.push((path, depth + 1));
            } else if kind.is_file() && is_script(&path) {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                out.push(Entry { words: matching::words(&name), name });
            }
        }
    }
    out
}

/// One look through a folder.
struct Index {
    root: PathBuf,
    at: Instant,
    entries: Arc<Vec<Entry>>,
}

impl Entry {
    /// The meaningful words of its name.
    pub fn words(&self) -> &HashSet<String> {
        &self.words
    }
}

#[derive(Default)]
pub struct Folder {
    index: Mutex<Option<Index>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Folder {
    /// The scripts in `root`, looked through again when stale. Empty when no folder is set.
    pub fn entries(&self, root: &str) -> Arc<Vec<Entry>> {
        let root = root.trim();
        if root.is_empty() {
            return Arc::default();
        }
        let root = PathBuf::from(root);
        let mut index = lock(&self.index);
        if let Some(known) = index.as_ref().filter(|i| i.root == root && i.at.elapsed() < FRESH) {
            return known.entries.clone();
        }
        let entries = Arc::new(scan(&root));
        *index = Some(Index { root, at: Instant::now(), entries: entries.clone() });
        entries
    }

    /// Forgets what was found, so the next look starts afresh. On lock and on a new folder.
    pub fn clear(&self) {
        *lock(&self.index) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_looked_through_for_scripts_only_folders_inside_it_too() {
        let root = std::env::temp_dir().join(format!("slate-folder-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("studio")).unwrap();
        fs::write(root.join("studio").join("Jane Doe - Morning Swim.funscript"), r#"{"actions":[{"at":0,"pos":0}]}"#).unwrap();
        fs::write(root.join("Other Scene.funscript"), "{}").unwrap();
        fs::write(root.join("notes.txt"), "not a script").unwrap();
        let folder = Folder::default();
        let base = root.display().to_string();
        let entries = folder.entries(&base);
        let mut names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Jane Doe - Morning Swim.funscript", "Other Scene.funscript"]);
        assert!(entries.iter().any(|e| e.words().contains("swim")), "known by the words of their names");
        assert!(folder.entries("").is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
