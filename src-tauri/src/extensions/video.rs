//! The video clock block: which video plays in front (a tab's or the player's) and where it is.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.video`); every call needs ``video-clock``.
//! Not built yet: this is the shape the rest of the app relies on.

use serde_json::Value;
use slate_core::extensions::{Installed, Permission};
use tauri::AppHandle;

use crate::error::AppError;

/// Answers `method` (one of `video.*`) for extension `ext`.
pub fn call(_app: &AppHandle, ext: &Installed, _method: &str, _args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::VideoClock) {
        return Err(AppError::NotAllowed);
    }
    Err(AppError::NotAllowed)
}

/// Lets go of what extension `id` holds here, or of everything when `None`.
pub fn stop(_app: &AppHandle, _id: Option<&str>) {}

/// The app's own player says where its video is: the same clock a tab's video is read for.
/// `video` is the library video playing, or `None` once the player has closed. Called by the
/// player on play, pause, seek, rate change and a few times a second while playing.
#[tauri::command]
pub fn extension_player_clock(_app: AppHandle, _video: Option<i64>, _title: String, _time_ms: f64, _playing: bool, _rate: f64) {}
