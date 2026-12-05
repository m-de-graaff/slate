//! Scripts for videos, as far as the app itself goes: marks on the video links of web pages
//! that have a script (`marks`, from the user's folder in `folder` and from looking online in
//! `online`), making a script from a library video's motion (`make`), and the Library's own
//! commands for the scripts attached to its videos and kept in the vault. Playing a script on a
//! device is the Sync extension's work (`extensions/sync`); nothing here drives one.

pub mod folder;
pub mod make;
pub mod marks;
pub mod online;

use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use slate_core::kept;
use slate_core::motion::{Region, Tuning};
use slate_core::scripts::{self, Attached, PageScript};
use tauri::{AppHandle, Manager, State};

use crate::error::AppError;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

/// The user's choices about marks, kept in the profile's encrypted database: they say what the
/// app is used for, so they never go in the plain settings file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkPrefs {
    /// A folder of the user's own scripts, searched by name. Empty for none.
    pub folder: String,
    /// Badge video links on web pages that have a script.
    pub mark_pages: bool,
    /// Look the videos on a page up online by their titles. Off unless the user turns it on.
    pub online: bool,
}

impl MarkPrefs {
    /// Marks are on, and there is something to mark from.
    fn marking(&self) -> bool {
        self.mark_pages && (self.online || !self.folder.trim().is_empty())
    }
}

/// Where the choices are stored. The name is from when device sync was built in: the entry
/// also holds what that stored (the Intiface address, timing, range), which the Sync extension
/// takes over once (`stored.formerSettings`), so it is written back with those left as they are.
const PREFS_KEY: &str = "haptics";

pub struct Scripts {
    prefs: Mutex<MarkPrefs>,
    making: make::Making,
    folder: folder::Folder,
    marks: marks::Marks,
    online: online::Online,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Default for Scripts {
    fn default() -> Self {
        Self {
            prefs: Mutex::new(MarkPrefs::default()),
            making: make::Making::default(),
            folder: folder::Folder::default(),
            marks: marks::Marks::default(),
            online: online::Online::default(),
        }
    }
}

impl Scripts {
    /// Forgets everything of the open profile: the script being made, the folder's index, the
    /// marks, what was looked up, and the choices. On lock and panic.
    pub fn shut(&self) {
        self.making.clear();
        self.folder.clear();
        self.marks.clear();
        self.online.clear();
        *lock(&self.prefs) = MarkPrefs::default();
    }
}

fn load_prefs(state: &AppState) -> MarkPrefs {
    state
        .with_session(|session| Ok(slate_core::db::get_meta(session.db(), PREFS_KEY)?))
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// `prefs` written into what is `stored` under the key, leaving every other entry there alone.
fn merged(stored: Option<&str>, prefs: &MarkPrefs) -> String {
    let mut all = stored.and_then(|text| serde_json::from_str::<Value>(text).ok()).filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
    all["folder"] = Value::from(prefs.folder.clone());
    all["mark_pages"] = Value::from(prefs.mark_pages);
    all["online"] = Value::from(prefs.online);
    all.to_string()
}

fn save_prefs(state: &AppState, prefs: &MarkPrefs) -> CmdResult<()> {
    state.with_session(|session| {
        let stored = slate_core::db::get_meta(session.db(), PREFS_KEY)?;
        Ok(slate_core::db::set_meta(session.db(), PREFS_KEY, &merged(stored.as_deref(), prefs))?)
    })
}

/// Right after a profile opens: its marks take effect at once, not only once the settings
/// screen has been opened.
pub fn opened(app: &AppHandle) {
    let prefs = load_prefs(&app.state::<AppState>());
    *lock(&app.state::<Scripts>().prefs) = prefs.clone();
    if prefs.marking() {
        marks::Marks::start(app);
    }
}

/// The choices about marks, for Settings.
#[tauri::command]
pub fn marks_prefs(app: AppHandle, ours: State<'_, Scripts>, state: State<'_, AppState>) -> CmdResult<MarkPrefs> {
    state.with_session(|_| Ok(()))?;
    let prefs = load_prefs(&state);
    *lock(&ours.prefs) = prefs.clone();
    if prefs.marking() {
        marks::Marks::start(&app);
    }
    Ok(prefs)
}

#[tauri::command]
pub fn marks_set_prefs(app: AppHandle, ours: State<'_, Scripts>, state: State<'_, AppState>, prefs: MarkPrefs) -> CmdResult<MarkPrefs> {
    save_prefs(&state, &prefs)?;
    ours.folder.clear();
    *lock(&ours.prefs) = prefs.clone();
    if prefs.marking() {
        marks::Marks::start(&app);
    }
    Ok(prefs)
}

#[tauri::command]
pub fn scripts_list(state: State<'_, AppState>) -> CmdResult<Vec<Attached>> {
    state.with_session(|session| Ok(scripts::list(session.db())?))
}

/// Attaches a funscript's text to a library video. `None` if it is not a funscript.
#[tauri::command]
pub fn script_attach(state: State<'_, AppState>, video: i64, name: String, text: String) -> CmdResult<Option<Attached>> {
    if text.len() > 32 * 1024 * 1024 {
        return Ok(None);
    }
    let name: String = name.trim().chars().take(200).collect();
    state.with_session(|session| Ok(scripts::attach(session.db(), video, &name, &text)?))
}

#[tauri::command]
pub fn script_detach(state: State<'_, AppState>, video: i64) -> CmdResult<()> {
    state.with_session(|session| Ok(scripts::detach(session.db(), video)?))
}

/// The part of the frame to follow, as shares of its width and height (0 to 1).
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    /// In the frame units of `slate_core::motion`.
    fn region(self) -> Region {
        let size = slate_core::motion::SIZE as f32;
        let at = |share: f32| (share.clamp(0.0, 1.0) * size).round() as usize;
        let (x, y) = (at(self.x), at(self.y));
        Region { x, y, width: at(self.width).min(slate_core::motion::SIZE - x), height: at(self.height).min(slate_core::motion::SIZE - y) }
    }
}

/// Starts making a script for library video `video` from its motion, in `area` of the frame
/// or the whole of it.
#[tauri::command]
pub fn script_make(app: AppHandle, state: State<'_, AppState>, video: i64, area: Option<Area>) -> CmdResult<make::MakeStatus> {
    state.with_session(|_| Ok(()))?;
    Ok(app.state::<Scripts>().making.start(&app, video, area.map_or(Region::WHOLE, Area::region)))
}

/// How the user tuned a made script: each from 0 to 1.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct TuningArg {
    pub strength: f32,
    pub detail: f32,
    pub smoothness: f32,
}

impl From<TuningArg> for Tuning {
    fn from(arg: TuningArg) -> Tuning {
        Tuning {
            strength: arg.strength.clamp(0.0, 1.0),
            detail: arg.detail.clamp(0.02, 1.0),
            // Up to half a second either side.
            smoothness: (arg.smoothness.clamp(0.0, 1.0) * 12.0).round() as usize,
        }
    }
}

/// The last made script shaped again, for the player to draw.
#[tauri::command]
pub fn script_shape(ours: State<'_, Scripts>, tuning: TuningArg) -> Option<make::Shaped> {
    ours.making.shape(tuning.into())
}

/// The last made script as shaped, as a `.funscript` file's text, without attaching it: the
/// player hands it to the Sync extension, which plays it on the device before it is kept.
#[derive(Serialize)]
pub struct MadeScript {
    pub video: i64,
    pub name: &'static str,
    pub text: String,
}

/// None if the script was forgotten (the app locked since it was made).
#[tauri::command]
pub fn script_made_text(ours: State<'_, Scripts>, tuning: TuningArg) -> Option<MadeScript> {
    let (video, actions) = ours.making.shaped_actions(tuning.into())?;
    Some(MadeScript { video, name: make::MADE_NAME, text: make::funscript(&actions) })
}

/// Attaches the last made script as shaped, in place of the one made first.
#[tauri::command]
pub fn script_keep(app: AppHandle, state: State<'_, AppState>, tuning: TuningArg) -> CmdResult<usize> {
    state.with_session(|_| Ok(()))?;
    app.state::<Scripts>().making.keep(&app, tuning.into()).map_err(AppError::Internal)
}

/// The script being made, or the last one made, if any.
#[tauri::command]
pub fn script_make_status(ours: State<'_, Scripts>) -> Option<make::MakeStatus> {
    ours.making.status()
}

#[tauri::command]
pub fn script_make_cancel(ours: State<'_, Scripts>) {
    ours.making.cancel();
}

/// How many scripts the user's folder holds.
#[tauri::command]
pub async fn scripts_folder_count(app: AppHandle) -> CmdResult<usize> {
    let prefs = load_prefs(&app.state::<AppState>());
    tauri::async_runtime::spawn_blocking(move || app.state::<Scripts>().folder.entries(&prefs.folder).len())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))
}

/// Reads the script index from the profile the first time, and keeps what lookups have added
/// to it since. Not for the main thread.
pub(crate) fn sync_index(app: &AppHandle) {
    let state = app.state::<AppState>();
    let online = &app.state::<Scripts>().online;
    if !online.index_loaded() {
        if let Ok(seen) = state.with_session(|session| Ok(slate_core::scriptindex::all(session.db())?)) {
            online.load_index(seen);
        }
    }
    let unsaved = online.take_unsaved();
    if !unsaved.is_empty() {
        let now = crate::browser::unix_now();
        let _ = state.with_session(|session| Ok(slate_core::scriptindex::add(session.db(), &unsaved, now)?));
    }
}

/// The user's EroScripts sign-in in the app's browser, if they are signed in there. Read at
/// most once a minute. Not for the main thread.
pub(crate) fn eroscripts_session(app: &AppHandle) -> Option<online::EroSession> {
    app.state::<Scripts>().online.session(|| {
        let cookies = crate::browser::session_cookies(app)?;
        let cookie = crate::capture::detect::cookies_for(&cookies, online::EROSCRIPTS, crate::browser::unix_now())?;
        online::signed_in(&cookie).then(|| online::EroSession { cookie, agent: crate::capture::user_agent() })
    })
}

/// Whether looking online is on, and whether EroScripts is searched too.
#[derive(Serialize)]
pub struct OnlineStatus {
    pub on: bool,
    /// Signed in to EroScripts in the app's browser: it is searched with that sign-in.
    pub eroscripts: bool,
    /// What the last EroScripts lookup did, if one was made.
    pub note: Option<String>,
}

#[tauri::command]
pub async fn script_online_status(app: AppHandle) -> CmdResult<OnlineStatus> {
    let on = load_prefs(&app.state::<AppState>()).online;
    let (eroscripts, note) = tauri::async_runtime::spawn_blocking(move || (eroscripts_session(&app).is_some(), app.state::<Scripts>().online.eroscripts_note()))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(OnlineStatus { on, eroscripts, note })
}

/// A file name made of `name` that Windows accepts, ending in `.funscript`.
fn file_name(name: &str) -> String {
    let stem = name.trim().strip_suffix(".funscript").unwrap_or(name.trim());
    let clean: String = stem
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(120)
        .collect();
    let clean = clean.trim_matches([' ', '.']);
    format!("{}.funscript", if clean.is_empty() { "script" } else { clean })
}

/// The scripts kept in the vault, newest first.
#[tauri::command]
pub fn scripts_kept(state: State<'_, AppState>) -> CmdResult<Vec<kept::Kept>> {
    state.with_session(|session| Ok(kept::list(session.db())?))
}

#[tauri::command]
pub fn script_kept_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.with_session(|session| Ok(kept::delete(session.db(), id)?))
}

/// Attaches kept script `id` to library video `video`. False if it is gone or not a script.
#[tauri::command(async)]
pub fn script_kept_attach(app: AppHandle, id: i64, video: i64) -> CmdResult<bool> {
    app.state::<AppState>().with_session(|session| {
        let Some((name, text)) = kept::text(session.db(), id)? else { return Ok(false) };
        let name: String = name.trim().chars().take(200).collect();
        Ok(scripts::attach(session.db(), video, &name, &text)?.is_some())
    })
}

/// Writes kept script `id` to the Downloads folder, outside the vault. Its path.
#[tauri::command(async)]
pub fn script_kept_export(app: AppHandle, id: i64) -> CmdResult<Option<String>> {
    let found = app.state::<AppState>().with_session(|session| Ok(kept::text(session.db(), id)?))?;
    let Some((name, text)) = found else { return Ok(None) };
    write_download(&app, &name, &text).map(Some)
}

/// Writes a script to the Downloads folder, next to any file of the same name rather than over
/// it. Its path.
fn write_download(app: &AppHandle, name: &str, text: &str) -> CmdResult<String> {
    let folder = app.path().download_dir().map_err(|e| AppError::Internal(e.to_string()))?;
    let wanted = file_name(name);
    let stem = wanted.trim_end_matches(".funscript").to_string();
    let mut path = folder.join(&wanted);
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = folder.join(format!("{stem} ({n}).funscript"));
    }
    std::fs::write(&path, text).map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(path.to_string_lossy().into_owned())
}

/// For the developer's control channel: the marks on the page of tab `tab`, and how looking
/// online stands.
#[cfg(debug_assertions)]
pub fn dev_report(app: &AppHandle, tab: u32) -> serde_json::Value {
    let ours = app.state::<Scripts>();
    serde_json::json!({
        "marks": marks_of(app, tab),
        "signed_in_eroscripts": eroscripts_session(app).is_some(),
        "note": ours.online.eroscripts_note(),
        "indexed": ours.online.index_size(),
    })
}

/// For the developer's control channel: forgets this session's answers, so the next lookup
/// asks again (the kept index stays).
#[cfg(debug_assertions)]
pub fn dev_forget(app: &AppHandle) {
    app.state::<Scripts>().online.forget_answers();
}

/// For the developer's control channel: a lookup as marking a page makes it.
#[cfg(debug_assertions)]
pub fn dev_lookup(app: &AppHandle, title: &str, page: Option<&str>, thorough: bool) -> serde_json::Value {
    let proxy_url = app.state::<crate::net::Net>().proxy_url();
    let ero = eroscripts_session(app);
    sync_index(app);
    let started = Instant::now();
    let ours = app.state::<Scripts>();
    let found = ours.online.lookup(&proxy_url, ero.as_ref(), title, page, thorough);
    let took_ms = started.elapsed().as_millis() as u64;
    sync_index(app);
    serde_json::json!({
        "found": found.as_deref().ok(),
        "error": found.as_ref().err(),
        "took_ms": took_ms,
        "signed_in_eroscripts": ero.is_some(),
        "note": ours.online.eroscripts_note(),
        "indexed": ours.online.index_size(),
    })
}

/// The marks on the page a tab shows, for the toolbar's count and the marks bar.
#[derive(Serialize)]
pub struct PageMarks {
    /// Video links marked on the page as having a script.
    pub marked: usize,
    /// True while the page shows only those.
    pub only_marked: bool,
    /// Video links seen on the page, and how many of them were looked up online. Many links
    /// make it a list of videos rather than one video's page.
    pub links: usize,
    pub checked: usize,
    /// Links still to be looked up.
    pub pending: usize,
    /// Links on pages are being marked: the user turned marks on, with a folder or looking
    /// online to mark them from.
    pub marking: bool,
    /// Looking online is on.
    pub online: bool,
}

fn marks_of(app: &AppHandle, id: u32) -> PageMarks {
    let ours = app.state::<Scripts>();
    let page = web_page(app, id).map(|url| scripts::page_key(&url)).unwrap_or_default();
    let marks = ours.marks.of(id, &page).unwrap_or_default();
    let prefs = lock(&ours.prefs).clone();
    PageMarks {
        links: marks.links,
        checked: marks.checked,
        pending: marks.pending(),
        marking: prefs.marking(),
        online: prefs.online,
        marked: marks.count,
        only_marked: marks.only,
    }
}

/// The page that tab `id` shows, if it is a web page.
fn web_page(app: &AppHandle, id: u32) -> Option<String> {
    crate::browser::tab_url(app, id).filter(|url| url.starts_with("https://") || url.starts_with("http://"))
}

#[tauri::command]
pub fn page_marks(app: AppHandle, tab: u32) -> PageMarks {
    marks_of(&app, tab)
}

/// Shows only the videos marked as having a script on the page tab `tab` shows, or all again.
#[tauri::command]
pub fn page_marks_only(app: AppHandle, tab: u32, only: bool) -> PageMarks {
    let url = web_page(&app, tab).unwrap_or_default();
    app.state::<Scripts>().marks.set_only(&app, tab, &scripts::page_key(&url), only);
    marks_of(&app, tab)
}

/// The script remembered for the page tab `tab` shows, if any: Downloads offers to save it
/// with the page's video.
#[tauri::command]
pub fn page_script(app: AppHandle, state: State<'_, AppState>, tab: u32) -> CmdResult<Option<PageScript>> {
    let Some(url) = web_page(&app, tab) else { return Ok(None) };
    Ok(state.with_session(|session| Ok(scripts::get_page(session.db(), &url)?))?.map(|(info, _)| info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exported_script_gets_a_name_windows_accepts() {
        assert_eq!(file_name("Bratty Sis - Lana Rhoades.funscript"), "Bratty Sis - Lana Rhoades.funscript");
        assert_eq!(file_name(r"a\b/c:d*e?.funscript"), "a_b_c_d_e_.funscript");
        assert_eq!(file_name("  ...  "), "script.funscript");
        assert_eq!(file_name("scene"), "scene.funscript");
    }

    #[test]
    fn saving_the_marks_choices_leaves_what_device_sync_stored_for_the_extension() {
        let stored = r#"{"address":"ws://127.0.0.1:12345","offset_ms":-40,"low":10,"high":90,"folder":"D:\\old","mark_pages":false,"online":false,"bluetooth":true}"#;
        let prefs = MarkPrefs { folder: "D:\\scripts".into(), mark_pages: true, online: true };
        let all: Value = serde_json::from_str(&merged(Some(stored), &prefs)).unwrap();
        assert_eq!(all["offset_ms"], -40);
        assert_eq!(all["address"], "ws://127.0.0.1:12345");
        assert_eq!(all["bluetooth"], true);
        assert_eq!(serde_json::from_value::<MarkPrefs>(all).unwrap(), prefs);
    }

    #[test]
    fn the_marks_choices_are_stored_afresh_where_nothing_usable_was() {
        let prefs = MarkPrefs { folder: String::new(), mark_pages: true, online: true };
        for stored in [None, Some("not json"), Some("[1, 2]")] {
            assert_eq!(serde_json::from_str::<MarkPrefs>(&merged(stored, &prefs)).unwrap(), prefs, "{stored:?}");
        }
    }

    #[test]
    fn marks_need_something_to_mark_from() {
        assert!(!MarkPrefs { mark_pages: true, ..Default::default() }.marking());
        assert!(MarkPrefs { mark_pages: true, online: true, ..Default::default() }.marking());
        assert!(MarkPrefs { mark_pages: true, folder: "D:/s".into(), ..Default::default() }.marking());
        assert!(!MarkPrefs { online: true, folder: "D:/s".into(), ..Default::default() }.marking());
    }
}
