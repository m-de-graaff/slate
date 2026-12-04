//! The panic key: a keyboard combination (`Ctrl+Shift+F12`), registered as a global shortcut,
//! or a mouse button with optional modifiers (`Mouse4`, `Ctrl+Mouse5`), watched with a
//! low-level mouse hook that is only installed when a mouse button is chosen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

/// A mouse button and the modifier keys held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseCombo {
    /// 3 = middle, 4 = back (X1), 5 = forward (X2).
    pub button: u8,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
}

/// Reads `Mouse4`, `Ctrl+Shift+Mouse5` and the like. `None` for anything that is not a mouse
/// button. The middle button is only accepted with a modifier, since it is used for so much.
pub fn parse_mouse(spec: &str) -> Option<MouseCombo> {
    let mut combo = MouseCombo { button: 0, ctrl: false, shift: false, alt: false, win: false };
    for part in spec.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => combo.ctrl = true,
            "shift" => combo.shift = true,
            "alt" => combo.alt = true,
            "super" | "win" | "meta" => combo.win = true,
            "mouse3" if combo.button == 0 => combo.button = 3,
            "mouse4" if combo.button == 0 => combo.button = 4,
            "mouse5" if combo.button == 0 => combo.button = 5,
            _ => return None,
        }
    }
    let modified = combo.ctrl || combo.shift || combo.alt || combo.win;
    match combo.button {
        4 | 5 => Some(combo),
        3 if modified => Some(combo),
        _ => None,
    }
}

static MOUSE_TARGET: Mutex<Option<MouseCombo>> = Mutex::new(None);
static PAUSED: AtomicBool = AtomicBool::new(false);

/// The panic key asked for cannot be used: the system refused it, or it is not a key at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unusable;

/// Makes `spec` the panic key, replacing whatever was before. `Err` if it cannot be used, in
/// which case nothing is listening any more: the caller puts the old one back.
pub fn apply(app: &AppHandle, spec: &str) -> Result<(), Unusable> {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    if let Some(combo) = parse_mouse(spec) {
        *MOUSE_TARGET.lock().unwrap() = Some(combo);
        return mouse::install(app.clone());
    }
    *MOUSE_TARGET.lock().unwrap() = None;
    shortcuts.register(spec).map_err(|_| Unusable)
}

/// While the panic key is being chosen it must not fire: the new key may be the old one.
pub fn set_paused(app: &AppHandle, paused: bool) {
    PAUSED.store(paused, Ordering::SeqCst);
    let spec = app.state::<crate::state::AppState>().settings().panic_hotkey;
    if parse_mouse(&spec).is_some() {
        return;
    }
    let shortcuts = app.global_shortcut();
    if paused {
        let _ = shortcuts.unregister_all();
    } else if !shortcuts.is_registered(spec.as_str()) {
        let _ = shortcuts.register(spec.as_str());
    }
}

fn fire(app: &AppHandle) {
    let app = app.clone();
    // Never on the hook's thread: the hook must answer Windows at once.
    std::thread::spawn(move || crate::lockwatch::toggle_panic(&app));
}

/// How soon after a press a page may still open a window because of it. A page opening one in
/// its click handler does so within a few hundred milliseconds; timed and late popups, which
/// the engine still counts as caused by the click for seconds after, come later.
pub const PRESS_WINDOW_MS: u64 = 1500;

/// True when `last` (a press, in milliseconds of the system clock) was no more than `window`
/// before `now`.
pub fn recent(now: u64, last: u64, window: u64) -> bool {
    last != 0 && now >= last && now - last <= window
}

/// True when the user clicked, or pressed Enter or Space, in the app just now.
pub fn pressed_recently() -> bool {
    mouse::pressed_recently()
}

/// Starts watching for presses in the app. Records only when one happened, never what was
/// pressed beyond that. Also serves a mouse-button panic key.
pub fn watch(app: &AppHandle) {
    let _ = mouse::install(app.clone());
}

#[cfg(windows)]
mod mouse {
    use super::{fire, MouseCombo, MOUSE_TARGET, PAUSED};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::OnceLock;
    use tauri::AppHandle;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT, VK_SPACE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, SetWindowsHookExW, KBDLLHOOKSTRUCT, MSG,
        MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDOWN,
        WM_XBUTTONDOWN, WM_XBUTTONUP,
    };

    static APP: OnceLock<AppHandle> = OnceLock::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    /// A press that was taken; its release is taken too, so no program sees half a click.
    static SWALLOWING: AtomicBool = AtomicBool::new(false);
    /// When the user last clicked or pressed Enter or Space in the app: system clock, ms.
    static LAST_PRESS: AtomicU64 = AtomicU64::new(0);

    fn ours_in_front() -> bool {
        let mut process = 0u32;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
        process == std::process::id()
    }

    fn note_press() {
        if ours_in_front() {
            LAST_PRESS.store(unsafe { GetTickCount64() }, Ordering::SeqCst);
        }
    }

    pub fn pressed_recently() -> bool {
        super::recent(unsafe { GetTickCount64() }, LAST_PRESS.load(Ordering::SeqCst), super::PRESS_WINDOW_MS)
    }

    unsafe extern "system" fn key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 == WM_KEYDOWN {
            let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            if info.vkCode == VK_RETURN.0 as u32 || info.vkCode == VK_SPACE.0 as u32 {
                note_press();
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    fn held(key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
        unsafe { GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0 }
    }

    fn matches(target: MouseCombo, button: u8) -> bool {
        target.button == button
            && held(VK_CONTROL) == target.ctrl
            && held(VK_SHIFT) == target.shift
            && held(VK_MENU) == target.alt
            && (held(VK_LWIN) || held(VK_RWIN)) == target.win
    }

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let message = wparam.0 as u32;
            if matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
                note_press();
            }
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let button = match message {
                WM_MBUTTONDOWN | WM_MBUTTONUP => 3,
                WM_XBUTTONDOWN | WM_XBUTTONUP => match (info.mouseData >> 16) as u16 {
                    1 => 4,
                    2 => 5,
                    _ => 0,
                },
                _ => 0,
            };
            if button != 0 {
                let down = matches!(message, WM_MBUTTONDOWN | WM_XBUTTONDOWN);
                if !down && SWALLOWING.swap(false, Ordering::SeqCst) {
                    return LRESULT(1);
                }
                let target = *MOUSE_TARGET.lock().unwrap();
                if down && !PAUSED.load(Ordering::SeqCst) && target.is_some_and(|t| matches(t, button)) {
                    SWALLOWING.store(true, Ordering::SeqCst);
                    if let Some(app) = APP.get() {
                        fire(app);
                    }
                    return LRESULT(1);
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Installs the hooks once, on a thread of their own that pumps messages for them. They stay
    /// for the life of the app.
    pub fn install(app: AppHandle) -> Result<(), super::Unusable> {
        let _ = APP.set(app);
        if INSTALLED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let installed = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0) };
            let ok = installed.is_ok();
            // Without it, Enter on a link just does not count as a press: popups are held.
            let _ = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), None, 0) };
            let _ = tx.send(ok);
            if !ok {
                return;
            }
            let mut message = MSG::default();
            while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {}
        });
        if rx.recv().unwrap_or(false) {
            Ok(())
        } else {
            INSTALLED.store(false, Ordering::SeqCst);
            Err(super::Unusable)
        }
    }
}

#[cfg(not(windows))]
mod mouse {
    pub fn install(_app: tauri::AppHandle) -> Result<(), super::Unusable> {
        Err(super::Unusable)
    }

    pub fn pressed_recently() -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_buttons_are_read_with_their_modifiers() {
        assert_eq!(parse_mouse("Mouse4"), Some(MouseCombo { button: 4, ctrl: false, shift: false, alt: false, win: false }));
        assert_eq!(parse_mouse("Ctrl+Shift+Mouse5"), Some(MouseCombo { button: 5, ctrl: true, shift: true, alt: false, win: false }));
        assert_eq!(parse_mouse("alt + mouse3").map(|c| (c.button, c.alt)), Some((3, true)));
    }

    #[test]
    fn a_press_counts_only_for_a_moment() {
        assert!(recent(10_000, 9_000, PRESS_WINDOW_MS));
        assert!(recent(10_000, 10_000, PRESS_WINDOW_MS));
        assert!(!recent(10_000, 8_000, PRESS_WINDOW_MS), "a timed popup two seconds on");
        assert!(!recent(10_000, 0, PRESS_WINDOW_MS), "never pressed");
        assert!(!recent(10_000, 11_000, PRESS_WINDOW_MS));
    }

    #[test]
    fn keys_and_a_bare_middle_button_are_not_mouse_combos() {
        assert_eq!(parse_mouse("Ctrl+Shift+F12"), None);
        assert_eq!(parse_mouse("Mouse3"), None, "the middle button alone is too common");
        assert_eq!(parse_mouse("Mouse4+Mouse5"), None);
        assert_eq!(parse_mouse("Ctrl"), None);
        assert_eq!(parse_mouse("Mouse1"), None);
    }
}
