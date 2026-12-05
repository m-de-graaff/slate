//! The stored scripts block: the scripts the profile keeps for its videos and pages, in their present tables.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.stored`); every call needs ``stored-scripts``.
//! Not built yet: this is the shape the rest of the app relies on.

use serde_json::Value;
use slate_core::extensions::{Installed, Permission};
use tauri::AppHandle;

use crate::error::AppError;

/// Answers `method` (one of `stored.*`) for extension `ext`.
pub fn call(_app: &AppHandle, ext: &Installed, _method: &str, _args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::StoredScripts) {
        return Err(AppError::NotAllowed);
    }
    Err(AppError::NotAllowed)
}
