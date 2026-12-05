//! The files block: reads files of the kinds an extension has `files:<ext>` for, in folders
//! the user named in its settings. Nothing else in those folders, and nothing outside them.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.files`).
//! Not built yet: this is the shape the rest of the app relies on.

use serde_json::Value;
use slate_core::extensions::{Installed, Permission};
use tauri::AppHandle;

use crate::error::AppError;

/// Answers `method` (one of `files.*`) for extension `ext`.
pub fn call(_app: &AppHandle, ext: &Installed, _method: &str, _args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.permissions().iter().any(|p| matches!(p, Permission::Files(_))) {
        return Err(AppError::NotAllowed);
    }
    Err(AppError::NotAllowed)
}
