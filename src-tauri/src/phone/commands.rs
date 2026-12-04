//! The `phone_*` commands of `src/mobile/api.ts`. Each runs off the main thread: unlocking
//! derives a key for a second or so, and the desktop may take as long to answer.

use tauri::{AppHandle, State};

use super::{emit_progress, Desktop, Library, Phone, PhoneResult, PhoneSettings, Status};
use slate_core::playlists::Playlist;

#[tauri::command(async)]
pub fn phone_status(phone: State<'_, Phone>) -> PhoneResult<Status> {
    phone.status()
}

#[tauri::command(async)]
pub fn phone_create(phone: State<'_, Phone>, passcode: String) -> PhoneResult<()> {
    phone.create(&passcode)
}

#[tauri::command(async)]
pub fn phone_unlock(phone: State<'_, Phone>, passcode: String) -> PhoneResult<bool> {
    phone.unlock(&passcode)
}

#[tauri::command(async)]
pub fn phone_lock(phone: State<'_, Phone>) -> PhoneResult<()> {
    phone.close();
    Ok(())
}

#[tauri::command(async)]
pub fn phone_pair(phone: State<'_, Phone>, code: String) -> PhoneResult<Desktop> {
    phone.pair(&code)
}

#[tauri::command(async)]
pub fn phone_forget(phone: State<'_, Phone>) -> PhoneResult<()> {
    phone.forget()
}

#[tauri::command(async)]
pub fn phone_videos(phone: State<'_, Phone>) -> PhoneResult<Library> {
    phone.videos()
}

#[tauri::command(async)]
pub fn phone_playlists(phone: State<'_, Phone>) -> PhoneResult<Vec<Playlist>> {
    phone.playlists()
}

#[tauri::command(async)]
pub fn phone_keep(app: AppHandle, phone: State<'_, Phone>, id: i64) -> PhoneResult<()> {
    let result = phone.keep(id, |progress| emit_progress(&app, id, progress));
    if result.is_err() {
        // Tells the row to stop showing progress.
        emit_progress(&app, id, 1.0);
    }
    result
}

#[tauri::command(async)]
pub fn phone_drop(phone: State<'_, Phone>, id: i64) -> PhoneResult<()> {
    phone.drop_copy(id)
}

#[tauri::command(async)]
pub fn phone_copies_delete(phone: State<'_, Phone>) -> PhoneResult<usize> {
    phone.delete_copies()
}

#[tauri::command(async)]
pub fn phone_settings(phone: State<'_, Phone>) -> PhoneResult<PhoneSettings> {
    phone.settings()
}

#[tauri::command(async)]
pub fn phone_set_settings(phone: State<'_, Phone>, settings: PhoneSettings) -> PhoneResult<PhoneSettings> {
    phone.set_settings(settings)
}

#[tauri::command(async)]
pub fn phone_change_passcode(phone: State<'_, Phone>, old: String, next: String) -> PhoneResult<bool> {
    phone.change_passcode(&old, &next)
}
