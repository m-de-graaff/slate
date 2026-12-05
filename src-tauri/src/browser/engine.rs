//! WebView2 tab engine. Tabs are raw controllers in child windows of the Tauri window, created
//! without Tauri or wry so that nothing is injected into remote pages.
//!
//! Rules (see the plan's Global Constraints):
//! - Everything that touches COM runs on the main thread.
//! - The ENGINE mutex is never held across `wait_with_pump`.
//! - Event handlers touch only the tab list, the counters and `emit`; the rest goes via `defer`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DOMContentLoadedEventHandler, DocumentTitleChangedEventHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler, GetCookiesCompletedHandler,
    HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, SourceChangedEventHandler, StateChangedEventHandler, WebResourceRequestedEventHandler,
};
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_POINTER, E_UNEXPECTED, HWND, RECT};
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, SetWindowPos, ShowWindow, HWND_TOP,
    SWP_SHOWWINDOW, SW_HIDE, WINDOW_EX_STYLE, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
};

use crate::browser::blocker::{self, Blocker, Kind};
use crate::browser::cookies::Cookie;
use crate::browser::model::Rect;
use crate::browser::policy::{self, PopupAction, Shortcut};
use crate::browser::{self, Browser};
use crate::capture::{self, detect::{self, Candidate}};
use crate::crypto;
use crate::error::AppError;
use crate::net::Net;

pub(super) static POPUPS_DROPPED: AtomicU32 = AtomicU32::new(0);
pub(super) static PERMISSIONS_DENIED: AtomicU32 = AtomicU32::new(0);
pub(super) static DOWNLOADS_CANCELLED: AtomicU32 = AtomicU32::new(0);

/// Edge features that contact Microsoft are switched off, WebRTC may not reveal local
/// addresses, and every connection goes to the app's proxy, loopback ones included: the proxy
/// looks names up and refuses hosts (see `net::gate`). Requests are filtered per tab in `wire`.
fn browser_args(proxy_port: u16) -> String {
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --force-webrtc-ip-handling-policy=disable_non_proxied_udp \
         --disable-background-networking --disable-component-update --disable-domain-reliability --disable-quic \
         --proxy-server=http://127.0.0.1:{proxy_port} --proxy-bypass-list=<-loopback>"
    )
}

/// All tabs of one session share one in-memory profile.
const PROFILE_NAME: &str = "session";

/// True if any video or audio element is playing: in the page, inside players built from shadow
/// DOM, and in frames of the same origin. Frames of other origins cannot be looked into; a
/// player there that makes sound is caught by the tab being audible.
const MEDIA_PROBE: &str = "(() => {
  const playing = (m) => !m.paused && !m.ended && m.readyState > 2;
  const look = (root, depth) => {
    if (depth > 4) return false;
    if ([...root.querySelectorAll('video, audio')].some(playing)) return true;
    for (const el of root.querySelectorAll('*')) {
      if (el.shadowRoot && look(el.shadowRoot, depth + 1)) return true;
      if (el.tagName === 'IFRAME' || el.tagName === 'FRAME') {
        let doc = null;
        try { doc = el.contentDocument; } catch (e) {}
        if (doc && look(doc, depth + 1)) return true;
      }
    }
    return false;
  };
  return look(document, 0);
})()";

/// Where the page's main video is: the biggest one playing, or else the biggest one that has
/// started. Looks where MEDIA_PROBE looks. `null` when there is none.
const VIDEO_CLOCK: &str = "(() => {
  const found = [];
  const look = (root, depth) => {
    if (depth > 4) return;
    found.push(...root.querySelectorAll('video'));
    for (const el of root.querySelectorAll('*')) {
      if (el.shadowRoot) look(el.shadowRoot, depth + 1);
      if (el.tagName === 'IFRAME' || el.tagName === 'FRAME') {
        let doc = null;
        try { doc = el.contentDocument; } catch (e) {}
        if (doc) look(doc, depth + 1);
      }
    }
  };
  look(document, 0);
  const size = (v) => { const r = v.getBoundingClientRect(); return r.width * r.height; };
  const playing = (v) => !v.paused && !v.ended;
  const pick = (list) => list.sort((a, b) => size(b) - size(a))[0];
  // Previews that loop on a pause screen or under thumbnails are never the video.
  const preview = (v) => v.loop || (v.duration > 0 && v.duration < 30);
  const real = found.filter((v) => !preview(v));
  // The video once chosen stays chosen while it is on the page: pausing it must not hand the
  // clock to another one that starts playing.
  let video = window.__slateClockVideo;
  if (!video || !video.isConnected || !found.includes(video) || preview(video)) {
    video = pick(real.filter(playing)) || pick(real.filter((v) => v.currentTime > 0)) || pick(real.filter((v) => size(v) > 0));
    try { window.__slateClockVideo = video || null; } catch (e) {}
  }
  if (!video) return null;
  return { time_ms: video.currentTime * 1000, playing: playing(video) && video.readyState > 2, rate: video.playbackRate };
})()";

/// The clock of a tab's main video, as `VIDEO_CLOCK` reads it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct VideoClock {
    pub time_ms: f64,
    pub playing: bool,
    pub rate: f64,
}

/// Main thread only. Reads tab `id`'s video clock; `done` gets it later, on the main thread
/// (`None` if the tab is gone or has no video).
pub(super) fn video_clock(id: u32, done: impl FnOnce(Option<VideoClock>) + 'static) {
    let Some(core) = engine(|e| e.tabs.get(&id).map(|t| t.core.clone())) else {
        done(None);
        return;
    };
    let done = RefCell::new(Some(done));
    let _ = unsafe {
        core.ExecuteScript(
            &HSTRING::from(VIDEO_CLOCK),
            &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                let clock = if err.is_ok() { serde_json::from_str::<Option<VideoClock>>(&result).ok().flatten() } else { None };
                if let Some(done) = done.borrow_mut().take() {
                    done(clock);
                }
                Ok(())
            })),
        )
    };
}

/// Main thread only. Runs `js` in tab `id`; `done` gets its JSON result later on the main
/// thread, or `None` if the tab is gone or the script failed.
pub(super) fn run_script(id: u32, js: &str, done: impl FnOnce(Option<String>) + 'static) {
    let Some(core) = engine(|e| e.tabs.get(&id).map(|t| t.core.clone())) else {
        done(None);
        return;
    };
    let done = RefCell::new(Some(done));
    let _ = unsafe {
        core.ExecuteScript(
            &HSTRING::from(js),
            &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                if let Some(done) = done.borrow_mut().take() {
                    done(err.is_ok().then_some(result));
                }
                Ok(())
            })),
        )
    };
}

struct LiveTab {
    container: HWND,
    controller: ICoreWebView2Controller,
    core: ICoreWebView2,
}

#[derive(Default)]
struct Engine {
    parent: Option<HWND>,
    env: Option<ICoreWebView2Environment>,
    work_dir: Option<PathBuf>,
    tabs: HashMap<u32, LiveTab>,
    fullscreen: Option<u32>,
    cookies_restored: bool,
}

/// COM pointers are only touched on the main thread; the wrapper lets them sit in a static.
struct MainOnly<T>(T);
unsafe impl<T> Send for MainOnly<T> {}

static ENGINE: Mutex<Option<MainOnly<Engine>>> = Mutex::new(None);

thread_local! {
    /// The filter engine cannot move between threads, so it lives on the main thread only.
    /// Every WebView2 event handler runs there too.
    static BLOCKER: RefCell<Option<Blocker>> = const { RefCell::new(None) };
}

/// Main thread only. Replaces the filter engine with one rebuilt from `bytes`.
pub(super) fn install_blocker(bytes: &[u8]) -> bool {
    match Blocker::from_serialized(bytes) {
        Some(blocker) => {
            BLOCKER.with(|slot| *slot.borrow_mut() = Some(blocker));
            true
        }
        None => false,
    }
}

/// Main thread only. `None` until a filter engine has been installed.
fn with_blocker<T>(f: impl FnOnce(&Blocker) -> T) -> Option<T> {
    BLOCKER.with(|slot| slot.borrow().as_ref().map(f))
}

/// Reads the page's class names and ids, which the lists' generic rules are keyed on. Capped:
/// past that the page is generating names, and they will not be on any list.
const CLASS_ID_SCAN: &str = "(() => {
  const classes = new Set(), ids = new Set();
  for (const el of document.querySelectorAll('[class],[id]')) {
    if (el.id) ids.add(el.id);
    for (const name of el.classList) classes.add(name);
    if (classes.size > 4000 || ids.size > 4000) break;
  }
  return { classes: [...classes], ids: [...ids] };
})()";

/// Hides what the filter lists hide on the page `core` shows: the boxes that blocked ads leave
/// behind. Not on sites the user switched blocking off for. Main thread only.
fn hide_ads(app: &AppHandle, core: &ICoreWebView2) {
    let url = unsafe { read_text(|p| core.Source(p)) };
    if !policy::has_http_scheme(&url) || app.state::<Browser>().blocking_off_for(&url) {
        return;
    }
    let Some(page) = with_blocker(|blocker| blocker.cosmetic(&url)) else { return };
    let target = core.clone();
    let _ = unsafe {
        core.ExecuteScript(
            &HSTRING::from(CLASS_ID_SCAN),
            &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                #[derive(serde::Deserialize, Default)]
                struct Names {
                    classes: Vec<String>,
                    ids: Vec<String>,
                }
                let names: Names = if err.is_ok() { serde_json::from_str(&result).unwrap_or_default() } else { Names::default() };
                let mut selectors = page.selectors.clone();
                if let Some(more) = with_blocker(|blocker| blocker.class_id_selectors(&page, &names.classes, &names.ids)) {
                    selectors.extend(more);
                }
                if selectors.is_empty() {
                    return Ok(());
                }
                let css = serde_json::to_string(&blocker::hiding_css(&selectors)).unwrap_or_default();
                let script = format!(
                    "(() => {{ let s = document.getElementById('slate-hide'); if (!s) {{ s = document.createElement('style'); s.id = 'slate-hide'; (document.head || document.documentElement).append(s); }} s.textContent = {css}; }})()"
                );
                let _ = target.ExecuteScript(
                    &HSTRING::from(script),
                    &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                );
                Ok(())
            })),
        )
    };
}

/// Debug only, main thread only. What the installed engine says about a script request.
#[cfg(debug_assertions)]
pub(super) fn would_block(url: &str, page_url: &str) -> Option<bool> {
    with_blocker(|blocker| blocker.should_block(url, page_url, Kind::Script))
}

fn guard() -> MutexGuard<'static, Option<MainOnly<Engine>>> {
    ENGINE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `f` with the engine state. Keep `f` short and never pump messages inside it.
fn engine<T>(f: impl FnOnce(&mut Engine) -> T) -> T {
    let mut guard = guard();
    f(&mut guard.get_or_insert_with(|| MainOnly(Engine::default())).0)
}

fn internal(e: impl std::fmt::Display) -> AppError {
    AppError::Internal(e.to_string())
}

/// Runs `f` on the main thread soon, from any thread, including from inside an event handler.
pub(super) fn defer(app: &AppHandle, f: impl FnOnce(&AppHandle) + Send + 'static) {
    let app = app.clone();
    thread::spawn(move || {
        let inner = app.clone();
        browser::on_main(&app, move || f(&inner));
    });
}

/// The tab engine's working folder, if it made one. For the self-test only.
#[cfg(debug_assertions)]
pub(super) fn work_dir() -> Option<PathBuf> {
    engine(|e| e.work_dir.clone())
}

unsafe fn make_env(dir: &Path, args: &str) -> windows::core::Result<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();
    let options = CoreWebView2EnvironmentOptions::default();
    options.set_additional_browser_arguments(args.to_string());
    CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &HSTRING::from(dir.as_os_str()),
        &ICoreWebView2EnvironmentOptions::from(options),
        &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |err, env| {
            let result = err.and_then(|_| env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            tx.send(result).map_err(|_| windows::core::Error::from(E_UNEXPECTED))
        })),
    )?;
    webview2_com::wait_with_pump(rx).map_err(|_| windows::core::Error::from(E_UNEXPECTED))?
}

/// A plain child window: it keeps the tab above the app's own webview in z-order and gives one
/// handle to move, show and hide. Created hidden; `layout` shows it.
unsafe fn make_container(parent: HWND) -> windows::core::Result<HWND> {
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        None,
        WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        0,
        0,
        1,
        1,
        Some(parent),
        None,
        None,
        None,
    )
}

unsafe fn make_controller(
    env: &ICoreWebView2Environment,
    container: HWND,
) -> windows::core::Result<ICoreWebView2Controller> {
    let (tx, rx) = mpsc::channel();
    let env10 = env.cast::<ICoreWebView2Environment10>()?;
    let options = env10.CreateCoreWebView2ControllerOptions()?;
    options.SetIsInPrivateModeEnabled(true)?;
    options.SetProfileName(&HSTRING::from(PROFILE_NAME))?;
    env10.CreateCoreWebView2ControllerWithOptions(
        container,
        &options,
        &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |err, controller| {
            let result =
                err.and_then(|_| controller.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            tx.send(result).map_err(|_| windows::core::Error::from(E_UNEXPECTED))
        })),
    )?;
    webview2_com::wait_with_pump(rx).map_err(|_| windows::core::Error::from(E_UNEXPECTED))?
}

/// No channel from page to app, nothing that reports browsing to Microsoft, strict tracking prevention.
unsafe fn harden(core: &ICoreWebView2) -> windows::core::Result<()> {
    let settings = core.Settings()?;
    settings.SetIsWebMessageEnabled(false)?;
    settings.SetAreHostObjectsAllowed(false)?;
    settings.SetAreDevToolsEnabled(false)?;
    let settings4 = settings.cast::<ICoreWebView2Settings4>()?;
    settings4.SetIsPasswordAutosaveEnabled(false)?;
    settings4.SetIsGeneralAutofillEnabled(false)?;
    settings.cast::<ICoreWebView2Settings8>()?.SetIsReputationCheckingRequired(false)?;
    // Edge's own tracker blocking, at its strictest, underneath the filter lists.
    core.cast::<ICoreWebView2_13>()?
        .Profile()?
        .cast::<ICoreWebView2Profile3>()?
        .SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)?;
    Ok(())
}

/// The name of a download, as the page or the server gives it.
fn names_a_script(texts: &[&str]) -> bool {
    texts.iter().any(|text| {
        let text = text.to_ascii_lowercase();
        text.split(['?', '#']).next().is_some_and(|path| path.ends_with(".funscript")) || text.contains(".funscript\"") || text.ends_with(".funscript")
    })
}

/// Main thread only. While the user is fetching a script for a video, a `.funscript` download
/// is saved into the session's working folder, read, handed to whoever asked and deleted.
/// The same for a file of a kind an extension is expecting (`slate.files.expect`), in tab
/// `id`: either can take the download, and when both wait for it, both get it.
/// False for anything else: that is cancelled, as every download is.
fn catch_script(app: &AppHandle, id: u32, args: &ICoreWebView2DownloadStartingEventArgs) -> bool {
    let built_in = app.state::<crate::haptics::Haptics>().wants_script();
    let Ok(operation) = (unsafe { args.DownloadOperation() }) else { return false };
    let uri = unsafe { read_text(|p| operation.Uri(p)) };
    let disposition = unsafe { read_text(|p| operation.ContentDisposition(p)) };
    let suggested = unsafe { read_text(|p| args.ResultFilePath(p)) };
    let name = Path::new(&suggested).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let built_in = built_in && names_a_script(&[&uri, &disposition, &name]);
    // The kind of file an extension is expecting now, if this download is of one.
    let expected = crate::extensions::files::wanted(&[&uri, &disposition, &name]);
    if !built_in && expected.is_none() {
        return false;
    }
    // The page the tab is on as the download starts: it may have moved on when it ends.
    let page = browser::tab_url(app, id).unwrap_or_default();
    // Straight in the working folder, which is emptied when the session locks.
    let dir = app.state::<Browser>().work_root().to_path_buf();
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let path = dir.join(format!("caught-{}.funscript", hex::encode(rand::random::<[u8; 8]>())));
    let target = HSTRING::from(path.as_os_str());
    if unsafe { args.SetResultFilePath(PCWSTR(target.as_ptr())) }.is_err() {
        return false;
    }
    let _ = unsafe { args.SetHandled(true) };
    let handle = app.clone();
    let mut token = 0i64;
    let watched = unsafe {
        operation.add_StateChanged(
            &StateChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(operation) = sender else { return Ok(()) };
                let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                operation.State(&mut state)?;
                if state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
                    return Ok(());
                }
                let (app, path, name) = (handle.clone(), path.clone(), name.clone());
                let (expected, page) = (expected.clone(), page.clone());
                let completed = state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED;
                thread::spawn(move || {
                    let text = completed
                        .then(|| fs::metadata(&path).ok().filter(|m| m.len() <= 32 * 1024 * 1024).and_then(|_| fs::read_to_string(&path).ok()))
                        .flatten();
                    let _ = fs::remove_file(&path);
                    if let Some(text) = text {
                        if built_in {
                            crate::haptics::deliver(&app, &name, &text);
                        }
                        if let Some(kind) = &expected {
                            crate::extensions::files::deliver(&app, kind, &name, &text, id, &page);
                        }
                    }
                });
                Ok(())
            })),
            &mut token,
        )
    };
    if watched.is_err() {
        let _ = unsafe { args.SetCancel(true) };
    }
    true
}

unsafe fn read_text(read: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut text = PWSTR::null();
    if read(&mut text).is_ok() {
        take_pwstr(text)
    } else {
        String::new()
    }
}

/// Copies url, title and history state from the page into the tab list and tells the UI.
unsafe fn sync(app: &AppHandle, id: u32, core: &ICoreWebView2) {
    let url = read_text(|p| core.Source(p));
    let title = read_text(|p| core.DocumentTitle(p));
    let (mut back, mut forward) = (BOOL(0), BOOL(0));
    let _ = core.CanGoBack(&mut back);
    let _ = core.CanGoForward(&mut forward);
    app.state::<Browser>().with_list(|list| {
        list.update(id, |tab| {
            if !url.is_empty() && url != "about:blank" {
                tab.site = blocker::site_of(&url).unwrap_or_default();
                tab.url = url;
            }
            tab.title = if title.is_empty() { tab.url.clone() } else { title };
            tab.can_go_back = back.as_bool();
            tab.can_go_forward = forward.as_bool();
        })
    });
    browser::emit_tabs(app);
}

fn run_shortcut(app: &AppHandle, shortcut: Shortcut) {
    let active = app.state::<Browser>().snapshot().active;
    match shortcut {
        Shortcut::NewTab => {
            let _ = browser::open_tab(app, None, true);
        }
        Shortcut::CloseTab => {
            if let Some(id) = active {
                let app = app.clone();
                thread::spawn(move || browser::close_tab(&app, id));
            }
        }
        Shortcut::NextTab => browser::cycle(app, true),
        Shortcut::PrevTab => browser::cycle(app, false),
        Shortcut::FocusAddress => {}
    }
    if matches!(shortcut, Shortcut::NewTab | Shortcut::FocusAddress) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_focus();
            // Focusing the window leaves the keyboard in the page that had it. This moves it
            // into the app's own UI, where the address bar is.
            let _ = AsRef::<tauri::Webview>::as_ref(&window).set_focus();
        }
        let _ = app.emit("focus-address", ());
    }
}

/// What kind of request this is, or `None` for the page's own document, which is never blocked.
fn request_kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT, url: &str, main_nav: &str) -> Option<Kind> {
    if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
        return (blocker::strip_fragment(url) != main_nav).then_some(Kind::Subdocument);
    }
    Some(if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT {
        Kind::Script
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET {
        Kind::Stylesheet
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
        Kind::Image
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
        Kind::Media
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT {
        Kind::Font
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        || context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
    {
        Kind::Xhr
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING
        || context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT
    {
        Kind::Ping
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET {
        Kind::Websocket
    } else {
        Kind::Other
    })
}

/// Registers every event handler for one tab.
unsafe fn wire(
    app: &AppHandle,
    id: u32,
    env: &ICoreWebView2Environment,
    controller: &ICoreWebView2Controller,
    core: &ICoreWebView2,
) -> windows::core::Result<()> {
    let mut token = 0i64;

    let handle = app.clone();
    core.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let url = read_text(|p| args.Uri(p));
            if !policy::is_allowed_navigation(&url) {
                return args.SetCancel(true);
            }
            let browser = handle.state::<Browser>();
            let (mut nav_id, mut redirected) = (0u64, BOOL(0));
            let _ = args.NavigationId(&mut nav_id);
            let _ = args.IsRedirected(&mut redirected);

            // HTTPS first: a plain-HTTP load is cancelled and its HTTPS twin loaded instead.
            if let Some(secure) = browser.https_upgrade(&url) {
                args.SetCancel(true)?;
                let sent_back = browser.with_list(|list| list.get(id).is_some_and(|tab| tab.is_upgraded_load(nav_id)));
                if sent_back {
                    // The HTTPS twin itself redirected to plain HTTP. Trying again would loop.
                    browser.with_list(|list| {
                        list.update(id, |tab| {
                            tab.upgrade_failed();
                            tab.loading = false;
                        })
                    });
                } else {
                    browser.with_list(|list| {
                        list.update(id, |tab| {
                            tab.upgrade_started(&url);
                            tab.loading = true;
                        })
                    });
                    defer(&handle, move |app| {
                        if load(app, id, &secure).is_err() {
                            app.state::<Browser>().with_list(|list| {
                                list.update(id, |tab| {
                                    tab.upgrade = None;
                                    tab.loading = false;
                                })
                            });
                            browser::emit_tabs(app);
                        }
                    });
                }
                browser::emit_tabs(&handle);
                return Ok(());
            }

            browser.with_list(|list| {
                list.update(id, |tab| {
                    tab.navigation_started(nav_id);
                    tab.loading = true;
                    tab.main_nav = blocker::strip_fragment(&url).to_string();
                    if !redirected.as_bool() {
                        tab.blocked = 0;
                        tab.media.clear();
                    }
                })
            });
            browser::emit_tabs(&handle);
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
            let sender_core = sender.clone();
            let (mut nav_id, mut success) = (0u64, BOOL(0));
            let mut status = COREWEBVIEW2_WEB_ERROR_STATUS(0);
            if let Some(args) = &args {
                let _ = args.NavigationId(&mut nav_id);
                let _ = args.IsSuccess(&mut success);
                let _ = args.WebErrorStatus(&mut status);
            }
            let cancelled = status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
            handle.state::<Browser>().with_list(|list| {
                list.update(id, |tab| {
                    tab.navigation_completed(nav_id, success.as_bool(), cancelled);
                    // The end of a cancelled plain-HTTP load is not the end of loading.
                    tab.loading = tab.awaiting_upgrade();
                })
            });
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            if success.as_bool() {
                browser::record_visit(&handle, id);
                // Again once loading is over: ads often arrive late.
                if let Some(core) = &sender_core {
                    hide_ads(&handle, core);
                }
            }
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_SourceChanged(
        &SourceChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_DocumentTitleChanged(
        &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                sync(&handle, id, &core);
                browser::retitle_visit(&handle, id);
            }
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_HistoryChanged(
        &HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    // Element hiding, as soon as the page's document is there.
    let handle = app.clone();
    core.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
        &DOMContentLoadedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                hide_ads(&handle, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    // A page never gets a window by asking. See `policy::popup_action`.
    let handle = app.clone();
    core.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            args.SetHandled(true)?;
            let url = read_text(|p| args.Uri(p));
            let mut user_initiated = BOOL(0);
            let _ = args.IsUserInitiated(&mut user_initiated);
            let browser = handle.state::<Browser>();
            let opener = browser.with_list(|list| list.get(id).map(|tab| tab.url.clone())).unwrap_or_default();
            let filtered = !browser.blocking_off_for(&opener)
                && with_blocker(|blocker| blocker.should_block(&url, &opener, Kind::Other)).unwrap_or(false);
            // The engine counts a popup as the user's for seconds after a click, which lets
            // timed, late and pop-under windows through. Only one opened right on a press is.
            let user_initiated = user_initiated.as_bool() && crate::hotkey::pressed_recently();
            match policy::popup_action(&url, blocker::same_site(&opener, &url), user_initiated, filtered) {
                PopupAction::Drop => {
                    POPUPS_DROPPED.fetch_add(1, Ordering::Relaxed);
                }
                PopupAction::OpenBackground => defer(&handle, move |app| {
                    let _ = browser::open_tab(app, Some(&url), false);
                }),
                PopupAction::Hold => {
                    browser.hold_popup(&url);
                    browser::emit_tabs(&handle);
                }
            }
            Ok(())
        })),
        &mut token,
    )?;

    core.add_PermissionRequested(
        &PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            PERMISSIONS_DENIED.fetch_add(1, Ordering::Relaxed);
            args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
        })),
        &mut token,
    )?;

    let catcher = app.clone();
    core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
        &DownloadStartingEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            if catch_script(&catcher, id, &args) {
                return Ok(());
            }
            DOWNLOADS_CANCELLED.fetch_add(1, Ordering::Relaxed);
            args.SetCancel(true)
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.cast::<ICoreWebView2_8>()?.add_IsDocumentPlayingAudioChanged(
        &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(core) = sender else { return Ok(()) };
            let mut audible = BOOL(0);
            core.cast::<ICoreWebView2_8>()?.IsDocumentPlayingAudio(&mut audible)?;
            handle
                .state::<Browser>()
                .with_list(|list| list.update(id, |tab| tab.audible = audible.as_bool()));
            browser::emit_tabs(&handle);
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_ContainsFullScreenElementChanged(
        &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(core) = sender else { return Ok(()) };
            let mut fullscreen = BOOL(0);
            core.ContainsFullScreenElement(&mut fullscreen)?;
            let on = fullscreen.as_bool();
            defer(&handle, move |app| set_fullscreen(app, id, on));
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    controller.add_AcceleratorKeyPressed(
        &AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND(0);
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                return Ok(());
            }
            let mut key = 0u32;
            args.VirtualKey(&mut key)?;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            if let Some(shortcut) = policy::shortcut(key, ctrl, shift) {
                args.SetHandled(true)?;
                defer(&handle, move |app| run_shortcut(app, shortcut));
            }
            Ok(())
        })),
        &mut token,
    )?;

    // Every request of the page, its frames and its workers passes through here.
    core.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
        &HSTRING::from("*"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
    )?;
    let handle = app.clone();
    let env = env.clone();
    core.add_WebResourceRequested(
        &WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let request = args.Request()?;
            let url = read_text(|p| request.Uri(p));
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT(0);
            args.ResourceContext(&mut context)?;
            let browser = handle.state::<Browser>();
            let Some((page, main_nav)) =
                browser.with_list(|list| list.get(id).map(|tab| (tab.url.clone(), tab.main_nav.clone())))
            else {
                return Ok(());
            };
            let blocked = match request_kind(context, &url, &main_nav) {
                Some(kind) if !browser.blocking_off_for(&page) => {
                    with_blocker(|blocker| blocker.should_block(&url, &page, kind)).unwrap_or(false)
                }
                _ => false,
            };
            if !blocked {
                // Vouch for the host: this request was decided here, with its whole address,
                // so the proxy must not refuse its connection.
                if let Some(host) = policy::host_of(&url) {
                    handle.state::<Net>().gate().want(&host);
                }
                let media = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA;
                if let Some(kind) = detect::classify(&url, media) {
                    let headers = request.Headers()?;
                    let referer = read_text(|p| headers.GetHeader(w!("Referer"), p));
                    capture::note_user_agent(read_text(|p| headers.GetHeader(w!("User-Agent"), p)));
                    let referer = if referer.is_empty() { page } else { referer };
                    let candidate = Candidate { url, kind, referer };
                    if browser.with_list(|list| list.update(id, |tab| { detect::remember(&mut tab.media, candidate); })) {
                        browser::emit_tabs_soon(&handle);
                    }
                }
                return Ok(());
            }
            let response = env.CreateWebResourceResponse(
                None::<&IStream>,
                403,
                &HSTRING::from("Blocked"),
                &HSTRING::from(""),
            )?;
            args.SetResponse(&response)?;
            browser.with_list(|list| list.update(id, |tab| tab.blocked += 1));
            browser::emit_tabs_soon(&handle);
            Ok(())
        })),
        &mut token,
    )?;

    Ok(())
}

unsafe fn cookie_manager(core: &ICoreWebView2) -> windows::core::Result<ICoreWebView2CookieManager> {
    core.cast::<ICoreWebView2_2>()?.CookieManager()
}

unsafe fn read_cookie(cookie: &ICoreWebView2Cookie) -> windows::core::Result<Cookie> {
    let (mut expires, mut session, mut http_only, mut secure) = (0f64, BOOL(0), BOOL(0), BOOL(0));
    let mut same_site = COREWEBVIEW2_COOKIE_SAME_SITE_KIND(0);
    cookie.Expires(&mut expires)?;
    cookie.IsSession(&mut session)?;
    cookie.IsHttpOnly(&mut http_only)?;
    cookie.IsSecure(&mut secure)?;
    cookie.SameSite(&mut same_site)?;
    Ok(Cookie {
        name: read_text(|p| cookie.Name(p)),
        value: read_text(|p| cookie.Value(p)),
        domain: read_text(|p| cookie.Domain(p)),
        path: read_text(|p| cookie.Path(p)),
        expires: (!session.as_bool()).then_some(expires as i64),
        http_only: http_only.as_bool(),
        secure: secure.as_bool(),
        same_site: same_site.0 as u8,
    })
}

/// Every cookie the session's tabs hold, or `None` when no tab has a live page (nothing can
/// have changed then) or WebView2 does not answer. Waits for WebView2: not for the main thread.
pub(super) fn read_cookies(app: &AppHandle) -> Option<Vec<Cookie>> {
    let (tx, rx) = mpsc::channel();
    let started = browser::on_main(app, move || {
        let Some(core) = engine(|e| e.tabs.values().next().map(|t| t.core.clone())) else {
            return false;
        };
        unsafe {
            let Ok(manager) = cookie_manager(&core) else { return false };
            manager
                .GetCookies(
                    // An empty address asks for the cookies of every site.
                    &HSTRING::new(),
                    &GetCookiesCompletedHandler::create(Box::new(move |err, list| {
                        let read = (|| -> windows::core::Result<Vec<Cookie>> {
                            err?;
                            let list = list.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                            let mut count = 0;
                            list.Count(&mut count)?;
                            let mut cookies = Vec::new();
                            for index in 0..count {
                                cookies.push(read_cookie(&list.GetValueAtIndex(index)?)?);
                            }
                            Ok(cookies)
                        })();
                        let _ = tx.send(read.ok());
                        Ok(())
                    })),
                )
                .is_ok()
        }
    })
    .unwrap_or(false);
    if !started {
        return None;
    }
    rx.recv_timeout(Duration::from_secs(10)).ok().flatten()
}

/// Puts stored cookies into the profile `core` belongs to. Returns how many were accepted.
unsafe fn restore_cookies(core: &ICoreWebView2, cookies: &[Cookie]) -> usize {
    let Ok(manager) = cookie_manager(core) else { return 0 };
    let mut restored = 0;
    for c in cookies {
        let added = (|| -> windows::core::Result<()> {
            let cookie = manager.CreateCookie(
                &HSTRING::from(c.name.as_str()),
                &HSTRING::from(c.value.as_str()),
                &HSTRING::from(c.domain.as_str()),
                &HSTRING::from(c.path.as_str()),
            )?;
            if let Some(expires) = c.expires {
                cookie.SetExpires(expires as f64)?;
            }
            cookie.SetIsHttpOnly(c.http_only)?;
            cookie.SetIsSecure(c.secure)?;
            cookie.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND(c.same_site as i32))?;
            manager.AddOrUpdateCookie(&cookie)
        })();
        restored += usize::from(added.is_ok());
    }
    restored
}

/// Main thread only. Removes every cookie the session's pages hold.
pub(super) fn delete_cookies() {
    if let Some(core) = engine(|e| e.tabs.values().next().map(|t| t.core.clone())) {
        unsafe {
            if let Ok(manager) = cookie_manager(&core) {
                let _ = manager.DeleteAllCookies();
            }
        }
    }
}

/// True if `id` is the only tab with a live page. Touches no COM object: safe from any thread.
pub(super) fn is_last_live(id: u32) -> bool {
    engine(|e| e.tabs.len() == 1 && e.tabs.contains_key(&id))
}

/// Makes sure tab `id` has a live page, then loads `url` in it.
pub(super) fn load(app: &AppHandle, id: u32, url: &str) -> Result<(), AppError> {
    let existing = engine(|e| e.tabs.get(&id).map(|t| t.core.clone()));
    let core = match existing {
        Some(core) => core,
        None => unsafe { create(app, id)? },
    };
    unsafe { core.Navigate(&HSTRING::from(url)).map_err(internal) }
}

unsafe fn create(app: &AppHandle, id: u32) -> Result<ICoreWebView2, AppError> {
    // The two waits below pump messages, so a shutdown can run in the middle of this function.
    // What was made for the session that ended is then thrown away instead of kept.
    let generation = app.state::<Browser>().generation();
    let parent = match engine(|e| e.parent) {
        Some(parent) => parent,
        None => {
            let window = app.get_webview_window("main").ok_or_else(|| internal("no main window"))?;
            let parent = HWND(window.hwnd().map_err(internal)?.0 as _);
            engine(|e| e.parent = Some(parent));
            parent
        }
    };
    let env = match engine(|e| e.env.clone()) {
        Some(env) => env,
        None => {
            let dir = app
                .state::<Browser>()
                .work_root()
                .join(hex::encode(crypto::random_bytes::<16>()));
            fs::create_dir_all(&dir)?;
            // Pumps messages: the ENGINE mutex is not held here.
            let env = make_env(&dir, &browser_args(app.state::<Net>().port())).map_err(internal)?;
            if app.state::<Browser>().generation() != generation {
                drop(env);
                browser::remove_dir_retrying(dir);
                return Err(AppError::Locked);
            }
            engine(|e| {
                e.env = Some(env.clone());
                e.work_dir = Some(dir);
            });
            env
        }
    };
    let container = make_container(parent).map_err(internal)?;
    // Pumps messages: the ENGINE mutex is not held here.
    let controller = match make_controller(&env, container) {
        Ok(controller) => controller,
        Err(e) => {
            let _ = DestroyWindow(container);
            return Err(internal(e));
        }
    };
    let browser = app.state::<Browser>();
    let stale = browser.generation() != generation;
    if stale || browser.with_list(|list| list.get(id).is_none()) {
        let _ = controller.Close();
        let _ = DestroyWindow(container);
        return Err(if stale { AppError::Locked } else { AppError::NoSuchTab });
    }
    let core = controller.CoreWebView2().map_err(internal)?;
    harden(&core).map_err(internal)?;
    wire(app, id, &env, &controller, &core).map_err(internal)?;
    // The first page of a session receives the profile's saved cookies before it loads anything.
    if !engine(|e| std::mem::replace(&mut e.cookies_restored, true)) {
        restore_cookies(&core, &browser.take_stored_cookies());
    }
    engine(|e| e.tabs.insert(id, LiveTab { container, controller, core: core.clone() }));
    layout(app);
    Ok(core)
}

unsafe fn client_rect(parent: HWND) -> Rect {
    let mut rect = RECT::default();
    let _ = GetClientRect(parent, &mut rect);
    Rect { x: 0, y: 0, width: rect.right - rect.left, height: rect.bottom - rect.top }
}

/// Shows the active tab over the page area (or the whole window when it is fullscreen) and
/// hides every other tab.
pub(super) fn layout(app: &AppHandle) {
    let browser = app.state::<Browser>();
    let active = browser.snapshot().active;
    let page_visible = browser.page_visible();
    let bounds = browser.bounds();
    let (parent, fullscreen, tabs) = engine(|e| {
        let tabs: Vec<_> = e.tabs.iter().map(|(id, t)| (*id, t.container, t.controller.clone())).collect();
        (e.parent, e.fullscreen, tabs)
    });
    for (id, container, controller) in tabs {
        let rect = match (fullscreen == Some(id), parent) {
            (true, Some(parent)) => unsafe { client_rect(parent) },
            _ => bounds,
        };
        let show = page_visible && active == Some(id) && rect.width > 0 && rect.height > 0;
        unsafe {
            if show {
                let _ = SetWindowPos(container, Some(HWND_TOP), rect.x, rect.y, rect.width, rect.height, SWP_SHOWWINDOW);
                let _ = controller.SetBounds(RECT { left: 0, top: 0, right: rect.width, bottom: rect.height });
                let _ = controller.SetIsVisible(true);
            } else {
                let _ = controller.SetIsVisible(false);
                let _ = ShowWindow(container, SW_HIDE);
            }
        }
    }
}

fn set_fullscreen(app: &AppHandle, id: u32, on: bool) {
    let changed = engine(|e| {
        let next = if on { Some(id) } else if e.fullscreen == Some(id) { None } else { e.fullscreen };
        let changed = next != e.fullscreen;
        e.fullscreen = next;
        changed
    });
    if !changed {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_fullscreen(on);
    }
    layout(app);
}

/// Gives keyboard focus to the page in tab `id`.
pub(super) fn focus(id: u32) {
    if let Some(controller) = engine(|e| e.tabs.get(&id).map(|t| t.controller.clone())) {
        unsafe {
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
}

pub(super) fn close(id: u32) {
    let tab = engine(|e| {
        if e.fullscreen == Some(id) {
            e.fullscreen = None;
        }
        e.tabs.remove(&id)
    });
    if let Some(tab) = tab {
        unsafe {
            let _ = tab.controller.Close();
            let _ = DestroyWindow(tab.container);
        }
    }
}

/// Destroys every tab and the environment. Returns the working folder, which the caller deletes.
pub(super) fn close_all() -> Option<PathBuf> {
    let state = guard().take()?.0;
    for tab in state.tabs.into_values() {
        unsafe {
            let _ = ShowWindow(tab.container, SW_HIDE);
            let _ = tab.controller.Close();
            let _ = DestroyWindow(tab.container);
        }
    }
    drop(state.env);
    state.work_dir
}

pub(super) fn was_fullscreen() -> bool {
    engine(|e| e.fullscreen.is_some())
}

/// History and reload controls. `action` is one of "back", "forward", "reload", "stop".
pub(super) fn history(id: u32, action: &str) {
    let Some(core) = engine(|e| e.tabs.get(&id).map(|t| t.core.clone())) else {
        return;
    };
    unsafe {
        let _ = match action {
            "back" => core.GoBack(),
            "forward" => core.GoForward(),
            "reload" => core.Reload(),
            "stop" => core.Stop(),
            _ => Ok(()),
        };
    }
}

/// Asks every live tab whether a video is playing; answers arrive later and update the list.
pub(super) fn probe_media(app: &AppHandle) {
    let cores: Vec<_> = engine(|e| e.tabs.iter().map(|(id, t)| (*id, t.core.clone())).collect());
    for (id, core) in cores {
        let handle = app.clone();
        unsafe {
            let _ = core.ExecuteScript(
                &HSTRING::from(MEDIA_PROBE),
                &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                    let playing = err.is_ok() && result == "true";
                    handle.state::<Browser>().with_list(|list| list.update(id, |tab| tab.playing = playing));
                    Ok(())
                })),
            );
        }
    }
}

/// Debug only. Evaluates a script in tab `id` and returns its JSON result. Not for the main thread.
#[cfg(debug_assertions)]
pub(super) fn eval(app: &AppHandle, id: u32, js: &str) -> String {
    let (tx, rx) = mpsc::channel();
    let js = js.to_string();
    browser::on_main(app, move || {
        let Some(core) = engine(|e| e.tabs.get(&id).map(|t| t.core.clone())) else {
            let _ = tx.send("ERR no such tab".to_string());
            return;
        };
        let done = tx.clone();
        let started = unsafe {
            core.ExecuteScript(
                &HSTRING::from(js),
                &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                    let _ = done.send(match err {
                        Ok(()) => result,
                        Err(e) => format!("ERR {e}"),
                    });
                    Ok(())
                })),
            )
        };
        if let Err(e) = started {
            let _ = tx.send(format!("ERR {e}"));
        }
    });
    rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap_or_else(|_| "TIMEOUT".into())
}

/// Debug only. Whether the tab's controller is currently visible.
#[cfg(debug_assertions)]
pub(super) fn is_visible(app: &AppHandle, id: u32) -> Option<bool> {
    browser::on_main(app, move || {
        let controller = engine(|e| e.tabs.get(&id).map(|t| t.controller.clone()))?;
        let mut visible = BOOL(0);
        unsafe { controller.IsVisible(&mut visible).ok()? };
        Some(visible.as_bool())
    })
    .flatten()
}

/// Debug only. How many tabs have a live page. Safe from any thread: it touches no COM object.
#[cfg(debug_assertions)]
pub(super) fn live_count() -> usize {
    engine(|e| e.tabs.len())
}

/// Debug only. Whether the profile of tab `id` uses strict tracking prevention.
#[cfg(debug_assertions)]
pub(super) fn tracking_is_strict(app: &AppHandle, id: u32) -> Option<bool> {
    browser::on_main(app, move || {
        let core = engine(|e| e.tabs.get(&id).map(|t| t.core.clone()))?;
        let mut level = COREWEBVIEW2_TRACKING_PREVENTION_LEVEL(0);
        unsafe {
            let profile = core.cast::<ICoreWebView2_13>().ok()?.Profile().ok()?;
            profile.cast::<ICoreWebView2Profile3>().ok()?.PreferredTrackingPreventionLevel(&mut level).ok()?;
        }
        Some(level == COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::names_a_script;

    #[test]
    fn script_downloads_are_known_by_their_name() {
        assert!(names_a_script(&["https://cdn.example/s/Scene.FunScript?sig=1", "", ""]));
        assert!(names_a_script(&["https://cdn.example/dl/9", "attachment; filename=\"Scene one.funscript\"", ""]));
        assert!(names_a_script(&["", "", "Scene one.funscript"]));
        assert!(!names_a_script(&["https://cdn.example/video.mp4", "attachment; filename=\"a.funscript.exe\"", "a.funscript.exe"]));
        assert!(!names_a_script(&["", "", ""]));
    }
}
