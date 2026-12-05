use std::thread;
use std::time::{Duration, SystemTime};

use tauri::{AppHandle, Emitter, Manager};

use crate::settings::Settings;
use crate::state::AppState;

pub const POLL_SECS: u64 = 5;
/// The profile's cookies and tabs are saved every this many polls (30 seconds).
pub const SAVE_EVERY_TICKS: u32 = 6;
/// A gap this long between two polls means the machine was asleep.
pub const RESUME_GAP_SECS: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LockReason {
    OsLocked,
    Resumed,
    Idle,
}

pub struct Probe {
    pub idle_secs: u64,
    pub tick_gap_secs: u64,
    pub os_locked: bool,
    /// A tab is playing audio or video. Watching counts as activity.
    pub media_active: bool,
}

pub fn decide(probe: &Probe, settings: &Settings) -> Option<LockReason> {
    if settings.lock_on_os_lock && probe.os_locked {
        return Some(LockReason::OsLocked);
    }
    if settings.lock_on_os_lock && probe.tick_gap_secs >= RESUME_GAP_SECS {
        return Some(LockReason::Resumed);
    }
    if settings.idle_lock_secs > 0 && !probe.media_active && probe.idle_secs >= settings.idle_lock_secs {
        return Some(LockReason::Idle);
    }
    None
}

/// How long nothing has happened: no input, and nothing playing. When a video stops, the idle
/// time starts counting from then, so pausing after a long film does not lock at once.
pub fn quiet_secs(input_idle_secs: u64, since_media_secs: Option<u64>) -> u64 {
    since_media_secs.map_or(input_idle_secs, |since| input_idle_secs.min(since))
}

/// The single path by which the app locks: stop any device, hide (for the panic key), save what the profile
/// remembers, destroy every tab and its
/// working folder, then close the session. A tab whose opening was already under way when the
/// session closed is destroyed by the second sweep.
pub fn lock_app(app: &AppHandle, hide: bool) {
    // Devices stop first, whatever happens next: extensions drive them.
    crate::extensions::shut(app);
    app.state::<crate::scripts::Scripts>().shut();
    if hide {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
    }
    // Hidden first when the panic key was pressed; then remember, then destroy.
    crate::browser::save_session(app, !hide);
    crate::browser::shutdown(app);
    if app.state::<AppState>().lock() {
        let _ = app.emit("session-locked", ());
    }
    crate::browser::shutdown(app);
}

/// Panic key: visible window -> lock and hide. Hidden window -> show the launch screen.
pub fn toggle_panic(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(true) {
        lock_app(app, true);
    } else {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn spawn(app: AppHandle) {
    thread::spawn(move || {
        let mut last_tick = SystemTime::now();
        let mut ticks = 0u32;
        let mut last_media: Option<SystemTime> = None;
        loop {
            thread::sleep(Duration::from_secs(POLL_SECS));
            let now = SystemTime::now();
            let tick_gap_secs = now.duration_since(last_tick).map(|d| d.as_secs()).unwrap_or(0);
            last_tick = now;
            // Answers to this probe arrive before the next tick and are read then.
            crate::browser::probe_media(&app);
            let media_active = app.state::<crate::browser::Browser>().media_active() || crate::library::playing();
            if media_active {
                last_media = Some(now);
            }
            let since_media = last_media.and_then(|at| now.duration_since(at).ok()).map(|d| d.as_secs());
            let probe = Probe {
                idle_secs: quiet_secs(os::idle_secs(), since_media),
                tick_gap_secs,
                os_locked: os::os_locked(),
                media_active,
            };
            let settings = app.state::<AppState>().settings();
            if decide(&probe, &settings).is_some() {
                lock_app(&app, false);
            }
            ticks = ticks.wrapping_add(1);
            if ticks.is_multiple_of(SAVE_EVERY_TICKS) {
                crate::browser::save_session(&app, true);
            }
        }
    });
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;

    use windows::core::PWSTR;
    use windows::Win32::System::RemoteDesktop::{
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
    };
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    /// Seconds since the last keyboard or mouse input anywhere in the Windows session.
    pub fn idle_secs() -> u64 {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        unsafe {
            if GetLastInputInfo(&mut info).as_bool() {
                (GetTickCount().wrapping_sub(info.dwTime) / 1000) as u64
            } else {
                0
            }
        }
    }

    /// True while the Windows session is locked (Win+L, lock screen).
    pub fn os_locked() -> bool {
        // WTS_SESSIONSTATE_LOCK is 0 on Windows 8 and later.
        const SESSION_LOCKED: i32 = 0;
        unsafe {
            let mut buffer = PWSTR::null();
            let mut bytes = 0u32;
            let ok = WTSQuerySessionInformationW(
                Some(WTS_CURRENT_SERVER_HANDLE),
                WTS_CURRENT_SESSION,
                WTSSessionInfoEx,
                &mut buffer,
                &mut bytes,
            )
            .is_ok();
            if !ok || buffer.is_null() {
                return false;
            }
            let info = buffer.0 as *const WTSINFOEXW;
            let locked =
                (*info).Level == 1 && (*info).Data.WTSInfoExLevel1.SessionFlags == SESSION_LOCKED;
            WTSFreeMemory(buffer.0 as *mut c_void);
            locked
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn idle_secs() -> u64 {
        0
    }

    pub fn os_locked() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn quiet() -> Probe {
        Probe { idle_secs: 0, tick_gap_secs: POLL_SECS, os_locked: false, media_active: false }
    }

    #[test]
    fn nothing_happening_means_no_lock() {
        assert_eq!(decide(&quiet(), &Settings::default()), None);
    }

    #[test]
    fn idle_locks_at_the_threshold_and_not_before() {
        let s = Settings::default();
        assert_eq!(decide(&Probe { idle_secs: 299, ..quiet() }, &s), None);
        assert_eq!(decide(&Probe { idle_secs: 300, ..quiet() }, &s), Some(LockReason::Idle));
    }

    #[test]
    fn a_playing_video_holds_off_the_idle_lock_and_the_count_restarts_when_it_stops() {
        let s = Settings::default();
        assert_eq!(decide(&Probe { idle_secs: 99_999, media_active: true, ..quiet() }, &s), None);
        // Untouched for an hour, but the film only ended a minute ago: not idle yet.
        assert_eq!(quiet_secs(3600, Some(60)), 60);
        assert_eq!(decide(&Probe { idle_secs: quiet_secs(3600, Some(60)), ..quiet() }, &s), None);
        assert_eq!(decide(&Probe { idle_secs: quiet_secs(3600, Some(300)), ..quiet() }, &s), Some(LockReason::Idle));
        // Recent input still counts; with nothing ever played, only input counts.
        assert_eq!(quiet_secs(10, Some(600)), 10);
        assert_eq!(quiet_secs(400, None), 400);
    }

    #[test]
    fn idle_lock_can_be_disabled_with_zero() {
        let s = Settings { idle_lock_secs: 0, ..Settings::default() };
        assert_eq!(decide(&Probe { idle_secs: 99_999, ..quiet() }, &s), None);
    }

    #[test]
    fn windows_lock_and_resume_from_sleep_lock_the_app() {
        let s = Settings::default();
        assert_eq!(decide(&Probe { os_locked: true, ..quiet() }, &s), Some(LockReason::OsLocked));
        assert_eq!(
            decide(&Probe { tick_gap_secs: RESUME_GAP_SECS, ..quiet() }, &s),
            Some(LockReason::Resumed)
        );
    }

    #[test]
    fn os_lock_setting_off_ignores_windows_lock_and_resume() {
        let s = Settings { lock_on_os_lock: false, ..Settings::default() };
        assert_eq!(decide(&Probe { os_locked: true, ..quiet() }, &s), None);
        assert_eq!(decide(&Probe { tick_gap_secs: 3600, ..quiet() }, &s), None);
    }

    #[test]
    fn idle_lock_is_paused_while_media_plays() {
        let s = Settings::default();
        let watching = Probe { idle_secs: 99_999, media_active: true, ..quiet() };
        assert_eq!(decide(&watching, &s), None);
        assert_eq!(decide(&Probe { media_active: false, ..watching }, &s), Some(LockReason::Idle));
    }

    #[test]
    fn media_does_not_stop_windows_lock_or_resume_from_locking() {
        let s = Settings::default();
        assert_eq!(
            decide(&Probe { os_locked: true, media_active: true, ..quiet() }, &s),
            Some(LockReason::OsLocked)
        );
        assert_eq!(
            decide(&Probe { tick_gap_secs: RESUME_GAP_SECS, media_active: true, ..quiet() }, &s),
            Some(LockReason::Resumed)
        );
    }
}
