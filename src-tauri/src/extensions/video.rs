//! The video clock block: which video plays in front (a tab's or the player's) and where it is.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.video`); every call needs ``video-clock``.
//!
//! The app's own player tells where it is through `extension_player_clock`; a tab's video is
//! asked. While any extension follows, one thread looks every `POLL_MS` and tells them all.
//! What is in front and what is worth telling are decided by `in_front` and `news`, which know
//! nothing of the browser.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use slate_core::extensions::{Installed, Permission};
use slate_core::scripts;
use tauri::AppHandle;

use crate::browser::VideoClock;
use crate::error::AppError;

/// How often a followed tab's video is asked where it is.
const POLL_MS: u64 = 100;
/// How long `video.current` waits for a tab to answer before it says the page has no video.
const ANSWER_MS: u64 = 2000;

/// `VideoSource` of the contract.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Source {
    Tab { tab: u32, page: String, title: String },
    Player { video: i64, title: String },
}

impl Source {
    /// True if `other` is the same video in the same place. A title alone does not make another
    /// source: pages change theirs while they load, and some as they play.
    fn same(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::Tab { tab, page, .. }, Source::Tab { tab: other_tab, page: other_page, .. }) => tab == other_tab && page == other_page,
            (Source::Player { video, .. }, Source::Player { video: other, .. }) => video == other,
            _ => false,
        }
    }
}

/// `VideoClock` of the contract: `time_ms` at the moment `at` of the app's clock.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Clock {
    #[serde(rename = "timeMs")]
    time_ms: f64,
    playing: bool,
    rate: f64,
    at: f64,
}

impl Clock {
    /// A reading taken at `at`, with whatever a page or the player sent made safe to compute with.
    fn read(time_ms: f64, playing: bool, rate: f64, at: f64) -> Clock {
        Clock {
            time_ms: if time_ms.is_finite() { time_ms.max(0.0) } else { 0.0 },
            playing,
            rate: if rate.is_finite() && rate > 0.0 { rate } else { 1.0 },
            // As `slate.time.now()` gives it, so that the two compare.
            at: (at * 10.0).round() / 10.0,
        }
    }
}

/// `Playing` of the contract. `clock` is `None` while the page has no video to read.
#[derive(Clone, Debug, PartialEq, Serialize)]
struct Playing {
    source: Source,
    clock: Option<Clock>,
}

/// The tab in front, as the browser describes it.
#[derive(Clone, Copy)]
struct Tab<'a> {
    id: u32,
    url: &'a str,
    title: &'a str,
}

/// What is in front: the player's video while the player is open (`player` is its last
/// report), otherwise the tab in front with `reading`, the clock of its video if it has one.
fn in_front(player: Option<&Playing>, tab: Option<Tab>, reading: Option<Clock>) -> Option<Playing> {
    if let Some(player) = player {
        return Some(player.clone());
    }
    let tab = tab?;
    Some(Playing { source: Source::Tab { tab: tab.id, page: scripts::page_key(tab.url), title: tab.title.to_string() }, clock: reading })
}

/// What followers are told about `now`, given `last`, what they were told before.
#[derive(Debug, Default, PartialEq)]
struct News {
    /// `video.changed`: another source is in front, or none.
    changed: bool,
    /// `video.clock`: where the video is.
    clock: bool,
}

fn news(last: Option<&Playing>, now: Option<&Playing>) -> News {
    let changed = match (last, now) {
        (Some(last), Some(now)) => !last.source.same(&now.source),
        (None, None) => false,
        _ => true,
    };
    // A page without a video has nothing to tick. That its video went away is said once; on
    // coming to such a page the change has said it already.
    let clock = now.is_some_and(|now| now.clock.is_some() || (!changed && last.is_some_and(|last| last.clock.is_some())));
    News { changed, clock }
}

struct State {
    /// The extensions that follow.
    followers: Vec<String>,
    /// The player's last report, while it is open.
    player: Option<Playing>,
    /// What the followers were told last.
    last: Option<Playing>,
}

static STATE: Mutex<State> = Mutex::new(State { followers: Vec::new(), player: None, last: None });
/// True while the polling thread runs.
static POLLING: AtomicBool = AtomicBool::new(false);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Tells the followers about `now`, if there is news in it. The events go out with the state
/// held, so that the thread and the player cannot tell things in the wrong order.
fn tell(app: &AppHandle, state: &mut State, now: Option<Playing>) {
    if state.followers.is_empty() {
        return;
    }
    let news = news(state.last.as_ref(), now.as_ref());
    for (wanted, name) in [(news.changed, "video.changed"), (news.clock, "video.clock")] {
        if wanted {
            for id in &state.followers {
                crate::extensions::emit(app, id, name, json!(now));
            }
        }
    }
    state.last = now;
}

/// The tab in front and what it shows.
fn front_tab(app: &AppHandle) -> Option<(u32, String, String)> {
    let id = crate::browser::active_tab(app)?;
    let url = crate::browser::tab_url(app, id)?;
    Some((id, url, crate::browser::tab_title(app, id).unwrap_or_default()))
}

/// Looks at what is in front and tells the followers. A tab's video answers later; by then
/// the player may have opened or another tab come in front, so it is all looked at again.
fn look(app: &AppHandle) {
    // The browser is never asked with the state held: it may wait for the main thread, where
    // the player's reports and the tabs' answers arrive and want the state too.
    let player = state().player.clone();
    if player.is_some() {
        tell(app, &mut state(), player);
        return;
    }
    let Some((id, _, _)) = front_tab(app) else {
        let mut state = state();
        let now = in_front(state.player.as_ref(), None, None);
        tell(app, &mut state, now);
        return;
    };
    let answer = app.clone();
    crate::browser::video_clock(app, id, move |clock| {
        let at = crate::extensions::host_ms();
        let Some((front, url, title)) = front_tab(&answer) else { return };
        if front != id {
            // The next look reads the tab that is in front now.
            return;
        }
        let mut state = state();
        let now = in_front(state.player.as_ref(), Some(Tab { id, url: &url, title: &title }), clock.map(|clock| reading(clock, at)));
        tell(&answer, &mut state, now);
    });
}

fn reading(clock: VideoClock, at: f64) -> Clock {
    Clock::read(clock.time_ms, clock.playing, clock.rate, at)
}

/// What is in front now, for `video.current`. Waits for the tab's answer: never call it on
/// the main thread, where that answer arrives.
fn current(app: &AppHandle) -> Option<Playing> {
    let player = state().player.clone();
    if player.is_some() {
        return player;
    }
    let (id, url, title) = front_tab(app)?;
    let (tx, rx) = mpsc::channel();
    crate::browser::video_clock(app, id, move |clock| {
        let _ = tx.send(clock.map(|clock| reading(clock, crate::extensions::host_ms())));
    });
    let clock = rx.recv_timeout(Duration::from_millis(ANSWER_MS)).ok().flatten();
    let player = state().player.clone();
    in_front(player.as_ref(), Some(Tab { id, url: &url, title: &title }), clock)
}

/// Starts telling extension `id`, and the thread that looks, unless it runs.
fn follow(app: &AppHandle, id: &str) {
    {
        let mut state = state();
        if !state.followers.iter().any(|known| known == id) {
            state.followers.push(id.to_string());
        }
    }
    if POLLING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(POLL_MS));
        if state().followers.is_empty() {
            POLLING.store(false, Ordering::SeqCst);
            // An extension may have started following just as this thread was ending.
            if !state().followers.is_empty() && !POLLING.swap(true, Ordering::SeqCst) {
                continue;
            }
            return;
        }
        look(&app);
    });
}

/// Answers `method` (one of `video.*`) for extension `ext`.
pub fn call(app: &AppHandle, ext: &Installed, method: &str, args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::VideoClock) {
        return Err(AppError::NotAllowed);
    }
    match method {
        "video.current" => Ok(json!(current(app))),
        "video.follow" => {
            if args.get("on").and_then(Value::as_bool).ok_or(AppError::NotAllowed)? {
                follow(app, &ext.manifest.id);
            } else {
                stop(app, Some(&ext.manifest.id));
            }
            Ok(Value::Null)
        }
        _ => Err(AppError::NotAllowed),
    }
}

/// Lets go of what extension `id` holds here, or of everything when `None`.
pub fn stop(_app: &AppHandle, id: Option<&str>) {
    let mut state = state();
    match id {
        Some(id) => state.followers.retain(|known| known != id),
        None => {
            state.followers.clear();
            state.player = None;
        }
    }
    if state.followers.is_empty() {
        // Whoever follows next hears what is in front as a change.
        state.last = None;
    }
}

/// The app's own player says where its video is: the same clock a tab's video is read for.
/// `video` is the library video playing, or `None` once the player has closed. Called by the
/// player on play, pause, seek, rate change and a few times a second while playing.
#[tauri::command]
pub fn extension_player_clock(app: AppHandle, video: Option<i64>, title: String, time_ms: f64, playing: bool, rate: f64) {
    let Some(video) = video else {
        state().player = None;
        // The tab behind the player is in front again.
        look(&app);
        return;
    };
    let report = Playing { source: Source::Player { video, title }, clock: Some(Clock::read(time_ms, playing, rate, crate::extensions::host_ms())) };
    let mut state = state();
    state.player = Some(report.clone());
    tell(&app, &mut state, Some(report));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(time_ms: f64) -> Clock {
        Clock::read(time_ms, true, 1.0, 5000.0)
    }

    fn player(video: i64, time_ms: f64) -> Playing {
        Playing { source: Source::Player { video, title: "A film".into() }, clock: Some(clock(time_ms)) }
    }

    fn tab(id: u32, url: &str, reading: Option<Clock>) -> Playing {
        in_front(None, Some(Tab { id, url, title: "A page" }), reading).expect("a tab is in front")
    }

    #[test]
    fn the_player_wins_over_the_tab() {
        let report = player(7, 1000.0);
        let front = in_front(Some(&report), Some(Tab { id: 3, url: "https://a.example/watch", title: "A page" }), Some(clock(20.0)));
        assert_eq!(front, Some(report.clone()));
        assert_eq!(in_front(Some(&report), None, None), Some(report));
    }

    #[test]
    fn a_tab_is_in_front_under_its_address_without_the_fragment() {
        let front = in_front(None, Some(Tab { id: 3, url: "https://a.example/watch?v=1#t=30", title: "A page" }), Some(clock(20.0)));
        let source = Source::Tab { tab: 3, page: "https://a.example/watch?v=1".into(), title: "A page".into() };
        assert_eq!(front, Some(Playing { source, clock: Some(clock(20.0)) }));
    }

    #[test]
    fn a_tab_without_a_video_has_no_clock() {
        let front = tab(3, "https://a.example/", None);
        assert_eq!(front.clock, None);
        assert_eq!(json!(front)["clock"], Value::Null);
    }

    #[test]
    fn nothing_is_in_front_without_player_and_tab() {
        assert_eq!(in_front(None, None, None), None);
    }

    #[test]
    fn a_clock_tick_is_not_a_change() {
        let before = tab(3, "https://a.example/watch", Some(clock(20.0)));
        let after = tab(3, "https://a.example/watch#later", Some(clock(120.0)));
        assert_eq!(news(Some(&before), Some(&after)), News { changed: false, clock: true });
        assert_eq!(news(Some(&player(7, 0.0)), Some(&player(7, 100.0))), News { changed: false, clock: true });
    }

    #[test]
    fn another_title_is_not_a_change() {
        let before = tab(3, "https://a.example/watch", Some(clock(20.0)));
        let mut after = before.clone();
        after.source = Source::Tab { tab: 3, page: "https://a.example/watch".into(), title: "Loaded".into() };
        assert!(!news(Some(&before), Some(&after)).changed);
    }

    #[test]
    fn another_page_tab_or_player_is_a_change() {
        let here = tab(3, "https://a.example/watch", Some(clock(20.0)));
        let other_page = tab(3, "https://a.example/other", Some(clock(0.0)));
        let other_tab = tab(4, "https://a.example/watch", Some(clock(0.0)));
        let both = News { changed: true, clock: true };
        assert_eq!(news(Some(&here), Some(&other_page)), both);
        assert_eq!(news(Some(&here), Some(&other_tab)), both);
        assert_eq!(news(Some(&here), Some(&player(7, 0.0))), both);
        assert_eq!(news(Some(&player(7, 0.0)), Some(&player(8, 0.0))), both);
        assert_eq!(news(Some(&player(7, 0.0)), Some(&here)), both);
        assert_eq!(news(None, Some(&here)), both);
    }

    #[test]
    fn nothing_left_is_a_change_told_once() {
        let here = tab(3, "https://a.example/watch", Some(clock(20.0)));
        assert_eq!(news(Some(&here), None), News { changed: true, clock: false });
        assert_eq!(news(None, None), News::default());
    }

    #[test]
    fn a_page_without_a_video_is_quiet_after_it_was_told() {
        let with = tab(3, "https://a.example/watch", Some(clock(20.0)));
        let without = tab(3, "https://a.example/watch", None);
        // Coming to it is a change, which says there is no clock.
        assert_eq!(news(None, Some(&without)), News { changed: true, clock: false });
        assert_eq!(news(Some(&without), Some(&without)), News::default());
        // The video went away while the page stayed: said once, as a clock.
        assert_eq!(news(Some(&with), Some(&without)), News { changed: false, clock: true });
        assert_eq!(news(Some(&without), Some(&with)), News { changed: false, clock: true });
    }

    #[test]
    fn it_is_written_as_the_contract_spells_it() {
        let front = tab(3, "https://a.example/watch", Some(Clock::read(1500.0, true, 2.0, 5000.04)));
        assert_eq!(
            json!(front),
            json!({ "source": { "kind": "tab", "tab": 3, "page": "https://a.example/watch", "title": "A page" }, "clock": { "timeMs": 1500.0, "playing": true, "rate": 2.0, "at": 5000.0 } })
        );
        assert_eq!(json!(player(7, 0.0))["source"], json!({ "kind": "player", "video": 7, "title": "A film" }));
    }

    #[test]
    fn a_reading_is_made_safe() {
        let read = Clock::read(f64::NAN, false, 0.0, 1.0);
        assert_eq!((read.time_ms, read.rate), (0.0, 1.0));
        assert_eq!(Clock::read(-5.0, true, f64::INFINITY, 1.0).time_ms, 0.0);
    }
}
