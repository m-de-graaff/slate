//! The desktop app: the browser, capture, the library, haptics and the phone server.

use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::ShortcutState;

use crate::browser::Browser;
use crate::crypto::KdfParams;
use crate::state::AppState;
#[cfg(debug_assertions)]
use crate::devcontrol;
use crate::{browser, capture, commands, extensions, haptics, hotkey, library, lockwatch, net, sync, updates};

pub fn run() {
    let app = tauri::Builder::default()
        // Saved videos for the app's own player. Never reachable from a tab: tabs are a
        // separate engine instance without this scheme, and other windows are refused.
        .register_asynchronous_uri_scheme_protocol("media", |ctx, request, responder| {
            if ctx.webview_label() != "main" {
                responder.respond(tauri::http::Response::builder().status(403).body(Vec::new()).unwrap_or_default());
                return;
            }
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            let range = request.headers().get("range").and_then(|value| value.to_str().ok()).map(String::from);
            std::thread::spawn(move || responder.respond(library::serve::respond(&app, &path, range.as_deref())));
        })
        // The pages of installed extensions, for the sandboxed frames the app's own window puts
        // them in. Never reachable from a tab, for the same reason as `media`.
        .register_asynchronous_uri_scheme_protocol("ext", |ctx, request, responder| {
            if ctx.webview_label() != "main" {
                responder.respond(tauri::http::Response::builder().status(403).body(Vec::new()).unwrap_or_default());
                return;
            }
            let app = ctx.app_handle().clone();
            let method = request.method().as_str().to_string();
            let path = request.uri().path().to_string();
            std::thread::spawn(move || responder.respond(extensions::serve::respond(&app, &method, &path)));
        })
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        lockwatch::toggle_panic(app);
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            browser::init_main_thread();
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
            let hotkey = state.settings().panic_hotkey;
            let dns = net::resolver::Dns::parse(&state.settings().dns).unwrap_or(net::resolver::Dns::Cloudflare);
            app.manage(state);
            app.manage(Browser::new(&data_root));
            app.manage(capture::Jobs::new(&data_root));
            app.manage(sync::Sharing::default());
            app.manage(haptics::Haptics::default());
            // Every tab is pointed at this proxy. Without it nothing may load, so a proxy that
            // cannot start stops the app.
            app.manage(net::Net::start(dns)?);
            let handle = app.handle().clone();
            app.state::<net::Net>().gate().set_relaxed(move || handle.state::<Browser>().blocking_off_in_a_tab());
            browser::start_blocker(app.handle());
            // A hotkey already taken by another program must not stop the app starting.
            hotkey::watch(app.handle());
            let _ = hotkey::apply(app.handle(), &hotkey);
            lockwatch::spawn(app.handle().clone());
            #[cfg(debug_assertions)]
            if std::env::var_os("SLATE_DEVCONTROL").is_some() {
                devcontrol::start(app.handle().clone());
            }
            #[cfg(debug_assertions)]
            if std::env::var_os("SLATE_SELFTEST").is_some() {
                let handle = app.handle().clone();
                if std::env::var_os("SLATE_SELFTEST_UI").is_some() {
                    std::thread::spawn(move || browser::selftest::run_ui(handle));
                } else {
                    std::thread::spawn(move || browser::selftest::run(handle));
                }
            }
            Ok(())
        })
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
                // If locking or exiting stalls (a page that will not let go), the process goes
                // anyway rather than stay hidden with the vault open. Its writes are
                // transactions: nothing is left half written.
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(60));
                    std::process::exit(0);
                });
                std::thread::spawn(move || {
                    lockwatch::lock_app(&app, false);
                    app.exit(0);
                });
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            updates::update_status,
            updates::update_check,
            updates::update_install,
            commands::session_status,
            commands::unlock,
            commands::start_ephemeral,
            commands::list_profiles,
            commands::unlock_profile,
            commands::create_and_open_profile,
            commands::lock,
            commands::create_profile,
            commands::rename_profile,
            commands::change_passcode,
            commands::delete_current_profile,
            commands::reset_everything,
            commands::get_settings,
            commands::set_settings,
            commands::set_hotkey_paused,
            haptics::haptics_status,
            haptics::haptics_connect,
            haptics::haptics_disconnect,
            haptics::haptics_scan,
            haptics::haptics_bluetooth,
            haptics::haptics_set_prefs,
            haptics::haptics_test,
            haptics::haptics_load,
            haptics::haptics_clock,
            extensions::video::extension_player_clock,
            haptics::haptics_tab,
            haptics::haptics_tab_attach,
            haptics::haptics_tab_detach,
            haptics::script_make,
            haptics::script_make_status,
            haptics::script_make_cancel,
            haptics::script_shape,
            haptics::script_feel,
            haptics::script_keep,
            haptics::scripts_folder_count,
            haptics::script_suggest,
            haptics::script_attach_found,
            haptics::haptics_tab_attach_found,
            haptics::haptics_tab_only,
            haptics::script_target,
            haptics::script_open_found,
            haptics::script_online_status,
            haptics::script_attach_fetched,
            haptics::script_export,
            haptics::script_keep_page,
            haptics::scripts_kept,
            haptics::script_kept_delete,
            haptics::script_kept_attach,
            haptics::script_kept_export,
            haptics::scripts_list,
            haptics::script_attach,
            haptics::script_detach,
            commands::set_search_engine,
            commands::network_status,
            commands::network_set_dns,
            browser::commands::browser_tabs,
            browser::commands::browser_open,
            browser::commands::browser_navigate,
            browser::commands::browser_close,
            browser::commands::browser_activate,
            browser::commands::browser_cycle,
            browser::commands::browser_restore,
            browser::commands::browser_back,
            browser::commands::browser_forward,
            browser::commands::browser_reload,
            browser::commands::browser_stop,
            browser::commands::browser_set_bounds,
            browser::commands::browser_set_page_visible,
            browser::commands::browser_set_site_blocking,
            browser::commands::browser_open_held,
            browser::commands::browser_clear_held,
            browser::commands::browser_allow_http,
            browser::commands::browser_dismiss_http_warning,
            browser::commands::blocking_status,
            browser::commands::blocking_update,
            browser::commands::history_status,
            browser::commands::history_set_enabled,
            browser::commands::history_clear,
            browser::commands::history_list,
            browser::commands::history_remove,
            browser::commands::cookies_clear,
            browser::commands::bookmarks_list,
            browser::commands::bookmark_add,
            browser::commands::bookmark_remove,
            browser::commands::browser_suggest,
            capture::commands::capture_save,
            capture::commands::capture_jobs,
            capture::commands::capture_cancel,
            capture::commands::capture_clear,
            capture::commands::capture_tools,
            library::library_videos,
            library::library_rename,
            library::library_delete,
            library::playlists_list,
            library::playlist_create,
            library::playlist_rename,
            library::playlist_delete,
            library::playlist_add,
            library::playlist_remove,
            library::playlist_move,
            library::library_set_playing,
            library::selftest_note,
            extensions::extensions_list,
            extensions::extension_inspect,
            extensions::extension_install,
            extensions::extension_remove,
            extensions::extension_set_enabled,
            extensions::extension_call,
            sync::sharing_status,
            sync::sharing_start,
            sync::sharing_stop,
            sync::sharing_pair,
            sync::devices_remove,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Slate");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Destroys tabs and their working folder, removes an ephemeral session's folder,
            // and wipes keys before the process ends.
            browser::shutdown(app);
            app.state::<AppState>().lock();
            browser::finish_removals();
        }
    });
}
