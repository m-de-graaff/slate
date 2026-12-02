//! The filter lists: the copies shipped inside the app, and newer copies the user fetched.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// (file name, text) of each list shipped with the app.
pub const BUNDLED: [(&str, &str); 2] = [
    ("easylist.txt", include_str!("../../filters/easylist.txt")),
    ("easyprivacy.txt", include_str!("../../filters/easyprivacy.txt")),
];

/// Where fetched lists are kept. They are public files, not user data.
pub fn dir(data_root: &Path) -> PathBuf {
    data_root.join("filters")
}

/// A cheap check that a download is a filter list and not an error page.
pub fn looks_like_list(text: &str) -> bool {
    text.trim_start().starts_with("[Adblock Plus") && text.len() > 100_000
}

/// The lists to use, and when they were fetched (seconds since 1970) if they are not the
/// bundled ones. Fetched copies are used only when every one of them is present and sane.
pub fn load(data_root: &Path) -> (Vec<String>, Option<u64>) {
    let folder = dir(data_root);
    let mut texts = Vec::new();
    let mut fetched_at = None;
    for (name, _) in BUNDLED {
        let path = folder.join(name);
        match fs::read_to_string(&path) {
            Ok(text) if looks_like_list(&text) => {
                let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
                let seconds = modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
                fetched_at = fetched_at.max(seconds);
                texts.push(text);
            }
            _ => return (BUNDLED.iter().map(|(_, text)| text.to_string()).collect(), None),
        }
    }
    (texts, fetched_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::blocker::{Blocker, Kind};

    fn fake_list(marker: &str) -> String {
        format!("[Adblock Plus 2.0]\n||{marker}^\n{}", "! padding\n".repeat(12_000))
    }

    #[test]
    fn the_bundled_lists_look_like_lists() {
        for (name, text) in BUNDLED {
            assert!(looks_like_list(text), "{name}");
        }
        assert!(!looks_like_list("<html>503</html>"));
        assert!(!looks_like_list("[Adblock Plus 2.0]\n||x^"));
    }

    #[test]
    fn bundled_lists_are_used_when_nothing_was_fetched() {
        let root = tempfile::tempdir().unwrap();
        let (texts, fetched_at) = load(root.path());
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0], BUNDLED[0].1);
        assert_eq!(fetched_at, None);
    }

    #[test]
    fn fetched_lists_are_used_only_when_complete_and_sane() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir(root.path())).unwrap();
        fs::write(dir(root.path()).join("easylist.txt"), fake_list("one.example")).unwrap();
        // Only one of two present: bundled.
        assert_eq!(load(root.path()).1, None);
        // The second is an error page: bundled.
        fs::write(dir(root.path()).join("easyprivacy.txt"), "<html>oops</html>").unwrap();
        assert_eq!(load(root.path()).1, None);
        // Both sane: fetched.
        fs::write(dir(root.path()).join("easyprivacy.txt"), fake_list("two.example")).unwrap();
        let (texts, fetched_at) = load(root.path());
        assert!(texts[0].contains("one.example") && texts[1].contains("two.example"));
        assert!(fetched_at.is_some());
    }

    #[test]
    fn the_bundled_lists_block_a_known_ad_host_and_spare_ordinary_files() {
        let lists: Vec<&str> = BUNDLED.iter().map(|(_, text)| *text).collect();
        let blocker = Blocker::from_lists(&lists);
        let page = "https://news.example.org/story";
        assert!(blocker.should_block("https://googleads.g.doubleclick.net/pagead/id", page, Kind::Script));
        assert!(blocker.should_block("https://www.google-analytics.com/analytics.js", page, Kind::Script));
        assert!(!blocker.should_block("https://news.example.org/style.css", page, Kind::Stylesheet));
    }
}
