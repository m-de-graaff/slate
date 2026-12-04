//! The profile's saved videos: listing, playing, playlists. Saving them is `capture`.

pub use slate_core::playlists;
pub mod serve;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::State;

use crate::browser::unix_now;
use crate::capture::library::{self, Video};
use crate::error::AppError;
use crate::state::AppState;
use playlists::Playlist;

type CmdResult<T> = Result<T, AppError>;

/// The app's own player is playing. Watching counts as activity for the idle lock.
static PLAYING: AtomicBool = AtomicBool::new(false);

pub fn playing() -> bool {
    PLAYING.load(Ordering::Relaxed)
}

pub fn stop_playing() {
    PLAYING.store(false, Ordering::Relaxed);
}

/// A title or playlist name as stored: trimmed, 1 to 200 characters.
fn clean_name(name: &str) -> CmdResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(AppError::InvalidName);
    }
    Ok(name.to_string())
}

#[tauri::command]
pub fn library_videos(state: State<'_, AppState>) -> CmdResult<Vec<Video>> {
    state.with_session(|session| Ok(library::list(session.db())?))
}

#[tauri::command]
pub fn library_rename(state: State<'_, AppState>, id: i64, title: String) -> CmdResult<Vec<Video>> {
    let title = clean_name(&title)?;
    state.with_session(|session| {
        library::rename(session.db(), id, &title)?;
        Ok(library::list(session.db())?)
    })
}

/// Deletes the video, its blobs and its places in playlists.
#[tauri::command]
pub fn library_delete(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<Video>> {
    state.with_session(|session| {
        playlists::forget_video(session.db(), id)?;
        slate_core::scripts::detach(session.db(), id)?;
        if let Some(stored) = library::remove(session.db(), id)? {
            let _ = session.media().delete(&stored.blob);
            if let Some(thumb) = &stored.thumb {
                let _ = session.media().delete(thumb);
            }
        }
        Ok(library::list(session.db())?)
    })
}

#[tauri::command]
pub fn playlists_list(state: State<'_, AppState>) -> CmdResult<Vec<Playlist>> {
    state.with_session(|session| Ok(playlists::list(session.db())?))
}

#[tauri::command]
pub fn playlist_create(state: State<'_, AppState>, name: String) -> CmdResult<Vec<Playlist>> {
    let name = clean_name(&name)?;
    state.with_session(|session| {
        playlists::create(session.db(), &name, unix_now())?;
        Ok(playlists::list(session.db())?)
    })
}

#[tauri::command]
pub fn playlist_rename(state: State<'_, AppState>, id: i64, name: String) -> CmdResult<Vec<Playlist>> {
    let name = clean_name(&name)?;
    state.with_session(|session| {
        playlists::rename(session.db(), id, &name)?;
        Ok(playlists::list(session.db())?)
    })
}

#[tauri::command]
pub fn playlist_delete(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<Playlist>> {
    state.with_session(|session| {
        playlists::delete(session.db(), id)?;
        Ok(playlists::list(session.db())?)
    })
}

#[tauri::command]
pub fn playlist_add(state: State<'_, AppState>, id: i64, video: i64) -> CmdResult<Vec<Playlist>> {
    state.with_session(|session| {
        playlists::add(session.db(), id, video)?;
        Ok(playlists::list(session.db())?)
    })
}

#[tauri::command]
pub fn playlist_remove(state: State<'_, AppState>, id: i64, video: i64) -> CmdResult<Vec<Playlist>> {
    state.with_session(|session| {
        playlists::remove(session.db(), id, video)?;
        Ok(playlists::list(session.db())?)
    })
}

#[tauri::command]
pub fn playlist_move(state: State<'_, AppState>, id: i64, video: i64, to: usize) -> CmdResult<Vec<Playlist>> {
    state.with_session(|session| {
        playlists::move_to(session.db(), id, video, to)?;
        Ok(playlists::list(session.db())?)
    })
}

#[tauri::command]
pub fn library_set_playing(playing: bool) {
    PLAYING.store(playing, Ordering::Relaxed);
}

/// Debug builds only: what the self-test's script in the app's window reported.
pub static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Lets a script the self-test runs in the app's window report back. Does nothing in a
/// release build.
#[tauri::command]
pub fn selftest_note(note: String) {
    if cfg!(debug_assertions) && std::env::var_os("SLATE_SELFTEST").is_some() {
        NOTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(note);
    }
}
