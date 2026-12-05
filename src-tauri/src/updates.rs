//! Updates for the desktop app: a newer installer, signed with Slate's own key, fetched and run.
//!
//! Slate asks for a newer version only when Check for updates is pressed in Settings → About;
//! it never asks on its own. The request goes to this repository's releases on GitHub, at the
//! endpoint in tauri.conf.json. How a release is made is in
//! docs/plans/2026-12-04-auto-updates.md.

use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

use crate::error::AppError;
use crate::lockwatch;

/// Whether Slate can look for updates. `false` builds an app that never makes the request.
pub const ENABLED: bool = true;

#[derive(Debug, Serialize, PartialEq)]
pub struct UpdateStatus {
    /// This build's version.
    pub version: String,
    pub enabled: bool,
}

/// A newer version, ready to install.
#[derive(Debug, Serialize, PartialEq)]
pub struct Available {
    pub version: String,
    pub notes: Option<String>,
}

#[tauri::command]
pub fn update_status(app: AppHandle) -> UpdateStatus {
    UpdateStatus { version: app.package_info().version.to_string(), enabled: ENABLED }
}

/// Asks for a newer version. `None`: this one is the newest.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<Available>, AppError> {
    if !ENABLED {
        return Err(AppError::UpdatesOff);
    }
    let update = app.updater().map_err(not_reached)?.check().await.map_err(not_reached)?;
    Ok(update.map(|u| Available { version: u.version, notes: u.body }))
}

/// Downloads the newer version, checks its signature, locks the vault and runs the installer.
/// On Windows the installer closes Slate itself; elsewhere Slate restarts.
#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), AppError> {
    if !ENABLED {
        return Err(AppError::UpdatesOff);
    }
    let Some(update) = app.updater().map_err(not_reached)?.check().await.map_err(not_reached)? else {
        return Ok(());
    };
    // The signature is checked as part of the download; nothing unsigned is run.
    let bytes = update.download(|_, _| {}, || {}).await.map_err(not_installed)?;
    // Everything is locked and closed before the installer replaces the app.
    lockwatch::lock_app(&app, false);
    update.install(bytes).map_err(not_installed)?;
    app.restart();
}

fn not_reached(e: impl std::fmt::Display) -> AppError {
    eprintln!("update check: {e}");
    AppError::UpdateUnreachable
}

fn not_installed(e: impl std::fmt::Display) -> AppError {
    eprintln!("update install: {e}");
    AppError::UpdateNotInstalled
}
