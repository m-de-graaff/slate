use std::thread;
use std::time::Duration;

use tauri::{AppHandle, State};


use crate::error::AppError;
use crate::net::resolver::Dns;
use crate::net::{Net, NetworkStatus};
use crate::lockwatch;
use crate::session::ProfileInfo;
use crate::settings::Settings;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

/// Longest delay added after a wrong passcode, in seconds.
const MAX_BACKOFF_SECS: u64 = 10;

#[tauri::command]
pub fn session_status(state: State<'_, AppState>) -> CmdResult<Option<ProfileInfo>> {
    #[cfg(debug_assertions)]
    UI_STARTED.store(true, std::sync::atomic::Ordering::Relaxed);
    state.status()
}

// `async` attribute: key derivation takes ~0.1 s per profile and must not block the UI thread.
#[tauri::command(async)]
pub fn unlock(app: AppHandle, state: State<'_, AppState>, passcode: String) -> CmdResult<ProfileInfo> {
    crate::browser::shutdown(&app);
    let result = state.unlock(&passcode);
    if result.is_ok() {
        crate::scripts::opened(&app);
    }
    if matches!(result, Err(AppError::WrongPasscode)) {
        let delay = u64::from(state.failed_unlocks()).min(MAX_BACKOFF_SECS);
        thread::sleep(Duration::from_secs(delay));
    }
    result
}

/// The profiles to offer on the launch screen: their ids, oldest first. Names stay encrypted.
#[tauri::command]
pub fn list_profiles(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    state.profiles()
}

#[tauri::command(async)]
pub fn unlock_profile(app: AppHandle, state: State<'_, AppState>, id: String, passcode: String) -> CmdResult<ProfileInfo> {
    crate::browser::shutdown(&app);
    let result = state.unlock_profile(&id, &passcode);
    if result.is_ok() {
        crate::scripts::opened(&app);
    }
    if matches!(result, Err(AppError::WrongPasscode)) {
        let delay = u64::from(state.failed_unlocks()).min(MAX_BACKOFF_SECS);
        thread::sleep(Duration::from_secs(delay));
    }
    result
}

#[tauri::command(async)]
pub fn create_and_open_profile(app: AppHandle, state: State<'_, AppState>, passcode: String) -> CmdResult<ProfileInfo> {
    crate::browser::shutdown(&app);
    let result = state.create_and_open(&passcode);
    if result.is_ok() {
        crate::scripts::opened(&app);
    }
    result
}

#[tauri::command(async)]
pub fn start_ephemeral(app: AppHandle, state: State<'_, AppState>) -> CmdResult<ProfileInfo> {
    crate::browser::shutdown(&app);
    let result = state.start_ephemeral();
    if result.is_ok() {
        crate::scripts::opened(&app);
    }
    result
}

// `async` attribute: locking saves cookies first, which waits for WebView2 and cannot be done
// from inside a callback of the app's own UI.
#[tauri::command(async)]
pub fn lock(app: AppHandle) {
    lockwatch::lock_app(&app, false);
}

#[tauri::command(async)]
pub fn create_profile(state: State<'_, AppState>, passcode: String) -> CmdResult<()> {
    state.create_profile(&passcode)
}

#[tauri::command]
pub fn rename_profile(state: State<'_, AppState>, name: String) -> CmdResult<ProfileInfo> {
    state.with_session(|session| {
        session.rename(&name)?;
        Ok(session.info()?)
    })
}

#[tauri::command(async)]
pub fn change_passcode(
    state: State<'_, AppState>,
    old_passcode: String,
    new_passcode: String,
) -> CmdResult<()> {
    state.change_passcode(&old_passcode, &new_passcode)
}

#[tauri::command(async)]
pub fn delete_current_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    passcode: String,
) -> CmdResult<()> {
    state.with_session(|_| Ok(()))?;
    crate::browser::shutdown(&app);
    state.delete_current_profile(&passcode)
}

#[tauri::command(async)]
pub fn reset_everything(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    crate::browser::shutdown(&app);
    state.reset_everything()
}

#[tauri::command]
pub fn network_status(net: State<'_, Net>) -> NetworkStatus {
    net.status()
}

/// Changes who looks site names up, at once and for later runs.
#[tauri::command]
pub fn network_set_dns(net: State<'_, Net>, state: State<'_, AppState>, dns: String) -> CmdResult<NetworkStatus> {
    let choice = Dns::parse(&dns).ok_or_else(|| AppError::Internal("unknown dns choice".into()))?;
    state.update_settings(Settings { dns: choice.as_setting().to_string(), ..state.settings() })?;
    net.resolver().set_dns(choice);
    Ok(net.status())
}

/// Debug builds only: set once the app's own interface has made its first call.
#[cfg(debug_assertions)]
pub static UI_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

/// Chooses where address-bar searches go.
#[tauri::command]
pub fn set_search_engine(state: State<'_, AppState>, engine: String) -> CmdResult<Settings> {
    if !crate::browser::policy::SEARCH_ENGINES.iter().any(|(name, _)| *name == engine) {
        return Err(AppError::InvalidName);
    }
    state.update_settings(Settings { search: engine, ..state.settings() })?;
    Ok(state.settings())
}

/// Stops the panic key firing while a new one is being chosen, and starts it again.
#[tauri::command]
pub fn set_hotkey_paused(app: AppHandle, paused: bool) {
    crate::hotkey::set_paused(&app, paused);
}

#[tauri::command]
pub fn set_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> CmdResult<()> {
    // The general settings form does not own the DNS choice and may hold a stale copy of it.
    let current = state.settings();
    let settings = Settings { dns: current.dns, search: current.search, ..settings };
    let old_hotkey = state.settings().panic_hotkey;
    if settings.panic_hotkey != old_hotkey && crate::hotkey::apply(&app, &settings.panic_hotkey).is_err() {
        let _ = crate::hotkey::apply(&app, &old_hotkey);
        return Err(AppError::BadHotkey);
    }
    state.update_settings(settings)
}
