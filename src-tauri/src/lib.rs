// The desktop app. Its browser, proxy, capture and hotkeys are Windows and WebView2 only;
// none of it is built for the phone.
#[cfg(desktop)]
pub mod browser;
#[cfg(desktop)]
pub mod capture;
#[cfg(desktop)]
pub mod commands;
#[cfg(desktop)]
mod desktop;
#[cfg(all(desktop, debug_assertions))]
mod devcontrol;
#[cfg(desktop)]
pub mod extensions;
#[cfg(desktop)]
pub mod haptics;
#[cfg(desktop)]
pub mod hotkey;
#[cfg(desktop)]
pub mod library;
#[cfg(desktop)]
pub mod lockwatch;
#[cfg(desktop)]
pub mod net;
#[cfg(desktop)]
pub mod sync;
#[cfg(desktop)]
pub mod updates;

// The phone app: its own vault, a paired desktop, and copies kept on the phone. Built on the
// desktop too, so that its checks and tests cover it; only the phone runs it.
pub mod phone;

// Shared with the phone app; re-exported so that `crate::crypto` and the like keep working.
pub use slate_core::{crypto, db, error, media, mediapath, names, session, settings, state, vault};

#[cfg(desktop)]
pub use desktop::run;

#[cfg(mobile)]
#[tauri::mobile_entry_point]
pub fn run() {
    phone::run();
}

#[cfg(test)]
mod tests {
    #[test]
    fn sqlcipher_is_linked() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let version: String = conn
            .query_row("PRAGMA cipher_version", [], |row| row.get(0))
            .unwrap();
        assert!(!version.is_empty());
    }
}
