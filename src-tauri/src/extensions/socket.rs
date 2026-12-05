//! The local socket block: a web socket to a program on this computer, and nowhere else.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.socket`); every call needs ``local-socket``.
//! Not built yet: this is the shape the rest of the app relies on.

use serde_json::Value;
use slate_core::extensions::{Installed, Permission};
use tauri::AppHandle;

use crate::error::AppError;

/// Answers `method` (one of `socket.*`) for extension `ext`.
pub fn call(_app: &AppHandle, ext: &Installed, _method: &str, _args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::LocalSocket) {
        return Err(AppError::NotAllowed);
    }
    Err(AppError::NotAllowed)
}

/// Lets go of what extension `id` holds here, or of everything when `None`.
pub fn stop(_app: &AppHandle, _id: Option<&str>) {}
