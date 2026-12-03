use tauri::{AppHandle, State};

use crate::browser::places::{self, Bookmark, Suggestion, Visit};
use crate::browser::{self, BlockingStatus, Browser, BrowserSnapshot, HistoryStatus};
use crate::error::AppError;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

fn require_session(state: &AppState) -> CmdResult<()> {
    state.with_session(|_| Ok(()))
}

#[tauri::command]
pub fn browser_tabs(browser: State<'_, Browser>) -> BrowserSnapshot {
    browser.full_snapshot()
}

// `async` attribute (here and on `browser_navigate`): a plain command runs on the main thread
// inside the app UI's own WebView2 callback, and a page cannot be created there, because
// WebView2 delivers no completion while one of its callbacks is on the stack. A worker thread
// reaches the main thread through `on_main` instead.
#[tauri::command(async)]
pub fn browser_open(
    app: AppHandle,
    state: State<'_, AppState>,
    input: Option<String>,
) -> CmdResult<u32> {
    require_session(&state)?;
    browser::open_tab(&app, input.as_deref(), true)
}

#[tauri::command(async)]
pub fn browser_navigate(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u32,
    input: String,
) -> CmdResult<()> {
    require_session(&state)?;
    browser::navigate(&app, id, &input)
}

#[tauri::command]
pub fn browser_set_site_blocking(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u32,
    enabled: bool,
) -> CmdResult<()> {
    require_session(&state)?;
    browser::set_site_blocking(&app, id, enabled)
}

// `async` for the reason given above `browser_open`.
#[tauri::command(async)]
pub fn browser_open_held(app: AppHandle, state: State<'_, AppState>, url: String) -> CmdResult<u32> {
    require_session(&state)?;
    browser::open_held(&app, &url)
}

#[tauri::command]
pub fn browser_clear_held(app: AppHandle) {
    browser::clear_held(&app);
}

#[tauri::command(async)]
pub fn browser_allow_http(app: AppHandle, state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    require_session(&state)?;
    browser::allow_http(&app, id)
}

#[tauri::command]
pub fn browser_dismiss_http_warning(app: AppHandle, id: u32) {
    browser::dismiss_http_warning(&app, id);
}

#[tauri::command]
pub fn blocking_status(app: AppHandle) -> BlockingStatus {
    browser::blocking_status(&app)
}

// `async`: this downloads and parses, which must not happen on the main thread.
#[tauri::command(async)]
pub fn blocking_update(app: AppHandle, state: State<'_, AppState>) -> CmdResult<BlockingStatus> {
    require_session(&state)?;
    browser::update_lists(&app)
}

// `async`: closing the last live tab saves cookies first; see `lock`.
#[tauri::command(async)]
pub fn browser_close(app: AppHandle, id: u32) {
    browser::close_tab(&app, id);
}

// `async`: showing a restored tab creates its page.
#[tauri::command(async)]
pub fn browser_activate(app: AppHandle, id: u32) {
    browser::activate_tab(&app, id);
}

// `async`: showing a restored tab creates its page.
#[tauri::command(async)]
pub fn browser_cycle(app: AppHandle, forward: bool) {
    browser::cycle(&app, forward);
}

#[tauri::command(async)]
pub fn browser_restore(app: AppHandle) -> CmdResult<BrowserSnapshot> {
    browser::restore_session(&app)
}

#[tauri::command]
pub fn browser_back(app: AppHandle, id: u32) {
    browser::history(&app, id, "back");
}

#[tauri::command]
pub fn browser_forward(app: AppHandle, id: u32) {
    browser::history(&app, id, "forward");
}

#[tauri::command]
pub fn browser_reload(app: AppHandle, id: u32) {
    browser::history(&app, id, "reload");
}

#[tauri::command]
pub fn browser_stop(app: AppHandle, id: u32) {
    browser::history(&app, id, "stop");
}

#[tauri::command]
pub fn browser_set_bounds(app: AppHandle, x: f64, y: f64, width: f64, height: f64) {
    browser::set_bounds(&app, x, y, width, height);
}

#[tauri::command]
pub fn browser_set_page_visible(app: AppHandle, visible: bool) {
    browser::set_page_visible(&app, visible);
}

#[tauri::command]
pub fn history_status(app: AppHandle) -> CmdResult<HistoryStatus> {
    browser::history_status(&app)
}

#[tauri::command]
pub fn history_set_enabled(app: AppHandle, enabled: bool) -> CmdResult<HistoryStatus> {
    browser::set_history_enabled(&app, enabled)
}

#[tauri::command]
pub fn history_clear(app: AppHandle) -> CmdResult<HistoryStatus> {
    browser::clear_history(&app)
}

/// Visited pages for the history page: newest first, at most 500.
#[tauri::command]
pub fn history_list(state: State<'_, AppState>, text: String) -> CmdResult<Vec<Visit>> {
    state.with_session(|session| Ok(places::visits(session.db(), &text, 500)?))
}

#[tauri::command]
pub fn history_remove(state: State<'_, AppState>, url: String) -> CmdResult<()> {
    state.with_session(|session| Ok(places::remove_visit(session.db(), &url)?))
}

#[tauri::command]
pub fn cookies_clear(app: AppHandle) -> CmdResult<()> {
    browser::clear_cookies(&app)
}

#[tauri::command]
pub fn bookmarks_list(app: AppHandle) -> CmdResult<Vec<Bookmark>> {
    browser::bookmarks(&app)
}

#[tauri::command]
pub fn bookmark_add(app: AppHandle, url: String, title: String) -> CmdResult<Vec<Bookmark>> {
    browser::add_bookmark(&app, &url, &title)
}

#[tauri::command]
pub fn bookmark_remove(app: AppHandle, url: String) -> CmdResult<Vec<Bookmark>> {
    browser::remove_bookmark(&app, &url)
}

#[tauri::command]
pub fn browser_suggest(app: AppHandle, text: String) -> CmdResult<Vec<Suggestion>> {
    browser::suggest(&app, &text)
}
