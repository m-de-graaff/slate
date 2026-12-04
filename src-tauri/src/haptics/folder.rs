//! The user's own folder of scripts: found by name for a video, without asking anyone online.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use slate_core::matching;

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    words: HashSet<String>,
}

/// A script in the folder that fits a video.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    pub path: String,
    pub name: String,
    pub score: f64,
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
                out.push(Entry { words: matching::words(&name), name, path });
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

    /// The script in `root` that best fits a video titled `title`.
    pub fn suggest(&self, root: &str, title: &str) -> Option<Suggestion> {
        let entries = self.entries(root);
        matching::best(title, entries.iter().map(|e| (&e.words, e)))
            .map(|(e, score)| Suggestion { path: e.path.display().to_string(), name: e.name.clone(), score })
    }

    /// The file at `path`, if it is one the folder holds: nothing else is ever read.
    pub fn read(&self, root: &str, path: &str) -> Option<(String, String)> {
        let entries = self.entries(root);
        let entry = entries.iter().find(|e| e.path.as_os_str() == Path::new(path).as_os_str())?;
        let meta = fs::metadata(&entry.path).ok()?;
        if meta.len() > 32 * 1024 * 1024 {
            return None;
        }
        Some((entry.name.clone(), fs::read_to_string(&entry.path).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_searched_by_name_and_only_its_scripts_are_read() {
        let root = std::env::temp_dir().join(format!("slate-folder-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("studio")).unwrap();
        fs::write(root.join("studio").join("Jane Doe - Morning Swim.funscript"), r#"{"actions":[{"at":0,"pos":0}]}"#).unwrap();
        fs::write(root.join("Other Scene.funscript"), "{}").unwrap();
        fs::write(root.join("notes.txt"), "not a script").unwrap();
        let folder = Folder::default();
        let base = root.display().to_string();
        assert_eq!(folder.entries(&base).len(), 2);
        let found = folder.suggest(&base, "Morning Swim with Jane Doe").unwrap();
        assert_eq!(found.name, "Jane Doe - Morning Swim.funscript");
        assert!(folder.read(&base, &found.path).is_some_and(|(_, text)| text.contains("actions")));
        assert_eq!(folder.read(&base, &root.join("notes.txt").display().to_string()), None, "not a script in the folder");
        assert_eq!(folder.suggest(&base, "Something else entirely"), None);
        assert!(folder.entries("").is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
