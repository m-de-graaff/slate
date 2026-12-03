use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Stored unencrypted. Must never hold anything that reveals what the app is used for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub panic_hotkey: String,
    /// Seconds without keyboard or mouse input before locking. 0 disables idle lock.
    pub idle_lock_secs: u64,
    pub lock_on_minimize: bool,
    /// Lock when Windows locks, and after resume from sleep.
    pub lock_on_os_lock: bool,
    /// Who looks site names up: "cloudflare", "adguard", "dnssb" or "system". See `net::resolver::Dns`.
    pub dns: String,
    /// Where address-bar searches go. See `browser::policy::SEARCH_ENGINES`.
    pub search: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            panic_hotkey: "Ctrl+Shift+F12".to_string(),
            idle_lock_secs: 300,
            lock_on_minimize: true,
            lock_on_os_lock: true,
            dns: "cloudflare".to_string(),
            search: "duckduckgo".to_string(),
        }
    }
}

pub fn load(path: &Path) -> Settings {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_used_when_the_file_is_missing_or_broken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(load(&path), Settings::default());
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), Settings::default());
    }

    #[test]
    fn default_values() {
        let s = Settings::default();
        assert_eq!(s.panic_hotkey, "Ctrl+Shift+F12");
        assert_eq!(s.idle_lock_secs, 300);
        assert!(s.lock_on_minimize);
        assert!(s.lock_on_os_lock);
        assert_eq!(s.dns, "cloudflare");
        assert_eq!(s.search, "duckduckgo");
    }

    #[test]
    fn saved_settings_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let s = Settings {
            panic_hotkey: "Ctrl+Alt+K".into(),
            idle_lock_secs: 0,
            lock_on_minimize: false,
            lock_on_os_lock: true,
            dns: "system".into(),
            search: "mojeek".into(),
        };
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
    }

    #[test]
    fn a_settings_file_from_before_the_dns_choice_gets_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"panic_hotkey":"Ctrl+Alt+K","idle_lock_secs":60,"lock_on_minimize":false,"lock_on_os_lock":false}"#).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.panic_hotkey, "Ctrl+Alt+K");
        assert_eq!(loaded.dns, "cloudflare");
        assert_eq!(loaded.search, "duckduckgo");
    }
}
