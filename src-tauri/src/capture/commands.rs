use tauri::{AppHandle, State};

use crate::capture::tools::{self, ToolsStatus};
use crate::capture::{self, JobInfo, Jobs};
use crate::error::AppError;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

/// Saves the address `url` that tab `tab` loaded, or with no `url` asks yt-dlp to find the
/// page's video. `async`: reading the session's cookies waits for the main thread.
#[tauri::command(async)]
pub fn capture_save(app: AppHandle, state: State<'_, AppState>, tab: u32, url: Option<String>, with_script: Option<bool>) -> CmdResult<u32> {
    state.with_session(|_| Ok(()))?;
    capture::save_from_tab_with(&app, tab, url.as_deref(), with_script.unwrap_or(true))
}

#[tauri::command]
pub fn capture_jobs(jobs: State<'_, Jobs>) -> Vec<JobInfo> {
    jobs.list()
}

#[tauri::command]
pub fn capture_cancel(jobs: State<'_, Jobs>, id: u32) {
    jobs.cancel(id);
}

#[tauri::command]
pub fn capture_clear(app: AppHandle, jobs: State<'_, Jobs>) {
    jobs.clear_finished(&app);
}

/// `async`: looks through every folder on `PATH`.
#[tauri::command(async)]
pub fn capture_tools(jobs: State<'_, Jobs>) -> ToolsStatus {
    tools::status(jobs.tools_dir())
}
