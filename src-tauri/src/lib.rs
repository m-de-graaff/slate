pub mod commands;
pub mod crypto;
pub mod db;
pub mod error;
pub mod lockwatch;
pub mod media;
pub mod names;
pub mod session;
pub mod settings;
pub mod state;
pub mod vault;

use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::crypto::KdfParams;
use crate::state::AppState;

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        lockwatch::toggle_panic(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let data_root = app.path().app_local_data_dir()?;
            let state = AppState::new(data_root, KdfParams::PRODUCTION)?;
            let hotkey = state.settings().panic_hotkey;
            app.manage(state);
            // A hotkey already taken by another program must not stop the app starting.
            let _ = app.global_shortcut().register(hotkey.as_str());
            lockwatch::spawn(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Resized(_) = event {
                if window.is_minimized().unwrap_or(false) {
                    let app = window.app_handle();
                    if app.state::<AppState>().settings().lock_on_minimize {
                        lockwatch::lock_app(app, false);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::session_status,
            commands::unlock,
            commands::start_ephemeral,
            commands::lock,
            commands::create_profile,
            commands::rename_profile,
            commands::change_passcode,
            commands::delete_current_profile,
            commands::reset_everything,
            commands::get_settings,
            commands::set_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Slate");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Removes an ephemeral session's folder and wipes keys before the process ends.
            app.state::<AppState>().lock();
        }
    });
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
