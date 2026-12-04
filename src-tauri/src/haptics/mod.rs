//! Devices that follow a video: a funscript played on the devices Slate drives over Bluetooth
//! itself (The Handy, the Svakom Sam Neo 2), and on whatever Intiface has connected, in step
//! with the video's clock. The app's own player reports its clock; see
//! `docs/plans/2026-12-04-device-sync.md`.

pub mod bluetooth;
pub mod buttplug;
pub mod folder;
pub mod make;
pub mod marks;
pub mod online;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slate_core::motion::{Region, Tuning};
use slate_core::kept;
use slate_core::scripts::{self, Attached, PageScript, Script};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::browser::VideoClock;
use crate::error::AppError;
use crate::state::AppState;
use bluetooth::{Bluetooth, BluetoothStatus};
use buttplug::{Client, Command, Device, Status};

type CmdResult<T> = Result<T, AppError>;

/// The user's choices, kept in the profile's encrypted database: they say what the app is
/// used for, so they never go in the plain settings file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub address: String,
    /// Milliseconds the device is sent ahead of the picture, to make up for its own delay.
    pub offset_ms: i64,
    /// The part of the full stroke (or intensity) used, 0 to 100.
    pub low: u8,
    pub high: u8,
    /// A folder of the user's own scripts, searched by name. Empty for none.
    pub folder: String,
    /// Badge video links on web pages that a script in the folder fits.
    pub mark_pages: bool,
    /// Look for scripts online by the video's title. Off unless the user turns it on.
    pub online: bool,
    /// Find and drive devices over Bluetooth, Slate's own way, from unlock on.
    pub bluetooth: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { address: "ws://127.0.0.1:12345".to_string(), offset_ms: 0, low: 0, high: 100, folder: String::new(), mark_pages: false, online: false, bluetooth: false }
    }
}

const PREFS_KEY: &str = "haptics";

/// Where the video is: `video_ms` at `at`, moving at `rate` while playing.
#[derive(Clone, Copy, Debug)]
struct Clock {
    video_ms: f64,
    at: Instant,
    playing: bool,
    rate: f64,
    /// Bumped on every jump, so moves are worked out afresh.
    jumps: u64,
}

impl Clock {
    fn now_ms(&self) -> f64 {
        if self.playing {
            self.video_ms + self.at.elapsed().as_secs_f64() * 1000.0 * self.rate
        } else {
            self.video_ms
        }
    }
}

/// How far the reported time may differ from where the clock thought it was before it counts
/// as a jump (a seek) rather than drift.
const JUMP_MS: f64 = 400.0;

/// Whose clock the device follows: the app's player, or the video in a tab.
#[derive(Clone, Debug, Default, PartialEq)]
enum Source {
    #[default]
    Nothing,
    Library,
    Tab { id: u32, info: PageScript },
}

/// How often a followed tab's video is asked where it is; the clock runs on between answers.
const TAB_POLL_MS: u64 = 100;

pub struct Haptics {
    client: Mutex<Option<Client>>,
    bluetooth: Mutex<Option<Bluetooth>>,
    script: Mutex<Option<Arc<Script>>>,
    clock: Mutex<Clock>,
    prefs: Mutex<Prefs>,
    driving: AtomicBool,
    source: Mutex<Source>,
    /// The last clock read from the followed tab, for the sync bar.
    tab_clock: Mutex<Option<VideoClock>>,
    following: AtomicBool,
    making: make::Making,
    folder: folder::Folder,
    marks: marks::Marks,
    online: online::Online,
    /// Who asked for the script the user is fetching from a site, until when.
    catch: Mutex<Option<(Target, Instant)>>,
}

/// What a script fetched from a site is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Video(i64),
    Page { tab: u32, url: String },
}

/// How long after opening a match a downloaded script is still taken for it.
const CATCH_FOR: Duration = Duration::from_secs(15 * 60);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Default for Haptics {
    fn default() -> Self {
        Self {
            client: Mutex::new(None),
            bluetooth: Mutex::new(None),
            script: Mutex::new(None),
            clock: Mutex::new(Clock { video_ms: 0.0, at: Instant::now(), playing: false, rate: 1.0, jumps: 0 }),
            prefs: Mutex::new(Prefs::default()),
            driving: AtomicBool::new(false),
            source: Mutex::new(Source::Nothing),
            tab_clock: Mutex::new(None),
            following: AtomicBool::new(false),
            making: make::Making::default(),
            folder: folder::Folder::default(),
            marks: marks::Marks::default(),
            online: online::Online::default(),
            catch: Mutex::new(None),
        }
    }
}

impl Haptics {
    /// Sends `command` to whichever connection has the device it names: Slate's own Bluetooth
    /// for numbers from `bluetooth::FIRST_INDEX` on, Intiface below. Stopping goes to both.
    fn send(&self, command: Command) {
        let ours = match command {
            Command::Linear { device, .. } | Command::Scalar { device, .. } => Some(device >= bluetooth::FIRST_INDEX),
            Command::Scan | Command::StopAll => None,
        };
        if ours != Some(true) {
            if let Some(client) = lock(&self.client).as_ref() {
                client.send(command.clone());
            }
        }
        if ours != Some(false) {
            if let Some(bluetooth) = lock(&self.bluetooth).as_ref() {
                match command {
                    Command::Scan => bluetooth.search(),
                    command => bluetooth.send(command),
                }
            }
        }
    }

    /// Every device there is to drive, Slate's own and Intiface's.
    fn devices(&self) -> Vec<Device> {
        let mut devices = lock(&self.bluetooth).as_ref().map(Bluetooth::devices).unwrap_or_default();
        devices.extend(lock(&self.client).as_ref().map(Client::devices).unwrap_or_default());
        devices
    }

    /// The connection to Intiface.
    pub fn status(&self) -> Status {
        lock(&self.client).as_ref().map(Client::status).unwrap_or_default()
    }

    pub fn bluetooth_status(&self) -> BluetoothStatus {
        lock(&self.bluetooth).as_ref().map(Bluetooth::status).unwrap_or_default()
    }

    /// Turns Slate's own Bluetooth on or off. Off stops its devices and lets them go.
    fn set_bluetooth(app: &AppHandle, on: bool) {
        let haptics = app.state::<Haptics>();
        let mut bluetooth = lock(&haptics.bluetooth);
        match (on, bluetooth.is_some()) {
            (true, false) => {
                *bluetooth = Some(Bluetooth::start());
                drop(bluetooth);
                Haptics::drive(app);
            }
            (false, true) => *bluetooth = None,
            _ => {}
        }
    }

    /// A device can be driven, or Intiface is there to offer one.
    fn connected(&self) -> bool {
        self.status().connected || !self.devices().is_empty()
    }

    /// Stops every device and forgets the script and the connection. On lock and panic.
    pub fn shut(&self) {
        self.making.clear();
        self.folder.clear();
        self.marks.clear();
        self.online.clear();
        *lock(&self.catch) = None;
        *lock(&self.source) = Source::Nothing;
        *lock(&self.tab_clock) = None;
        *lock(&self.script) = None;
        lock(&self.clock).playing = false;
        if let Some(client) = lock(&self.client).take() {
            client.send(Command::StopAll);
        }
        // Dropping it stops its devices and disconnects them.
        lock(&self.bluetooth).take();
        *lock(&self.prefs) = Prefs::default();
    }

    fn set_clock(&self, video_ms: f64, playing: bool, rate: f64) {
        let mut clock = lock(&self.clock);
        let expected = clock.now_ms();
        if (expected - video_ms).abs() > JUMP_MS || playing != clock.playing {
            clock.jumps += 1;
        }
        *clock = Clock { video_ms, at: Instant::now(), playing, rate: if rate > 0.0 { rate } else { 1.0 }, jumps: clock.jumps };
    }

    /// True while the user is fetching a script from a site for a video or page: a script
    /// download is then taken instead of cancelled.
    pub fn wants_script(&self) -> bool {
        lock(&self.catch).as_ref().is_some_and(|(_, until)| Instant::now() < *until)
    }

    /// Stops following tab `id`, if it is the one followed.
    fn stop_tab(&self, id: u32) {
        let mut source = lock(&self.source);
        if matches!(&*source, Source::Tab { id: followed, .. } if *followed == id) {
            *source = Source::Nothing;
            *lock(&self.script) = None;
            *lock(&self.tab_clock) = None;
        }
    }

    /// The tab followed now, and the script it plays.
    fn followed_tab(&self) -> Option<(u32, PageScript)> {
        match &*lock(&self.source) {
            Source::Tab { id, info } => Some((*id, info.clone())),
            _ => None,
        }
    }

    /// Plays `script` in step with the video in tab `id`, until the tab goes elsewhere.
    fn follow_tab(app: &AppHandle, id: u32, info: PageScript, script: Script) {
        let haptics = app.state::<Haptics>();
        *lock(&haptics.source) = Source::Tab { id, info };
        *lock(&haptics.script) = Some(Arc::new(script));
        *lock(&haptics.tab_clock) = None;
        haptics.set_clock(0.0, false, 1.0);
        Haptics::drive(app);
        if haptics.following.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        thread::spawn(move || {
            let haptics = app.state::<Haptics>();
            loop {
                thread::sleep(Duration::from_millis(TAB_POLL_MS));
                let Some((id, info)) = haptics.followed_tab() else {
                    haptics.following.store(false, Ordering::SeqCst);
                    // A tab may have been followed again just as this thread was ending.
                    if haptics.followed_tab().is_some() && !haptics.following.swap(true, Ordering::SeqCst) {
                        continue;
                    }
                    return;
                };
                // Going to another page, or closing the tab, ends it.
                let here = crate::browser::tab_url(&app, id).map(|url| scripts::page_key(&url));
                if here.as_deref() != Some(info.page.as_str()) {
                    haptics.stop_tab(id);
                    continue;
                }
                let answer = app.clone();
                crate::browser::video_clock(&app, id, move |clock| {
                    let haptics = answer.state::<Haptics>();
                    if haptics.followed_tab().map(|(followed, _)| followed) != Some(id) {
                        return;
                    }
                    *lock(&haptics.tab_clock) = clock;
                    match clock {
                        Some(clock) => haptics.set_clock(clock.time_ms.max(0.0), clock.playing, clock.rate),
                        None => {
                            let at = lock(&haptics.clock).now_ms();
                            haptics.set_clock(at, false, 1.0);
                        }
                    }
                });
            }
        });
    }

    /// Starts the thread that turns the script and the clock into device commands, once.
    fn drive(app: &AppHandle) {
        let haptics = app.state::<Haptics>();
        if haptics.driving.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        thread::spawn(move || {
            let haptics = app.state::<Haptics>();
            let mut plan = Plan::default();
            loop {
                thread::sleep(Duration::from_millis(15));
                let script = lock(&haptics.script).clone();
                let clock = *lock(&haptics.clock);
                let prefs = lock(&haptics.prefs).clone();
                let devices = haptics.devices();
                for command in plan.step(script.as_deref(), &clock, &prefs, &devices) {
                    haptics.send(command);
                }
            }
        });
    }
}

/// What has been sent, so that each move goes out once.
#[derive(Default)]
struct Plan {
    /// Per movable device: the time of the action it is moving to, and the jump count then.
    targets: Vec<(u32, u64, u64)>,
    /// Per intensity device: the value last sent.
    levels: Vec<(u32, f64)>,
    last_level_at: Option<Instant>,
}

impl Plan {
    fn step(&mut self, script: Option<&Script>, clock: &Clock, prefs: &Prefs, devices: &[Device]) -> Vec<Command> {
        let mut out = Vec::new();
        let active = script.is_some() && clock.playing;
        if !active {
            // Movers stay where they are; buzzing stops.
            for (device, level) in self.levels.iter_mut() {
                if *level > 0.0 {
                    out.push(Command::Scalar { device: *device, value: 0.0 });
                    *level = 0.0;
                }
            }
            self.targets.clear();
            return out;
        }
        let script = script.unwrap();
        let t = (clock.now_ms() + prefs.offset_ms as f64).max(0.0) as u64;
        for device in devices {
            if device.can_move() {
                let Some(next) = script.next_after(t) else { continue };
                let known = self.targets.iter().position(|(d, ..)| *d == device.index);
                let fresh = known.is_none_or(|i| self.targets[i].1 != next.at || self.targets[i].2 != clock.jumps);
                if fresh {
                    let duration = ((next.at - t) as f64 / clock.rate.max(0.1)).round().max(1.0) as u32;
                    out.push(Command::Linear {
                        device: device.index,
                        position: scripts::in_range(next.pos, prefs.low, prefs.high),
                        duration_ms: duration,
                    });
                    match known {
                        Some(i) => self.targets[i] = (device.index, next.at, clock.jumps),
                        None => self.targets.push((device.index, next.at, clock.jumps)),
                    }
                }
            } else if !device.scalars.is_empty() {
                // Intensity follows how fast the script moves, at most ten times a second.
                if self.last_level_at.is_some_and(|at| at.elapsed() < Duration::from_millis(100)) {
                    continue;
                }
                let speed = script.speed_at(t);
                let value = if speed < 0.02 { 0.0 } else { scripts::in_range((speed * 100.0).round() as u8, prefs.low, prefs.high) };
                let known = self.levels.iter().position(|(d, _)| *d == device.index);
                let last = known.map_or(-1.0, |i| self.levels[i].1);
                if (value - last).abs() >= 0.03 {
                    out.push(Command::Scalar { device: device.index, value });
                    match known {
                        Some(i) => self.levels[i].1 = value,
                        None => self.levels.push((device.index, value)),
                    }
                }
            }
        }
        if devices.iter().any(|d| !d.can_move() && !d.scalars.is_empty()) {
            self.last_level_at = Some(Instant::now());
        }
        out
    }
}

fn load_prefs(state: &AppState) -> Prefs {
    state
        .with_session(|session| Ok(slate_core::db::get_meta(session.db(), PREFS_KEY)?))
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Everything the Devices page shows.
#[derive(Serialize)]
pub struct Overview {
    pub status: Status,
    pub bluetooth: BluetoothStatus,
    pub prefs: Prefs,
}

/// Right after a profile opens: its haptics settings take effect at once (stroke range,
/// offset, marks, looking online), not only once the settings screen has been opened.
pub fn opened(app: &AppHandle) {
    let prefs = load_prefs(&app.state::<AppState>());
    *lock(&app.state::<Haptics>().prefs) = prefs.clone();
    if prefs.bluetooth {
        Haptics::set_bluetooth(app, true);
    }
    if prefs.mark_pages && (prefs.online || !prefs.folder.trim().is_empty()) {
        marks::Marks::start(app);
    }
}

#[tauri::command]
pub fn haptics_status(app: AppHandle, haptics: State<'_, Haptics>, state: State<'_, AppState>) -> CmdResult<Overview> {
    state.with_session(|_| Ok(()))?;
    let prefs = load_prefs(&state);
    *lock(&haptics.prefs) = prefs.clone();
    if prefs.mark_pages && (prefs.online || !prefs.folder.trim().is_empty()) {
        marks::Marks::start(&app);
    }
    Ok(Overview { status: haptics.status(), bluetooth: haptics.bluetooth_status(), prefs })
}

/// Turns Slate's own Bluetooth on (finding and connecting The Handy and the Sam Neo 2) or off,
/// and remembers the choice for the next unlock.
#[tauri::command]
pub fn haptics_bluetooth(app: AppHandle, state: State<'_, AppState>, on: bool) -> CmdResult<BluetoothStatus> {
    let mut prefs = load_prefs(&state);
    prefs.bluetooth = on;
    save_prefs(&state, &prefs)?;
    let haptics = app.state::<Haptics>();
    lock(&haptics.prefs).bluetooth = on;
    Haptics::set_bluetooth(&app, on);
    Ok(haptics.bluetooth_status())
}

#[tauri::command]
pub async fn haptics_connect(app: AppHandle, address: String) -> CmdResult<Status> {
    let state = app.state::<AppState>();
    state.with_session(|_| Ok(()))?;
    let haptics = app.state::<Haptics>();
    lock(&haptics.client).take();
    let address = address.trim().to_string();
    let joined = tauri::async_runtime::spawn_blocking(move || Client::connect(&address).map(|c| (c, address)))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    match joined {
        Ok((client, address)) => {
            *lock(&haptics.client) = Some(client);
            let mut prefs = load_prefs(&state);
            prefs.address = address;
            save_prefs(&state, &prefs)?;
            *lock(&haptics.prefs) = prefs;
            Haptics::drive(&app);
            // The device list arrives just after the handshake.
            thread::sleep(Duration::from_millis(300));
            Ok(haptics.status())
        }
        Err(reason) => Ok(Status { error: Some(reason), ..Status::default() }),
    }
}

#[tauri::command]
pub fn haptics_disconnect(haptics: State<'_, Haptics>) {
    if let Some(client) = lock(&haptics.client).take() {
        client.send(Command::StopAll);
    }
}

#[tauri::command]
pub fn haptics_scan(haptics: State<'_, Haptics>) {
    haptics.send(Command::Scan);
}

fn save_prefs(state: &AppState, prefs: &Prefs) -> CmdResult<()> {
    let text = serde_json::to_string(prefs).map_err(|e| AppError::Internal(e.to_string()))?;
    state.with_session(|session| Ok(slate_core::db::set_meta(session.db(), PREFS_KEY, &text)?))
}

#[tauri::command]
pub fn haptics_set_prefs(app: AppHandle, haptics: State<'_, Haptics>, state: State<'_, AppState>, prefs: Prefs) -> CmdResult<Prefs> {
    let prefs = Prefs {
        // Turned on and off by `haptics_bluetooth` alone.
        bluetooth: load_prefs(&state).bluetooth,
        offset_ms: prefs.offset_ms.clamp(-1000, 1000),
        low: prefs.low.min(100),
        high: prefs.high.min(100),
        ..prefs
    };
    save_prefs(&state, &prefs)?;
    haptics.folder.clear();
    *lock(&haptics.prefs) = prefs.clone();
    if prefs.mark_pages && (prefs.online || !prefs.folder.trim().is_empty()) {
        marks::Marks::start(&app);
    }
    Ok(prefs)
}

/// A short stroke, or a second of buzzing, to check that a device answers.
#[tauri::command]
pub async fn haptics_test(app: AppHandle, device: u32) {
    let haptics = app.state::<Haptics>();
    let Some(found) = haptics.devices().into_iter().find(|d| d.index == device) else { return };
    let prefs = lock(&haptics.prefs).clone();
    let app = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let haptics = app.state::<Haptics>();
        if found.can_move() {
            for pos in [100u8, 0, 100, 0] {
                haptics.send(Command::Linear { device, position: scripts::in_range(pos, prefs.low, prefs.high), duration_ms: 500 });
                thread::sleep(Duration::from_millis(550));
            }
        } else {
            haptics.send(Command::Scalar { device, value: scripts::in_range(50, prefs.low, prefs.high) });
            thread::sleep(Duration::from_millis(1000));
            haptics.send(Command::Scalar { device, value: 0.0 });
        }
    })
    .await;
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
pub fn script_detach(state: State<'_, AppState>, haptics: State<'_, Haptics>, video: i64) -> CmdResult<()> {
    *lock(&haptics.script) = None;
    state.with_session(|session| Ok(scripts::detach(session.db(), video)?))
}

/// The player opened `video`: follow its script, if it has one. True if it does.
#[tauri::command]
pub fn haptics_load(app: AppHandle, state: State<'_, AppState>, video: Option<i64>) -> CmdResult<bool> {
    let haptics = app.state::<Haptics>();
    let script = match video {
        Some(video) => state.with_session(|session| Ok(scripts::get(session.db(), video)?))?.map(|(_, s)| Arc::new(s)),
        None => None,
    };
    let found = script.is_some();
    {
        let mut source = lock(&haptics.source);
        match (video, &*source) {
            // The player closing leaves a tab that is being followed alone.
            (None, Source::Library) => *source = Source::Nothing,
            (None, _) => return Ok(false),
            (Some(_), _) => *source = Source::Library,
        }
    }
    *lock(&haptics.tab_clock) = None;
    *lock(&haptics.script) = script;
    haptics.set_clock(0.0, false, 1.0);
    if found {
        Haptics::drive(&app);
    }
    Ok(found)
}

/// The player's clock: where the video is, whether it plays, and how fast.
#[tauri::command]
pub fn haptics_clock(haptics: State<'_, Haptics>, time_ms: f64, playing: bool, rate: f64) {
    if *lock(&haptics.source) == Source::Library {
        haptics.set_clock(time_ms.max(0.0), playing, rate);
    }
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
    Ok(app.state::<Haptics>().making.start(&app, video, area.map_or(Region::WHOLE, Area::region)))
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
pub fn script_shape(haptics: State<'_, Haptics>, tuning: TuningArg) -> Option<make::Shaped> {
    haptics.making.shape(tuning.into())
}

/// Lets the device play the last made script as shaped, while the player shows its video,
/// without attaching it. `haptics_load` for the video goes back to the attached one. The player
/// calls it only for the video the script was made for. False if
/// no video plays in the player or the script was forgotten.
#[tauri::command]
pub fn script_feel(app: AppHandle, tuning: TuningArg) -> bool {
    let haptics = app.state::<Haptics>();
    let Some((_, actions)) = haptics.making.shaped_actions(tuning.into()) else { return false };
    if *lock(&haptics.source) != Source::Library {
        return false;
    }
    let Some(script) = scripts::parse(&make::funscript(&actions)) else { return false };
    *lock(&haptics.script) = Some(Arc::new(script));
    Haptics::drive(&app);
    true
}

/// Attaches the last made script as shaped, in place of the one made first.
#[tauri::command]
pub fn script_keep(app: AppHandle, state: State<'_, AppState>, tuning: TuningArg) -> CmdResult<usize> {
    state.with_session(|_| Ok(()))?;
    app.state::<Haptics>().making.keep(&app, tuning.into()).map_err(AppError::Internal)
}

/// The script being made, or the last one made, if any.
#[tauri::command]
pub fn script_make_status(haptics: State<'_, Haptics>) -> Option<make::MakeStatus> {
    haptics.making.status()
}

#[tauri::command]
pub fn script_make_cancel(haptics: State<'_, Haptics>) {
    haptics.making.cancel();
}

/// How many scripts the user's folder holds.
#[tauri::command]
pub async fn scripts_folder_count(app: AppHandle) -> CmdResult<usize> {
    let prefs = load_prefs(&app.state::<AppState>());
    tauri::async_runtime::spawn_blocking(move || app.state::<Haptics>().folder.entries(&prefs.folder).len())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))
}

/// The script in the user's folder that best fits library video `video`, or the page in tab
/// `tab`, by name.
#[tauri::command]
pub async fn script_suggest(app: AppHandle, video: Option<i64>, tab: Option<u32>) -> CmdResult<Option<folder::Suggestion>> {
    let state = app.state::<AppState>();
    let prefs = load_prefs(&state);
    if prefs.folder.trim().is_empty() {
        return Ok(None);
    }
    let title = match (video, tab) {
        (Some(video), _) => state.with_session(|session| Ok(slate_core::videos::get(session.db(), video)?))?.map(|v| v.title),
        (None, Some(tab)) => crate::browser::tab_title(&app, tab),
        (None, None) => None,
    };
    let Some(title) = title.filter(|t| !t.trim().is_empty()) else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || app.state::<Haptics>().folder.suggest(&prefs.folder, &title))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))
}

fn read_found(app: &AppHandle, path: &str) -> Option<(String, String)> {
    let prefs = load_prefs(&app.state::<AppState>());
    app.state::<Haptics>().folder.read(&prefs.folder, path)
}

/// Attaches a script found in the user's folder to library video `video`.
#[tauri::command]
pub fn script_attach_found(app: AppHandle, state: State<'_, AppState>, video: i64, path: String) -> CmdResult<Option<Attached>> {
    let Some((name, text)) = read_found(&app, &path) else { return Ok(None) };
    script_attach(state, video, name, text)
}

/// Remembers a script found in the user's folder for the page in tab `tab`, and follows it.
#[tauri::command]
pub fn haptics_tab_attach_found(app: AppHandle, state: State<'_, AppState>, tab: u32, path: String) -> CmdResult<TabSync> {
    let Some((name, text)) = read_found(&app, &path) else {
        return Ok(tab_sync(&app, tab, None));
    };
    haptics_tab_attach(app, state, tab, name, text)
}

/// A script downloaded in a tab, for whoever asked for it: attached to the video or page that
/// asked, and followed if it is playing. False if nobody asked or it is not a script.
pub fn deliver(app: &AppHandle, name: &str, text: &str) -> bool {
    let haptics = app.state::<Haptics>();
    let Some((target, until)) = lock(&haptics.catch).take() else { return false };
    if Instant::now() >= until {
        return false;
    }
    let delivered = attach_to(app, &target, name, text);
    if !delivered {
        // Not a script after all: whoever asked is still waiting for one.
        *lock(&haptics.catch) = Some((target, until));
    }
    delivered
}

/// Attaches `text`, named `name`, to `target`, follows it if that page is in front, and tells
/// the interface. False if it is not a script.
fn attach_to(app: &AppHandle, target: &Target, name: &str, text: &str) -> bool {
    let state = app.state::<AppState>();
    let name: String = name.trim().chars().take(200).collect();
    let delivered = match target {
        Target::Video(video) => state
            .with_session(|session| Ok(scripts::attach(session.db(), *video, &name, text)?))
            .ok()
            .flatten()
            .is_some(),
        Target::Page { tab, url } => match state.with_session(|session| Ok(scripts::attach_page(session.db(), url, &name, text)?)) {
            Ok(Some((info, script))) => {
                let here = crate::browser::tab_url(app, *tab).map(|u| scripts::page_key(&u));
                if here.as_deref() == Some(info.page.as_str()) {
                    Haptics::follow_tab(app, *tab, info, script);
                }
                true
            }
            _ => false,
        },
    };
    if delivered {
        let video = match target {
            Target::Video(video) => Some(*video),
            Target::Page { .. } => None,
        };
        let _ = app.emit("script-caught", video);
    }
    delivered
}

/// Takes the next script downloaded in any tab, for the next while, for `target`.
pub fn expect_script(app: &AppHandle, target: Target) {
    *lock(&app.state::<Haptics>().catch) = Some((target, Instant::now() + CATCH_FOR));
}

fn title_of(app: &AppHandle, video: Option<i64>, tab: Option<u32>) -> CmdResult<Option<String>> {
    let state = app.state::<AppState>();
    let title = match (video, tab) {
        (Some(video), _) => state.with_session(|session| Ok(slate_core::videos::get(session.db(), video)?))?.map(|v| v.title),
        (None, Some(tab)) => crate::browser::tab_title(app, tab),
        (None, None) => None,
    };
    Ok(title.filter(|t| !t.trim().is_empty()))
}

/// The page of library video `video`, or the address tab `tab` shows.
fn page_of(app: &AppHandle, video: Option<i64>, tab: Option<u32>) -> Option<String> {
    match (video, tab) {
        (Some(video), _) => app.state::<AppState>().with_session(|session| Ok(slate_core::videos::get(session.db(), video)?)).ok().flatten().map(|v| v.page_url),
        (None, Some(tab)) => crate::browser::tab_url(app, tab),
        (None, None) => None,
    }
}

/// Scripts online for library video `video`, or the page in tab `tab`, if the user has
/// turned looking online on.
#[tauri::command]
pub async fn script_lookup(app: AppHandle, video: Option<i64>, tab: Option<u32>) -> CmdResult<Vec<online::Found>> {
    if !load_prefs(&app.state::<AppState>()).online {
        return Ok(Vec::new());
    }
    let Some(title) = title_of(&app, video, tab)? else { return Ok(Vec::new()) };
    let page = page_of(&app, video, tab);
    let proxy_url = app.state::<crate::net::Net>().proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let ero = eroscripts_session(&app);
        sync_index(&app);
        let found = app.state::<Haptics>().online.lookup(&proxy_url, ero.as_ref(), &title, page.as_deref(), true);
        sync_index(&app);
        found
    })
    .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .map(|found| found.as_ref().clone())
        .map_err(|_| AppError::UpdateFailed)
}

/// Opens a match found online in a new tab, and takes the next script downloaded there for
/// library video `video` or the page in tab `tab`.
#[tauri::command]
pub fn script_open_found(app: AppHandle, url: String, video: Option<i64>, tab: Option<u32>) -> CmdResult<u32> {
    if !online::is_faptap_video(&url) && !online::is_eroscripts_topic(&url) {
        return Err(AppError::InvalidAddress);
    }
    let target = target_of(&app, video, tab)?;
    expect_script(&app, target);
    crate::browser::open_tab(&app, Some(&url), true)
}

fn target_of(app: &AppHandle, video: Option<i64>, tab: Option<u32>) -> CmdResult<Target> {
    match (video, tab) {
        (Some(video), _) => Ok(Target::Video(video)),
        (None, Some(tab)) => Ok(Target::Page { tab, url: web_page(app, tab).ok_or(AppError::NoSuchTab)? }),
        (None, None) => Err(AppError::NoSuchTab),
    }
}

/// Fetches the script of EroScripts topic `url` with the user's sign-in and attaches it to
/// library video `video` or the page in tab `tab`. Ok(false) if it could not be fetched (signed
/// out, a paid script, one kept on another site): then the topic is opened instead, with
/// `script_open_found`. The reason is kept for settings to show.
#[tauri::command]
pub async fn script_apply_found(app: AppHandle, url: String, video: Option<i64>, tab: Option<u32>) -> CmdResult<bool> {
    if !online::is_eroscripts_topic(&url) {
        return Ok(false);
    }
    let target = target_of(&app, video, tab)?;
    let title = title_of(&app, video, tab)?.unwrap_or_default();
    let proxy_url = app.state::<crate::net::Net>().proxy_url();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(session) = eroscripts_session(&app) else { return false };
        let haptics = app.state::<Haptics>();
        let online = &haptics.online;
        match online.fetch_eroscripts(&proxy_url, &session, &url, &title) {
            Ok((name, text)) => {
                // Kept in the vault's scripts too, so it outlives the page it was found for.
                let page = match &target {
                    Target::Page { url, .. } => Some(url.clone()),
                    Target::Video(_) => None,
                };
                keep_quietly(&app, &name, page.as_deref(), &text);
                attach_to(&app, &target, &name, &text)
            }
            Err(e) => {
                online.note_eroscripts(format!("could not fetch the script ({e})"));
                false
            }
        }
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))
}

/// Reads the script index from the profile the first time, and keeps what lookups have added
/// to it since. Not for the main thread.
pub(crate) fn sync_index(app: &AppHandle) {
    let state = app.state::<AppState>();
    let online = &app.state::<Haptics>().online;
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
    app.state::<Haptics>().online.session(|| {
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
    let (eroscripts, note) = tauri::async_runtime::spawn_blocking(move || (eroscripts_session(&app).is_some(), app.state::<Haptics>().online.eroscripts_note()))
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

/// Saves the script remembered for the page in tab `tab` as a file in the user's Downloads
/// folder, outside the vault, next to any file of the same name rather than over it. Its path,
/// or None if the page has no script. Not in an ephemeral session, which keeps nothing.
#[tauri::command(async)]
pub fn script_export(app: AppHandle, tab: u32) -> CmdResult<Option<String>> {
    let url = web_page(&app, tab).ok_or(AppError::NoSuchTab)?;
    let found = app.state::<AppState>().with_session(|session| {
        if session.is_ephemeral() {
            return Err(AppError::Ephemeral);
        }
        Ok(scripts::page_text(session.db(), &url)?)
    })?;
    let Some((name, text)) = found else { return Ok(None) };
    write_download(&app, &name, &text).map(Some)
}

/// Keeps `text` in the vault's scripts, unless the session is ephemeral; failures are let go.
fn keep_quietly(app: &AppHandle, name: &str, page: Option<&str>, text: &str) {
    let _ = app.state::<AppState>().with_session(|session| {
        if !session.is_ephemeral() {
            kept::keep(session.db(), name, page, text, crate::browser::unix_now())?;
        }
        Ok(())
    });
}

/// Keeps the script of the page in tab `tab` in the vault's scripts. None if the page has none.
#[tauri::command(async)]
pub fn script_keep_page(app: AppHandle, tab: u32) -> CmdResult<Option<kept::Kept>> {
    let url = web_page(&app, tab).ok_or(AppError::NoSuchTab)?;
    app.state::<AppState>().with_session(|session| {
        if session.is_ephemeral() {
            return Err(AppError::Ephemeral);
        }
        let Some((name, text)) = scripts::page_text(session.db(), &url)? else { return Ok(None) };
        Ok(kept::keep(session.db(), &name, Some(&url), &text, crate::browser::unix_now())?)
    })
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

/// Attaches kept script `id` to library video `video`.
#[tauri::command(async)]
pub fn script_kept_attach(app: AppHandle, id: i64, video: i64) -> CmdResult<bool> {
    let found = app.state::<AppState>().with_session(|session| Ok(kept::text(session.db(), id)?))?;
    let Some((name, text)) = found else { return Ok(false) };
    Ok(attach_to(&app, &Target::Video(video), &name, &text))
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

/// For the developer's control channel: what the sync bar would show for tab `tab`, and how
/// looking online stands.
#[cfg(debug_assertions)]
pub fn dev_report(app: &AppHandle, tab: u32) -> serde_json::Value {
    let haptics = app.state::<Haptics>();
    let sync = tab_sync(app, tab, None);
    serde_json::json!({
        "sync": sync,
        "signed_in_eroscripts": eroscripts_session(app).is_some(),
        "note": haptics.online.eroscripts_note(),
        "indexed": haptics.online.index_size(),
    })
}

/// For the developer's control channel: forgets this session's answers, so the next lookup
/// asks again (the kept index stays).
#[cfg(debug_assertions)]
pub fn dev_forget(app: &AppHandle) {
    app.state::<Haptics>().online.forget_answers();
}

/// For the developer's control channel: a lookup as the sync bar makes it.
#[cfg(debug_assertions)]
pub fn dev_lookup(app: &AppHandle, title: &str, page: Option<&str>, thorough: bool) -> serde_json::Value {
    let proxy_url = app.state::<crate::net::Net>().proxy_url();
    let ero = eroscripts_session(app);
    sync_index(app);
    let started = Instant::now();
    let haptics = app.state::<Haptics>();
    let found = haptics.online.lookup(&proxy_url, ero.as_ref(), title, page, thorough);
    let took_ms = started.elapsed().as_millis() as u64;
    sync_index(app);
    serde_json::json!({
        "found": found.as_deref().ok(),
        "error": found.as_ref().err(),
        "took_ms": took_ms,
        "signed_in_eroscripts": ero.is_some(),
        "note": haptics.online.eroscripts_note(),
        "indexed": haptics.online.index_size(),
    })
}

/// What the sync bar shows for a tab.
#[derive(Serialize)]
pub struct TabSync {
    /// The script remembered for the tab's page, if any.
    pub script: Option<PageScript>,
    /// True while the device follows this tab.
    pub following: bool,
    /// Where the tab's video was when last asked, while it is followed.
    pub video: Option<VideoClock>,
    pub connected: bool,
    /// Video links marked on the page as having a script in the user's folder.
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

fn tab_sync(app: &AppHandle, id: u32, script: Option<PageScript>) -> TabSync {
    let haptics = app.state::<Haptics>();
    let following = haptics.followed_tab().is_some_and(|(followed, _)| followed == id);
    let page = web_page(app, id).map(|url| scripts::page_key(&url)).unwrap_or_default();
    let marks = haptics.marks.of(id, &page).unwrap_or_default();
    let prefs = lock(&haptics.prefs).clone();
    TabSync {
        links: marks.links,
        checked: marks.checked,
        pending: marks.pending(),
        marking: prefs.mark_pages && (prefs.online || !prefs.folder.trim().is_empty()),
        online: prefs.online,
        marked: marks.count,
        only_marked: marks.only,
        script,
        following,
        video: if following { *lock(&haptics.tab_clock) } else { None },
        connected: haptics.connected(),
    }
}

/// The page that tab `id` shows, if it is a web page a script can belong to.
fn web_page(app: &AppHandle, id: u32) -> Option<String> {
    crate::browser::tab_url(app, id).filter(|url| url.starts_with("https://") || url.starts_with("http://"))
}

/// Tab `id` is in front or went somewhere: if its page has a script, the device follows it.
#[tauri::command]
pub fn haptics_tab(app: AppHandle, state: State<'_, AppState>, tab: u32) -> CmdResult<TabSync> {
    let haptics = app.state::<Haptics>();
    let Some(url) = web_page(&app, tab) else {
        return Ok(tab_sync(&app, tab, None));
    };
    if let Some((followed, info)) = haptics.followed_tab() {
        if followed == tab && info.page == scripts::page_key(&url) {
            return Ok(tab_sync(&app, tab, Some(info)));
        }
    }
    let found = state.with_session(|session| Ok(scripts::get_page(session.db(), &url)?))?;
    let info = found.map(|(info, script)| {
        Haptics::follow_tab(&app, tab, info.clone(), script);
        info
    });
    Ok(tab_sync(&app, tab, info))
}

/// Remembers a funscript for the page tab `id` shows and starts following it. `None` in
/// `script` if the text is not a funscript.
#[tauri::command]
pub fn haptics_tab_attach(app: AppHandle, state: State<'_, AppState>, tab: u32, name: String, text: String) -> CmdResult<TabSync> {
    let Some(url) = web_page(&app, tab) else {
        return Ok(tab_sync(&app, tab, None));
    };
    if text.len() > 32 * 1024 * 1024 {
        return Ok(tab_sync(&app, tab, None));
    }
    let name: String = name.trim().chars().take(200).collect();
    let attached = state.with_session(|session| Ok(scripts::attach_page(session.db(), &url, &name, &text)?))?;
    let info = attached.map(|(info, script)| {
        Haptics::follow_tab(&app, tab, info.clone(), script);
        info
    });
    Ok(tab_sync(&app, tab, info))
}

/// Shows only the videos marked as having a script on the page tab `tab` shows, or all again.
#[tauri::command]
pub fn haptics_tab_only(app: AppHandle, tab: u32, only: bool) -> TabSync {
    let haptics = app.state::<Haptics>();
    let url = web_page(&app, tab).unwrap_or_default();
    haptics.marks.set_only(&app, tab, &scripts::page_key(&url), only);
    let script = haptics.followed_tab().filter(|(followed, _)| *followed == tab).map(|(_, info)| info);
    tab_sync(&app, tab, script)
}

/// Forgets the script for the page tab `id` shows, and stops the device.
#[tauri::command]
pub fn haptics_tab_detach(app: AppHandle, state: State<'_, AppState>, tab: u32) -> CmdResult<TabSync> {
    let haptics = app.state::<Haptics>();
    haptics.stop_tab(tab);
    if let Some(url) = web_page(&app, tab) {
        state.with_session(|session| Ok(scripts::detach_page(session.db(), &url)?))?;
    }
    Ok(tab_sync(&app, tab, None))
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

    fn script() -> Script {
        scripts::parse(r#"{"actions":[{"at":0,"pos":0},{"at":500,"pos":100},{"at":1000,"pos":0},{"at":1150,"pos":100}]}"#).unwrap()
    }

    fn stroker() -> Device {
        Device { index: 0, name: "Stroker".into(), linear: 1, scalars: vec![] }
    }

    fn vibrator() -> Device {
        Device { index: 1, name: "Vibe".into(), linear: 0, scalars: vec!["Vibrate".into()] }
    }

    fn at(video_ms: f64, playing: bool, jumps: u64) -> Clock {
        Clock { video_ms, at: Instant::now(), playing, rate: 1.0, jumps }
    }

    #[test]
    fn a_stroker_is_sent_each_move_once_and_again_after_a_seek() {
        let (script, prefs, devices) = (script(), Prefs::default(), vec![stroker()]);
        let mut plan = Plan::default();
        let first = plan.step(Some(&script), &at(100.0, true, 0), &prefs, &devices);
        assert_eq!(first, [Command::Linear { device: 0, position: 1.0, duration_ms: 400 }]);
        assert!(plan.step(Some(&script), &at(300.0, true, 0), &prefs, &devices).is_empty(), "same move: nothing new");
        let next = plan.step(Some(&script), &at(600.0, true, 0), &prefs, &devices);
        assert_eq!(next, [Command::Linear { device: 0, position: 0.0, duration_ms: 400 }]);
        let seek = plan.step(Some(&script), &at(600.0, true, 1), &prefs, &devices);
        assert_eq!(seek.len(), 1, "after a jump the move is sent again");
    }

    #[test]
    fn the_offset_and_range_shape_the_moves() {
        let prefs = Prefs { offset_ms: 200, low: 20, high: 80, ..Prefs::default() };
        let mut plan = Plan::default();
        let out = plan.step(Some(&script()), &at(100.0, true, 0), &prefs, &[stroker()]);
        assert_eq!(out, [Command::Linear { device: 0, position: 0.8, duration_ms: 200 }]);
    }

    #[test]
    fn a_vibrator_follows_speed_and_stops_on_pause() {
        let (script, prefs, devices) = (script(), Prefs::default(), vec![vibrator()]);
        let mut plan = Plan::default();
        let out = plan.step(Some(&script), &at(1050.0, true, 0), &prefs, &devices);
        assert_eq!(out, [Command::Scalar { device: 1, value: 1.0 }], "a full stroke in 150 ms is full power");
        let paused = plan.step(Some(&script), &at(1050.0, false, 0), &prefs, &devices);
        assert_eq!(paused, [Command::Scalar { device: 1, value: 0.0 }]);
        assert!(plan.step(None, &at(0.0, false, 0), &prefs, &devices).is_empty(), "already still");
    }

    #[test]
    fn nothing_moves_without_a_script_or_while_paused() {
        let mut plan = Plan::default();
        assert!(plan.step(None, &at(100.0, true, 0), &Prefs::default(), &[stroker()]).is_empty());
        assert!(plan.step(Some(&script()), &at(100.0, false, 0), &Prefs::default(), &[stroker()]).is_empty());
    }

    #[test]
    fn only_the_followed_tab_can_stop_the_device() {
        let haptics = Haptics::default();
        let info = PageScript { page: "https://v.example/1".into(), name: "a".into(), actions: 4, duration_ms: 1150 };
        *lock(&haptics.source) = Source::Tab { id: 3, info };
        *lock(&haptics.script) = Some(Arc::new(script()));
        haptics.stop_tab(4);
        assert!(lock(&haptics.script).is_some(), "another tab leaves it alone");
        haptics.stop_tab(3);
        assert!(lock(&haptics.script).is_none());
        assert_eq!(haptics.followed_tab(), None);
    }

    #[test]
    fn a_seek_or_pause_is_a_jump_and_drift_is_not() {
        let haptics = Haptics::default();
        haptics.set_clock(1000.0, true, 1.0);
        let jumps = lock(&haptics.clock).jumps;
        haptics.set_clock(1100.0, true, 1.0);
        assert_eq!(lock(&haptics.clock).jumps, jumps, "a small correction");
        haptics.set_clock(30_000.0, true, 1.0);
        assert_eq!(lock(&haptics.clock).jumps, jumps + 1);
    }
}
