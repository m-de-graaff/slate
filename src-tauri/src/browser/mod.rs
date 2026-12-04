//! The browser: a list of tabs (`model`), the rules for addresses (`policy`), and the WebView2
//! engine that renders them (`engine`). Functions here are safe to call from any thread.

pub mod blocker;
pub mod commands;
pub mod cookies;
mod engine;
pub mod filters;
pub mod model;
pub use slate_core::places;
pub mod policy;
#[cfg(debug_assertions)]
pub mod selftest;

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};
use std::thread::{self, ThreadId};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::db;
use crate::error::AppError;
use crate::net::Net;
use crate::session::Session;
use crate::state::AppState;
use cookies::Cookie;
use model::{Rect, TabList, TabsSnapshot};

static MAIN_THREAD: OnceLock<ThreadId> = OnceLock::new();

/// Records the calling thread as the main thread. Call once from Tauri's `setup`.
pub fn init_main_thread() {
    let _ = MAIN_THREAD.set(thread::current().id());
}

/// Runs `f` on the main thread and returns its result. Runs it directly when already there.
pub fn on_main<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if MAIN_THREAD.get() == Some(&thread::current().id()) {
        return Some(f());
    }
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .ok()?;
    rx.recv_timeout(Duration::from_secs(60)).ok()
}

pub fn is_main_thread() -> bool {
    MAIN_THREAD.get() == Some(&thread::current().id())
}

/// Seconds since 1970.
pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Runs `f` with the open session, but only if no lock has begun since `generation` was read.
/// Everything that writes data gathered earlier goes through here: it is what keeps one
/// profile's data out of another profile's database.
pub fn with_session_of<T>(
    app: &AppHandle,
    generation: u64,
    f: impl FnOnce(&Session) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let browser = app.state::<Browser>();
    app.state::<AppState>().with_session(|session| {
        if browser.generation() != generation {
            return Err(AppError::Locked);
        }
        f(session)
    })
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Everything the UI draws the browser from.
#[derive(Clone, Debug, Serialize)]
pub struct BrowserSnapshot {
    #[serde(flatten)]
    pub tabs: TabsSnapshot,
    /// Sites where the user switched blocking off, sorted.
    pub sites_off: Vec<String>,
    /// Addresses of windows that pages tried to open and that are waiting for the user.
    pub held: Vec<String>,
}

pub struct Browser {
    list: Mutex<TabList>,
    /// Sites with blocking switched off. `None` until loaded for the open session.
    sites_off: Mutex<Option<HashSet<String>>>,
    held: Mutex<Vec<String>>,
    http_allowed: Mutex<HashSet<String>>,
    bounds: Mutex<Rect>,
    page_visible: AtomicBool,
    work_root: PathBuf,
    data_root: PathBuf,
    blocker_ready: AtomicBool,
    /// Counts shutdowns. A page whose creation straddles one must not be kept.
    generation: AtomicU64,
    /// The profile's saved cookies, waiting for the session's first page.
    stored_cookies: Mutex<Vec<Cookie>>,
    /// Fingerprint of the cookies last written, to skip writing an unchanged set.
    cookie_print: Mutex<Option<u64>>,
    /// True once the open session's saved tabs have been put back (or found absent).
    restored: AtomicBool,
    history_on: AtomicBool,
}

impl Browser {
    /// `data_root` is the app's local data folder. Anything a previous run left in its
    /// `webview` folder is removed.
    pub fn new(data_root: &Path) -> Self {
        let work_root = data_root.join("webview");
        let _ = fs::remove_dir_all(&work_root);
        Self {
            list: Mutex::new(TabList::default()),
            sites_off: Mutex::new(None),
            held: Mutex::new(Vec::new()),
            http_allowed: Mutex::new(HashSet::new()),
            bounds: Mutex::new(Rect::default()),
            page_visible: AtomicBool::new(true),
            work_root,
            data_root: data_root.to_path_buf(),
            blocker_ready: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            stored_cookies: Mutex::new(Vec::new()),
            cookie_print: Mutex::new(None),
            restored: AtomicBool::new(false),
            history_on: AtomicBool::new(true),
        }
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// True once a filter engine is installed. Until then nothing is blocked.
    pub fn blocker_ready(&self) -> bool {
        self.blocker_ready.load(Ordering::Relaxed)
    }

    pub fn with_list<T>(&self, f: impl FnOnce(&mut TabList) -> T) -> T {
        f(&mut self.list.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    pub fn snapshot(&self) -> TabsSnapshot {
        self.with_list(|list| list.snapshot())
    }

    pub fn full_snapshot(&self) -> BrowserSnapshot {
        let mut sites_off: Vec<String> = locked(&self.sites_off).iter().flatten().cloned().collect();
        sites_off.sort();
        let held = locked(&self.held).clone();
        BrowserSnapshot { tabs: self.snapshot(), sites_off, held }
    }

    /// True if the user switched blocking off for the site of `page_url`.
    pub fn blocking_off_for(&self, page_url: &str) -> bool {
        let Some(site) = blocker::site_of(page_url) else { return false };
        locked(&self.sites_off).as_ref().is_some_and(|sites| sites.contains(&site))
    }

    /// True while any open tab shows a site the user switched blocking off for. The proxy,
    /// which cannot tell tabs apart, then refuses no listed host. The tab list and the set of
    /// sites are locked one after the other, never together.
    pub fn blocking_off_in_a_tab(&self) -> bool {
        let open: Vec<String> = self.snapshot().tabs.into_iter().map(|tab| tab.site).collect();
        locked(&self.sites_off).as_ref().is_some_and(|off| open.iter().any(|site| off.contains(site)))
    }

    /// Remembers a window a page asked for. Safe from an event handler.
    pub fn hold_popup(&self, url: &str) {
        policy::push_held(&mut locked(&self.held), url);
    }

    /// See `policy::https_upgrade`; hosts the user allowed this session are left alone.
    pub fn https_upgrade(&self, url: &str) -> Option<String> {
        policy::https_upgrade(url, &locked(&self.http_allowed))
    }

    pub fn media_active(&self) -> bool {
        self.with_list(|list| list.media_active())
    }

    pub fn bounds(&self) -> Rect {
        *self.bounds.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn page_visible(&self) -> bool {
        self.page_visible.load(Ordering::Relaxed)
    }

    pub fn work_root(&self) -> &Path {
        &self.work_root
    }

    /// False when the open profile has history switched off.
    pub fn history_on(&self) -> bool {
        self.history_on.load(Ordering::Relaxed)
    }

    /// Hands the saved cookies to the engine, once.
    pub fn take_stored_cookies(&self) -> Vec<Cookie> {
        std::mem::take(&mut *locked(&self.stored_cookies))
    }

    /// Changes every time `shutdown` runs.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}

pub fn emit_tabs(app: &AppHandle) {
    let _ = app.emit("tabs-changed", app.state::<Browser>().full_snapshot());
}

static EMIT_PENDING: AtomicBool = AtomicBool::new(false);

/// Like `emit_tabs`, but many calls in a quarter of a second become one event. For changes that
/// arrive in bursts, such as the blocked-request count.
pub fn emit_tabs_soon(app: &AppHandle) {
    if EMIT_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(250));
        EMIT_PENDING.store(false, Ordering::SeqCst);
        emit_tabs(&app);
    });
}

/// Builds a filter engine from `lists` and installs it. Parsing is slow (about a second for
/// the real lists): never call this on the main thread.
pub fn rebuild_blocker(app: &AppHandle, lists: Vec<String>) -> bool {
    let texts: Vec<&str> = lists.iter().map(String::as_str).collect();
    let bytes = blocker::Blocker::from_lists(&texts).serialize();
    // The proxy keeps a filter engine of its own: an engine cannot be shared between threads.
    app.state::<Net>().gate().install(bytes.clone());
    let installed = on_main(app, move || engine::install_blocker(&bytes)).unwrap_or(false);
    if installed {
        app.state::<Browser>().blocker_ready.store(true, Ordering::Relaxed);
    }
    installed
}

/// Loads the filter lists in the background. Call once at startup.
pub fn start_blocker(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        let (lists, _) = filters::load(app.state::<Browser>().data_root());
        rebuild_blocker(&app, lists);
    });
}

#[derive(Clone, Debug, Serialize)]
pub struct BlockingStatus {
    /// False until the filter engine has been built after launch.
    pub ready: bool,
    /// When the lists in use were fetched, in seconds since 1970. `None` for the built-in ones.
    pub fetched_at: Option<u64>,
}

pub fn blocking_status(app: &AppHandle) -> BlockingStatus {
    let browser = app.state::<Browser>();
    BlockingStatus { ready: browser.blocker_ready(), fetched_at: filters::load(browser.data_root()).1 }
}

/// Downloads fresh lists and rebuilds the filter engine. Slow: never call on the main thread.
pub fn update_lists(app: &AppHandle) -> Result<BlockingStatus, AppError> {
    let data_root = app.state::<Browser>().data_root().to_path_buf();
    // The download goes through the proxy like everything else: looked up over HTTPS, and
    // vouched for, because the app itself is asking.
    let net = app.state::<Net>();
    for (_, url) in filters::SOURCES {
        if let Some(host) = policy::host_of(url) {
            net.gate().want(&host);
        }
    }
    filters::update(&data_root, &net.proxy_url())?;
    let (lists, _) = filters::load(&data_root);
    if !rebuild_blocker(app, lists) {
        return Err(AppError::UpdateFailed);
    }
    Ok(blocking_status(app))
}

/// Where the profile keeps the sites with blocking switched off: a JSON array of site names.
const SITES_OFF_KEY: &str = "blocking_off_sites";

/// Where the profile keeps its open tabs: a JSON array of `SavedTab`.
const TABS_KEY: &str = "open_tabs";

/// "0" when the profile has history switched off. Absent means on.
const HISTORY_KEY: &str = "history_enabled";

/// Copies what the open session remembers into `Browser`, once per session: the switched-off
/// sites and the saved cookies. Does nothing while locked. The copying happens inside
/// `with_session`, so a lock cannot slip in between reading a profile and storing its data here.
fn load_session_data(app: &AppHandle) {
    let browser = app.state::<Browser>();
    if locked(&browser.sites_off).is_some() {
        return;
    }
    let now = unix_now();
    let _ = app.state::<AppState>().with_session(|session| {
        let sites: HashSet<String> = db::get_meta(session.db(), SITES_OFF_KEY)?
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        let history_on = db::get_meta(session.db(), HISTORY_KEY)?.as_deref() != Some("0");
        let saved = if session.is_ephemeral() { Vec::new() } else { cookies::load(session.db(), now)? };
        let first = {
            let mut guard = locked(&browser.sites_off);
            let first = guard.is_none();
            guard.get_or_insert(sites);
            first
        };
        if first {
            *locked(&browser.stored_cookies) = saved;
            browser.history_on.store(history_on, Ordering::Relaxed);
        }
        Ok(())
    });
}

/// Switches blocking on or off for the site shown in tab `id`, remembers it in the profile and
/// reloads the tab.
pub fn set_site_blocking(app: &AppHandle, id: u32, enabled: bool) -> Result<(), AppError> {
    let browser = app.state::<Browser>();
    let site = browser
        .with_list(|list| list.get(id).map(|tab| tab.site.clone()))
        .ok_or(AppError::NoSuchTab)?;
    if site.is_empty() {
        return Err(AppError::InvalidAddress);
    }
    load_session_data(app);
    let json = {
        let mut guard = locked(&browser.sites_off);
        let sites = guard.as_mut().ok_or(AppError::Locked)?;
        if enabled {
            sites.remove(&site);
        } else {
            sites.insert(site);
        }
        let mut sorted: Vec<&String> = sites.iter().collect();
        sorted.sort();
        serde_json::to_string(&sorted).map_err(|e| AppError::Internal(e.to_string()))?
    };
    app.state::<AppState>().with_session(|session| Ok(db::set_meta(session.db(), SITES_OFF_KEY, &json)?))?;
    on_main(app, move || engine::history(id, "reload"));
    emit_tabs(app);
    Ok(())
}

/// Opens a held popup as the active tab and takes it off the list.
pub fn open_held(app: &AppHandle, url: &str) -> Result<u32, AppError> {
    let browser = app.state::<Browser>();
    let was_held = {
        let mut held = locked(&browser.held);
        let before = held.len();
        held.retain(|existing| existing != url);
        held.len() != before
    };
    if !was_held {
        return Err(AppError::InvalidAddress);
    }
    let opened = open_tab(app, Some(url), true);
    emit_tabs(app);
    opened
}

pub fn clear_held(app: &AppHandle) {
    locked(&app.state::<Browser>().held).clear();
    emit_tabs(app);
}

/// The user chose plain HTTP for the address tab `id` is warning about: remember the host for
/// this session and load it.
pub fn allow_http(app: &AppHandle, id: u32) -> Result<(), AppError> {
    let browser = app.state::<Browser>();
    let url = browser
        .with_list(|list| list.get(id).and_then(|tab| tab.http_warning.clone()))
        .ok_or(AppError::NoSuchTab)?;
    let host = policy::host_of(&url).ok_or(AppError::InvalidAddress)?;
    locked(&browser.http_allowed).insert(host);
    browser.with_list(|list| list.update(id, |tab| tab.http_warning = None));
    navigate(app, id, &url)
}

pub fn dismiss_http_warning(app: &AppHandle, id: u32) {
    app.state::<Browser>().with_list(|list| list.update(id, |tab| tab.http_warning = None));
    emit_tabs(app);
}

/// Writes what the open profile should remember into its database. `with_cookies` is false for
/// the panic key, which must not wait for WebView2. An ephemeral session saves nothing.
pub fn save_session(app: &AppHandle, with_cookies: bool) {
    let browser = app.state::<Browser>();
    let generation = browser.generation();
    let persistent = app.state::<AppState>().with_session(|session| Ok(!session.is_ephemeral())).unwrap_or(false);
    if !persistent {
        return;
    }
    // Until the session's tabs have been put back the list holds none of them, and writing it
    // would replace the profile's saved tabs with nothing.
    if browser.restored.load(Ordering::SeqCst) {
        let tabs = browser.with_list(|list| list.to_saved());
        if let Ok(json) = serde_json::to_string(&tabs) {
            let _ = with_session_of(app, generation, |session| Ok(db::set_meta(session.db(), TABS_KEY, &json)?));
        }
    }
    if with_cookies && !is_main_thread() {
        save_cookies(app, generation);
    }
}

/// Every cookie the session's tabs hold, or `None` if no tab has a page. Not for the main thread.
pub fn session_cookies(app: &AppHandle) -> Option<Vec<Cookie>> {
    engine::read_cookies(app)
}

fn save_cookies(app: &AppHandle, generation: u64) {
    let browser = app.state::<Browser>();
    let Some(found) = engine::read_cookies(app) else { return };
    let print = cookies::fingerprint(&found);
    if *locked(&browser.cookie_print) == Some(print) {
        return;
    }
    let saved = with_session_of(app, generation, |session| Ok(cookies::save(session.db(), &found)?));
    if saved.is_ok() {
        *locked(&browser.cookie_print) = Some(print);
    }
}

/// Gives a suspended tab its page.
fn wake(app: &AppHandle, id: u32) {
    if let Some(url) = app.state::<Browser>().with_list(|list| list.wake(id)) {
        let _ = navigate(app, id, &url);
    }
}

/// Called by the UI when the browser screen appears. The first call in a session puts back the
/// tabs the profile remembers; a session with no tabs gets one blank tab. Creates a page: not
/// for a plain (synchronous) command.
pub fn restore_session(app: &AppHandle) -> Result<BrowserSnapshot, AppError> {
    let browser = app.state::<Browser>();
    app.state::<AppState>().with_session(|session| {
        if browser.restored.swap(true, Ordering::SeqCst) || session.is_ephemeral() {
            return Ok(());
        }
        let saved: Vec<model::SavedTab> = db::get_meta(session.db(), TABS_KEY)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        browser.with_list(|list| list.restore(&saved));
        Ok(())
    })?;
    match browser.snapshot().active {
        Some(active) => wake(app, active),
        None => {
            open_tab(app, None, true)?;
        }
    }
    emit_tabs(app);
    Ok(browser.full_snapshot())
}

/// Remembers that tab `id` finished loading its page. Safe from an event handler: the write
/// happens on another thread, and only into the session the page belonged to.
pub fn record_visit(app: &AppHandle, id: u32) {
    let browser = app.state::<Browser>();
    if !browser.history_on() {
        return;
    }
    let Some((url, title)) = browser.with_list(|list| list.get(id).map(|tab| (tab.url.clone(), tab.title.clone()))) else {
        return;
    };
    if !places::is_recordable(&url) {
        return;
    }
    let title = if title == url { String::new() } else { title };
    let (app, generation) = (app.clone(), browser.generation());
    thread::spawn(move || {
        let _ = with_session_of(&app, generation, |session| {
            Ok(places::record_visit(session.db(), &url, &title, unix_now())?)
        });
    });
}

/// The page in tab `id` changed its title: correct the remembered one. No visit is counted.
pub fn retitle_visit(app: &AppHandle, id: u32) {
    let browser = app.state::<Browser>();
    if !browser.history_on() {
        return;
    }
    let Some((url, title)) = browser.with_list(|list| list.get(id).map(|tab| (tab.url.clone(), tab.title.clone()))) else {
        return;
    };
    if title.is_empty() || title == url || !places::is_recordable(&url) {
        return;
    }
    let (app, generation) = (app.clone(), browser.generation());
    thread::spawn(move || {
        let _ = with_session_of(&app, generation, |session| Ok(places::set_visit_title(session.db(), &url, &title)?));
    });
}

#[derive(Clone, Debug, Serialize)]
pub struct HistoryStatus {
    pub enabled: bool,
    /// How many addresses the profile remembers.
    pub count: u64,
}

pub fn history_status(app: &AppHandle) -> Result<HistoryStatus, AppError> {
    load_session_data(app);
    let count = app.state::<AppState>().with_session(|session| Ok(places::visit_count(session.db())?))?;
    Ok(HistoryStatus { enabled: app.state::<Browser>().history_on(), count })
}

pub fn set_history_enabled(app: &AppHandle, enabled: bool) -> Result<HistoryStatus, AppError> {
    load_session_data(app);
    let browser = app.state::<Browser>();
    app.state::<AppState>().with_session(|session| {
        db::set_meta(session.db(), HISTORY_KEY, if enabled { "1" } else { "0" })?;
        browser.history_on.store(enabled, Ordering::Relaxed);
        Ok(())
    })?;
    history_status(app)
}

pub fn clear_history(app: &AppHandle) -> Result<HistoryStatus, AppError> {
    app.state::<AppState>().with_session(|session| Ok(places::clear_visits(session.db())?))?;
    history_status(app)
}

/// Signs out everywhere: removes every cookie from the live pages and from the profile.
pub fn clear_cookies(app: &AppHandle) -> Result<(), AppError> {
    let browser = app.state::<Browser>();
    let generation = browser.generation();
    on_main(app, engine::delete_cookies);
    locked(&browser.stored_cookies).clear();
    *locked(&browser.cookie_print) = None;
    with_session_of(app, generation, |session| Ok(cookies::clear(session.db())?))
}

pub fn bookmarks(app: &AppHandle) -> Result<Vec<places::Bookmark>, AppError> {
    app.state::<AppState>().with_session(|session| Ok(places::bookmarks(session.db())?))
}

pub fn add_bookmark(app: &AppHandle, url: &str, title: &str) -> Result<Vec<places::Bookmark>, AppError> {
    if !places::is_recordable(url) {
        return Err(AppError::InvalidAddress);
    }
    let title = if title.trim().is_empty() { url } else { title.trim() };
    app.state::<AppState>().with_session(|session| {
        places::add_bookmark(session.db(), url, title, unix_now())?;
        Ok(places::bookmarks(session.db())?)
    })
}

pub fn remove_bookmark(app: &AppHandle, url: &str) -> Result<Vec<places::Bookmark>, AppError> {
    app.state::<AppState>().with_session(|session| {
        places::remove_bookmark(session.db(), url)?;
        Ok(places::bookmarks(session.db())?)
    })
}

/// How many suggestions the address bar shows.
pub const MAX_SUGGESTIONS: usize = 6;

pub fn suggest(app: &AppHandle, text: &str) -> Result<Vec<places::Suggestion>, AppError> {
    app.state::<AppState>().with_session(|session| Ok(places::suggest(session.db(), text, MAX_SUGGESTIONS)?))
}

/// Re-applies visibility and position of every tab, then tells the UI.
fn refresh(app: &AppHandle) {
    let handle = app.clone();
    on_main(app, move || engine::layout(&handle));
    emit_tabs(app);
}

pub fn open_tab(app: &AppHandle, input: Option<&str>, activate: bool) -> Result<u32, AppError> {
    let id = app
        .state::<Browser>()
        .with_list(|list| list.open(activate))
        .ok_or(AppError::TooManyTabs)?;
    match input {
        Some(input) => {
            if let Err(e) = navigate(app, id, input) {
                close_tab(app, id);
                return Err(e);
            }
        }
        None => refresh(app),
    }
    Ok(id)
}

pub fn navigate(app: &AppHandle, id: u32, input: &str) -> Result<(), AppError> {
    load_session_data(app);
    let engine = app.state::<AppState>().settings().search;
    let url = policy::resolve_input_with(input, &engine).ok_or(AppError::InvalidAddress)?;
    let known = app.state::<Browser>().with_list(|list| {
        list.update(id, |tab| {
            tab.url = url.clone();
            tab.site = blocker::site_of(&url).unwrap_or_default();
            tab.loading = true;
            tab.suspended = false;
        })
    });
    if !known {
        return Err(AppError::NoSuchTab);
    }
    let handle = app.clone();
    let loaded = on_main(app, move || {
        // Checked here, on the main thread, and not only by the caller: a lock can close the
        // session between a caller's check and this point, and its sweep of the tabs also runs
        // on this thread. `lock_app` sweeps again after the session closes, so a page made
        // just before that is still destroyed.
        if handle.state::<AppState>().with_session(|_| Ok(())).is_err() {
            return Err(AppError::Locked);
        }
        let result = engine::load(&handle, id, &url);
        if result.is_ok() && handle.state::<Browser>().snapshot().active == Some(id) {
            engine::focus(id);
        }
        result
    })
    .unwrap_or_else(|| Err(AppError::Internal("main thread did not respond".into())));
    if loaded.is_err() {
        app.state::<Browser>().with_list(|list| list.update(id, |tab| tab.loading = false));
    }
    refresh(app);
    loaded
}

pub fn close_tab(app: &AppHandle, id: u32) {
    // The cookies live in the pages. Before the last one goes, write them down.
    if !is_main_thread() && engine::is_last_live(id) {
        save_session(app, true);
    }
    app.state::<Browser>().with_list(|list| list.close(id));
    if let Some(next) = app.state::<Browser>().snapshot().active {
        wake(app, next);
    }
    on_main(app, move || engine::close(id));
    refresh(app);
}

pub fn activate_tab(app: &AppHandle, id: u32) {
    if app.state::<Browser>().with_list(|list| list.activate(id)) {
        wake(app, id);
        refresh(app);
        on_main(app, move || engine::focus(id));
    }
}

pub fn cycle(app: &AppHandle, forward: bool) {
    if let Some(id) = app.state::<Browser>().with_list(|list| list.cycle(forward)) {
        wake(app, id);
        refresh(app);
        on_main(app, move || engine::focus(id));
    }
}

/// `action` is one of "back", "forward", "reload", "stop".
pub fn history(app: &AppHandle, id: u32, action: &'static str) {
    on_main(app, move || engine::history(id, action));
}

/// Where the page area is, in CSS pixels relative to the window's top-left corner.
pub fn set_bounds(app: &AppHandle, x: f64, y: f64, width: f64, height: f64) {
    let scale = app
        .get_webview_window("main")
        .and_then(|window| window.scale_factor().ok())
        .unwrap_or(1.0);
    let browser = app.state::<Browser>();
    *browser.bounds.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
        model::to_physical(x, y, width, height, scale);
    let handle = app.clone();
    on_main(app, move || engine::layout(&handle));
}

/// False while the app's own UI needs the page area (settings, for example).
pub fn set_page_visible(app: &AppHandle, visible: bool) {
    app.state::<Browser>().page_visible.store(visible, Ordering::Relaxed);
    let handle = app.clone();
    on_main(app, move || engine::layout(&handle));
}

/// Asks every tab whether a video is playing. Called by the lock watcher.
pub fn probe_media(app: &AppHandle) {
    let handle = app.clone();
    on_main(app, move || engine::probe_media(&handle));
}

pub use engine::VideoClock;

/// Reads the clock of tab `id`'s main video. `done` runs later on the main thread, with
/// `None` if the tab is gone or shows no video.
pub fn video_clock(app: &AppHandle, id: u32, done: impl FnOnce(Option<VideoClock>) + Send + 'static) {
    on_main(app, move || engine::video_clock(id, done));
}

/// Runs `js` in tab `id`. `done` gets the JSON result later, on the main thread, or `None`.
pub fn run_script(app: &AppHandle, id: u32, js: String, done: impl FnOnce(Option<String>) + Send + 'static) {
    on_main(app, move || engine::run_script(id, &js, done));
}

/// The tab in front, if any.
pub fn active_tab(app: &AppHandle) -> Option<u32> {
    app.state::<Browser>().snapshot().active
}

/// The title of the page tab `id` shows, if it is open.
pub fn tab_title(app: &AppHandle, id: u32) -> Option<String> {
    app.state::<Browser>().with_list(|list| list.get(id).map(|tab| tab.title.clone()))
}

/// The address tab `id` shows, if it is open.
pub fn tab_url(app: &AppHandle, id: u32) -> Option<String> {
    app.state::<Browser>().with_list(|list| list.get(id).map(|tab| tab.url.clone()))
}

/// Deletions still running in the background, so that exit can wait for them.
static REMOVALS: Mutex<Vec<thread::JoinHandle<()>>> = Mutex::new(Vec::new());

fn remove_dir_retrying(dir: PathBuf) {
    // WebView2's processes release their files a moment after the controllers close.
    let removal = thread::spawn(move || {
        for _ in 0..75 {
            match fs::remove_dir_all(&dir) {
                Ok(()) => return,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return,
                Err(_) => thread::sleep(Duration::from_millis(200)),
            }
        }
    });
    let mut removals = REMOVALS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    removals.retain(|running| !running.is_finished());
    removals.push(removal);
}

/// Waits until every working folder handed to deletion is gone, or its retries (15 seconds)
/// run out. Call at exit, after `shutdown`: the process would otherwise end before the
/// deletion does, and leave the folder on disk until the next launch.
pub fn finish_removals() {
    let removals = std::mem::take(&mut *REMOVALS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    for removal in removals {
        let _ = removal.join();
    }
}

/// Destroys every tab, forgets the tab list and deletes the working folder. Called on every
/// lock, before a different session opens, and at exit.
pub fn shutdown(app: &AppHandle) {
    app.state::<Browser>().generation.fetch_add(1, Ordering::SeqCst);
    crate::library::stop_playing();
    // A phone must not reach the next session's data.
    if let Some(sharing) = app.try_state::<crate::sync::Sharing>() {
        sharing.stop();
    }
    // Downloads write to the profile: they stop before anything else closes.
    if let Some(jobs) = app.try_state::<crate::capture::Jobs>() {
        jobs.cancel_all(app);
    }
    let was_fullscreen = on_main(app, engine::was_fullscreen).unwrap_or(false);
    let work_dir = on_main(app, engine::close_all).flatten();
    app.state::<Browser>().with_list(|list| list.clear());
    *locked(&app.state::<Browser>().sites_off) = None;
    locked(&app.state::<Browser>().held).clear();
    locked(&app.state::<Browser>().http_allowed).clear();
    locked(&app.state::<Browser>().stored_cookies).clear();
    *locked(&app.state::<Browser>().cookie_print) = None;
    app.state::<Browser>().restored.store(false, Ordering::SeqCst);
    app.state::<Browser>().history_on.store(true, Ordering::Relaxed);
    // What the proxy remembers about sites goes with the session.
    if let Some(net) = app.try_state::<Net>() {
        net.forget();
    }
    emit_tabs(app);
    if was_fullscreen {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_fullscreen(false);
        }
    }
    if let Some(dir) = work_dir {
        remove_dir_retrying(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_sent_to_the_ui_is_flat() {
        let root = tempfile::tempdir().unwrap();
        let browser = Browser::new(root.path());
        browser.with_list(|list| list.open(true));
        let json = serde_json::to_value(browser.full_snapshot()).unwrap();
        assert_eq!(json["tabs"].as_array().unwrap().len(), 1);
        assert_eq!(json["active"], 1);
        assert_eq!(json["sites_off"], serde_json::json!([]));
        assert_eq!(json["held"], serde_json::json!([]));
    }

    #[test]
    fn switched_off_sites_decide_blocking_by_site_not_by_address() {
        let root = tempfile::tempdir().unwrap();
        let browser = Browser::new(root.path());
        assert!(!browser.blocking_off_for("https://www.example.com/a"));
        *locked(&browser.sites_off) = Some(HashSet::from(["example.com".to_string()]));
        assert!(browser.blocking_off_for("https://www.example.com/a"));
        assert!(browser.blocking_off_for("http://cdn.example.com:8080/"));
        assert!(!browser.blocking_off_for("https://example.org/"));
        assert!(!browser.blocking_off_for("about:blank"));
        assert_eq!(browser.full_snapshot().sites_off, vec!["example.com".to_string()]);
    }

    #[test]
    fn blocking_counts_as_off_only_while_such_a_site_is_open() {
        let root = tempfile::tempdir().unwrap();
        let browser = Browser::new(root.path());
        *locked(&browser.sites_off) = Some(HashSet::from(["example.com".to_string()]));
        assert!(!browser.blocking_off_in_a_tab());
        let id = browser.with_list(|list| list.open(true)).unwrap();
        browser.with_list(|list| list.update(id, |tab| tab.site = "example.org".into()));
        assert!(!browser.blocking_off_in_a_tab());
        browser.with_list(|list| list.update(id, |tab| tab.site = "example.com".into()));
        assert!(browser.blocking_off_in_a_tab());
    }
}
