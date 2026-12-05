//! The Bluetooth block: an extension finds devices near this computer, connects and writes to them.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.bluetooth`); every call needs ``bluetooth``.
//!
//! The app knows no device here: an extension names the service and characteristics and sends
//! the bytes. What the app keeps is who connected what. A device belongs to the extension that
//! connected it, and nobody else writes to it or lets it go.
//!
//! Bluetooth itself runs on a thread of its own, started by the first call that needs it. Writes do not go through
//! that thread's inbox: they are put in the device's own outbox and a task of that device
//! sends them in order.

use std::collections::{HashMap, HashSet, VecDeque};
use std::pin::Pin;
use std::sync::{mpsc as reply, Arc, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use btleplug::api::{Central, CentralEvent, CentralState, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, ValueNotification, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::{Stream, StreamExt};
use serde_json::{json, Value};
use slate_core::extensions::{Installed, Permission};
use tauri::AppHandle;
use tokio::sync::{mpsc, watch, Notify};
use uuid::Uuid;

use crate::error::AppError;

const DEFAULT_SCAN: f64 = 30.0;
const MAX_SCAN: f64 = 60.0;
/// The most bytes in one write. No device Slate knows takes more than a few dozen.
const MAX_WRITE: usize = 512;
/// The most writes that wait for one device. Past this the oldest is dropped: a device that
/// cannot keep up is better off with what is asked of it now than with what was a while ago.
const MAX_PENDING: usize = 8;
/// The most packets a device is told to stop with.
const MAX_STOP: usize = 4;
const MAX_ID: usize = 64;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest a device is given to take its last words. Locking the app waits for no device.
const LET_GO: Duration = Duration::from_millis(300);
/// How often a scan looks over every device heard so far.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

// What a page asked for, read strictly: anything else is refused before Bluetooth hears of it.

/// How long to scan, in seconds: 30 when the page does not say, never under 1 or over 60.
fn seconds(args: &Value) -> u64 {
    args.get("seconds").and_then(Value::as_f64).unwrap_or(DEFAULT_SCAN).round().clamp(1.0, MAX_SCAN) as u64
}

/// The device a call is about: the id a `bluetooth.found` gave.
fn device(args: &Value) -> Result<String, AppError> {
    let id = args.get("id").and_then(Value::as_str).ok_or(AppError::NotAllowed)?;
    if id.is_empty() || id.len() > MAX_ID || id.chars().any(char::is_control) {
        return Err(AppError::NotAllowed);
    }
    Ok(id.to_string())
}

/// Where a device takes its commands and gives its answers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Link {
    service: Uuid,
    tx: Uuid,
    rx: Option<Uuid>,
}

impl Link {
    fn read(args: &Value) -> Result<Self, AppError> {
        // Only the form everyone writes them in, 36 characters with dashes.
        let uuid = |value: &Value| value.as_str().filter(|text| text.len() == 36).and_then(|text| Uuid::try_parse(text).ok()).ok_or(AppError::NotAllowed);
        let rx = match args.get("rx") {
            None | Some(Value::Null) => None,
            Some(value) => Some(uuid(value)?),
        };
        Ok(Self { service: uuid(&args["service"])?, tx: uuid(&args["tx"])?, rx })
    }
}

/// One packet for a device: a list of numbers from 0 to 255, at least one and at most `MAX_WRITE`.
fn packet(value: &Value) -> Result<Vec<u8>, AppError> {
    let list = value.as_array().ok_or(AppError::NotAllowed)?;
    if list.is_empty() || list.len() > MAX_WRITE {
        return Err(AppError::NotAllowed);
    }
    list.iter().map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok()).ok_or(AppError::NotAllowed)).collect()
}

/// The bytes of a write.
fn bytes(args: &Value) -> Result<Vec<u8>, AppError> {
    packet(args.get("bytes").ok_or(AppError::NotAllowed)?)
}

/// What makes a device stop, as its extension gave it when connecting: the packets the app
/// writes right before it lets go of the device. None when the page gave none.
fn stop_packets(args: &Value) -> Result<Vec<Vec<u8>>, AppError> {
    let packets = match args.get("stop") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(value) => value.as_array().ok_or(AppError::NotAllowed)?,
    };
    if packets.len() > MAX_STOP {
        return Err(AppError::NotAllowed);
    }
    packets.iter().map(packet).collect()
}

/// The writes waiting for one connected device, and the word that it was let go.
struct Outbox {
    /// What makes the device stop, written before it is let go.
    stop: Vec<Vec<u8>>,
    pending: Mutex<VecDeque<Vec<u8>>>,
    waiting: Notify,
    shut: watch::Sender<bool>,
}

impl Outbox {
    fn new(stop: Vec<Vec<u8>>) -> Arc<Self> {
        Arc::new(Self { stop, pending: Mutex::new(VecDeque::new()), waiting: Notify::new(), shut: watch::channel(false).0 })
    }

    /// Adds a write behind the ones waiting; when too many wait, the oldest goes. Nothing is
    /// taken once the device is let go: it would be sent after its stop, or never.
    fn push(&self, bytes: Vec<u8>) {
        {
            let mut pending = lock(&self.pending);
            if *self.shut.borrow() {
                return;
            }
            if pending.len() >= MAX_PENDING {
                pending.pop_front();
            }
            pending.push_back(bytes);
        }
        self.waiting.notify_one();
    }

    fn next(&self) -> Option<Vec<u8>> {
        lock(&self.pending).pop_front()
    }

    /// What to write to the device as it is let go, in order: what makes it stop. The writes
    /// that still waited are dropped then, since the stop would only undo them. A device
    /// with no stop given gets those writes instead: its page's last one is often its stop.
    fn last_words(&self) -> Vec<Vec<u8>> {
        let waited: Vec<Vec<u8>> = lock(&self.pending).drain(..).collect();
        if self.stop.is_empty() {
            waited
        } else {
            self.stop.clone()
        }
    }

    /// Ends the task that serves this device. What still waits is for whoever lets it go.
    fn close(&self) {
        self.shut.send_replace(true);
    }
}

/// Writes `words` in order with `write`, which says whether a write went. Ends at the first
/// that did not, and after `within` whatever is left.
async fn say<W, Went>(words: Vec<Vec<u8>>, within: Duration, mut write: W)
where
    W: FnMut(Vec<u8>) -> Went,
    Went: std::future::Future<Output = bool>,
{
    let all = async {
        for bytes in words {
            if !write(bytes).await {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(within, all).await;
}

/// A device an extension holds: being connected (no outbox yet) or connected.
struct Held {
    ext: String,
    outbox: Option<Arc<Outbox>>,
}

/// Who holds which device. The one place that decides whether an extension may touch one.
#[derive(Default)]
struct Table {
    held: HashMap<String, Held>,
}

impl Table {
    /// Takes `device` for `ext` while it is being connected. False when another extension
    /// holds it, or `ext` is connecting to it already. An extension may connect again to a
    /// device it holds (its page was loaded anew): the old link ends and this one replaces it.
    fn claim(&mut self, ext: &str, device: &str) -> bool {
        match self.held.get_mut(device) {
            None => {
                self.held.insert(device.to_string(), Held { ext: ext.to_string(), outbox: None });
                true
            }
            Some(held) if held.ext == ext => match held.outbox.take() {
                Some(old) => {
                    old.close();
                    true
                }
                None => false,
            },
            Some(_) => false,
        }
    }

    /// `device` is connected, for `ext` that claimed it. False when the claim is gone: the
    /// extension was stopped, or let the device go, while it was being connected.
    fn connected(&mut self, ext: &str, device: &str, outbox: Arc<Outbox>) -> bool {
        match self.held.get_mut(device) {
            Some(held) if held.ext == ext && held.outbox.is_none() => {
                held.outbox = Some(outbox);
                true
            }
            _ => false,
        }
    }

    fn holder(&self, device: &str) -> Option<&str> {
        self.held.get(device).map(|held| held.ext.as_str())
    }

    /// Where `ext` puts its writes for `device`: only for a device it connected itself.
    fn outbox(&self, ext: &str, device: &str) -> Option<Arc<Outbox>> {
        self.held.get(device).filter(|held| held.ext == ext)?.outbox.clone()
    }

    /// `ext` lets `device` go. Its outbox, closed, if it was connected.
    fn release(&mut self, ext: &str, device: &str) -> Option<Arc<Outbox>> {
        if self.holder(device) != Some(ext) {
            return None;
        }
        let outbox = self.held.remove(device)?.outbox?;
        outbox.close();
        Some(outbox)
    }

    /// A connected device went away: the extension that held it, to be told.
    fn lost(&mut self, device: &str) -> Option<String> {
        // One that is still being connected was not there to lose: its connect says how it went.
        self.held.get(device)?.outbox.as_ref()?;
        let held = self.held.remove(device)?;
        held.outbox?.close();
        Some(held.ext)
    }

    /// The devices `ext` is connected to, in order.
    fn of(&self, ext: &str) -> Vec<String> {
        let mut devices: Vec<String> = self.held.iter().filter(|(_, held)| held.ext == ext && held.outbox.is_some()).map(|(device, _)| device.clone()).collect();
        devices.sort();
        devices
    }

    /// Forgets what `ext` holds, or everything. The connected devices among it, as
    /// (extension, device, its closed outbox), to be let go.
    fn forget(&mut self, ext: Option<&str>) -> Vec<(String, String, Arc<Outbox>)> {
        let mut gone = Vec::new();
        self.held.retain(|device, held| {
            if ext.is_some_and(|ext| held.ext != ext) {
                return true;
            }
            if let Some(outbox) = held.outbox.take() {
                outbox.close();
                gone.push((held.ext.clone(), device.clone(), outbox));
            }
            false
        });
        gone
    }
}

/// One extension's scan: from when to when, and which devices it was told of already.
struct Scan {
    since: Instant,
    until: Instant,
    told: HashSet<String>,
}

impl Scan {
    fn owed(&self, device: &str, heard: Instant) -> bool {
        self.since <= heard && heard < self.until && !self.told.contains(device)
    }
}

/// The scans that run now. Bluetooth itself scans while there is any.
#[derive(Default)]
struct Scans {
    by_ext: HashMap<String, Scan>,
}

impl Scans {
    /// Starts a scan for `ext`, in place of the one it had: a new scan tells of every device again.
    fn start(&mut self, ext: &str, now: Instant, until: Instant) {
        self.by_ext.insert(ext.to_string(), Scan { since: now, until, told: HashSet::new() });
    }

    /// True if some scan is still to be told of `device`, last heard at `heard`.
    fn owed(&self, device: &str, heard: Instant) -> bool {
        self.by_ext.values().any(|scan| scan.owed(device, heard))
    }

    /// The extensions to tell of `device`, last heard at `heard`: each once per scan, and
    /// only of a device heard since its scan began (Bluetooth remembers every device it ever heard).
    fn fresh(&mut self, device: &str, heard: Instant) -> Vec<String> {
        let mut to = Vec::new();
        for (ext, scan) in &mut self.by_ext {
            if scan.owed(device, heard) {
                scan.told.insert(device.to_string());
                to.push(ext.clone());
            }
        }
        to
    }

    /// Ends the scans whose time is up. True while any is left.
    fn expire(&mut self, now: Instant) -> bool {
        self.by_ext.retain(|_, scan| now < scan.until);
        !self.by_ext.is_empty()
    }

    fn scanning(&self, ext: &str, now: Instant) -> bool {
        self.by_ext.get(ext).is_some_and(|scan| now < scan.until)
    }

    fn forget(&mut self, ext: Option<&str>) {
        match ext {
            Some(ext) => drop(self.by_ext.remove(ext)),
            None => self.by_ext.clear(),
        }
    }
}

#[derive(Default)]
struct State {
    table: Table,
    scans: Scans,
    /// Why Bluetooth does not run, when its thread gave up.
    down: Option<String>,
    /// Why each extension's last scan or connect failed, in words: a failed call itself
    /// tells a page no more than that it failed.
    failed: HashMap<String, String>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
static WORKER: Mutex<Option<mpsc::UnboundedSender<Order>>> = Mutex::new(None);

/// What `bluetooth.status` answers `ext`. `off` says why Bluetooth cannot be used, if it cannot.
fn status(state: &State, ext: &str, off: Option<String>, now: Instant) -> Value {
    json!({
        "available": off.is_none(),
        "error": off.or_else(|| state.failed.get(ext).cloned()),
        "scanning": state.scans.scanning(ext, now),
        "connected": state.table.of(ext),
    })
}

/// Tells an extension's pages (extension, event, data).
type Tell = Arc<dyn Fn(&str, &str, Value) + Send + Sync>;
type Answer = reply::Sender<Result<(), String>>;

enum Order {
    Scan { ext: String, seconds: u64, answer: Answer },
    Connect { ext: String, device: String, link: Link, stop: Vec<Vec<u8>>, answer: Answer },
    /// Let these devices go; nobody holds them any more. Also sent with none, when a scan was ended.
    Drop(Vec<(String, Arc<Outbox>)>),
    /// Why Bluetooth cannot be used now, or `None` when it can.
    Off(reply::Sender<Option<String>>),
}

/// Answers `method` (one of `bluetooth.*`) for extension `ext`.
pub fn call(app: &AppHandle, ext: &Installed, method: &str, args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::Bluetooth) {
        return Err(AppError::NotAllowed);
    }
    let tell = || -> Tell {
        let app = app.clone();
        Arc::new(move |ext: &str, name: &str, data: Value| crate::extensions::emit(&app, ext, name, data))
    };
    answer(&tell, &ext.manifest.id, method, args)
}

/// `call` for the extension `me`, which may use Bluetooth. `tell` makes what the Bluetooth
/// thread speaks to pages with, should that thread have to be started.
fn answer(tell: &dyn Fn() -> Tell, me: &str, method: &str, args: &Value) -> Result<Value, AppError> {
    match method {
        "bluetooth.scan" => {
            let seconds = seconds(args);
            done(me, ask(tell, Duration::from_secs(10), |answer| Order::Scan { ext: me.to_string(), seconds, answer }))
        }
        "bluetooth.connect" => {
            let (device, link, stop) = (device(args)?, Link::read(args)?, stop_packets(args)?);
            if lock(&STATE).table.holder(&device).is_some_and(|holder| holder != me) {
                return Err(AppError::NotAllowed);
            }
            done(me, ask(tell, CONNECT_TIMEOUT + Duration::from_secs(5), |answer| Order::Connect { ext: me.to_string(), device, link, stop, answer }))
        }
        "bluetooth.write" => {
            let (device, bytes) = (device(args)?, bytes(args)?);
            let outbox = lock(&STATE).table.outbox(me, &device).ok_or(AppError::NotAllowed)?;
            outbox.push(bytes);
            Ok(Value::Null)
        }
        "bluetooth.disconnect" => {
            let device = device(args)?;
            let outbox = {
                let mut state = lock(&STATE);
                match state.table.holder(&device) {
                    // Gone already, and the page may not have heard yet: nothing to refuse.
                    None => return Ok(Value::Null),
                    Some(holder) if holder != me => return Err(AppError::NotAllowed),
                    Some(_) => state.table.release(me, &device),
                }
            };
            if let Some(outbox) = outbox {
                send(Order::Drop(vec![(device, outbox)]));
            }
            Ok(Value::Null)
        }
        "bluetooth.stopScan" => {
            lock(&STATE).scans.forget(Some(me));
            // Bluetooth itself stops scanning if this was the last scan.
            send(Order::Drop(Vec::new()));
            Ok(Value::Null)
        }
        "bluetooth.status" => {
            let off = ask(tell, Duration::from_secs(10), Order::Off).unwrap_or_else(Some);
            Ok(status(&lock(&STATE), me, off, Instant::now()))
        }
        _ => Err(AppError::NotAllowed),
    }
}

/// Lets go of what extension `id` holds here, or of everything when `None`. Each device is
/// told to stop (`Outbox::last_words`) and then disconnected, by the Bluetooth thread: this
/// does not wait for it, and that thread gives all of them together no longer than `LET_GO`.
pub fn stop(_app: &AppHandle, id: Option<&str>) {
    let gone = {
        let mut state = lock(&STATE);
        state.scans.forget(id);
        match id {
            Some(id) => drop(state.failed.remove(id)),
            None => state.failed.clear(),
        }
        state.table.forget(id)
    };
    send(Order::Drop(gone.into_iter().map(|(_, device, outbox)| (device, outbox)).collect()));
}

/// Hands `order` to the Bluetooth thread if it runs. What only lets go never starts it.
fn send(order: Order) {
    if let Some(worker) = lock(&WORKER).as_ref() {
        let _ = worker.send(order);
    }
}

/// Hands the Bluetooth thread an order, starting the thread if need be, and waits for its
/// answer. `Err` says in words why there was none.
fn ask<T>(tell: &dyn Fn() -> Tell, wait: Duration, order: impl FnOnce(reply::Sender<T>) -> Order) -> Result<T, String> {
    let (answer, heard) = reply::channel();
    let _ = worker(tell).send(order(answer));
    // The thread drops the order unanswered only when it gives up, and says why first.
    heard.recv_timeout(wait).map_err(|_| lock(&STATE).down.clone().unwrap_or_else(|| "Bluetooth did not answer".to_string()))
}

/// What a scan or connect came to, for the page, and kept for `bluetooth.status` to say in words.
fn done(me: &str, result: Result<Result<(), String>, String>) -> Result<Value, AppError> {
    let mut state = lock(&STATE);
    match result.and_then(|answer| answer) {
        Ok(()) => {
            state.failed.remove(me);
            Ok(Value::Null)
        }
        Err(reason) => {
            state.failed.insert(me.to_string(), reason.clone());
            Err(AppError::Internal(reason))
        }
    }
}

/// The line to the Bluetooth thread, which is started if it does not run: on first use, and
/// again after it gave up (Bluetooth may have been switched on since).
fn worker(tell: &dyn Fn() -> Tell) -> mpsc::UnboundedSender<Order> {
    let mut worker = lock(&WORKER);
    if let Some(alive) = worker.as_ref().filter(|orders| !orders.is_closed()) {
        return alive.clone();
    }
    let (orders, inbox) = mpsc::unbounded_channel();
    let tell = tell();
    thread::spawn(move || match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime.block_on(run(inbox, tell)),
        Err(e) => gave_up(&tell, format!("Bluetooth could not start: {e}")),
    });
    *worker = Some(orders.clone());
    orders
}

/// Bluetooth stopped for `reason`: nothing is connected or scanning any more, and the pages hear it.
fn gave_up(tell: &Tell, reason: String) {
    let gone = {
        let mut state = lock(&STATE);
        state.down = Some(reason);
        state.scans.forget(None);
        state.table.forget(None)
    };
    for (ext, device, _) in gone {
        tell(&ext, "bluetooth.lost", json!({ "id": device }));
    }
}

async fn run(mut inbox: mpsc::UnboundedReceiver<Order>, tell: Tell) {
    let reason = work(&mut inbox, &tell).await.err().unwrap_or_else(|| "Bluetooth stopped".to_string());
    // Before the inbox goes: whoever waits for an answer then finds the reason.
    gave_up(&tell, reason);
}

/// A connected device as the Bluetooth thread keeps it.
#[derive(Clone)]
struct Linked {
    peripheral: Peripheral,
    tx: Characteristic,
    how: WriteType,
}

impl Linked {
    async fn write(&self, bytes: &[u8]) -> bool {
        self.peripheral.write(&self.tx, bytes, self.how).await.is_ok()
    }

    /// True if the device can confirm a write.
    fn confirms(&self) -> bool {
        self.tx.properties.contains(CharPropFlags::WRITE)
    }

    /// Tells the device its last words and disconnects it. They go with the device's
    /// confirmation where it gives one: a write it does not confirm may still be on its way
    /// out when the connection is closed behind it, so such a device is given a moment.
    async fn let_go(&self, outbox: &Outbox) {
        let how = if self.confirms() { WriteType::WithResponse } else { self.how };
        let words = outbox.last_words();
        let any = !words.is_empty();
        say(words, LET_GO, |bytes| async move { self.peripheral.write(&self.tx, &bytes, how).await.is_ok() }).await;
        if any && !self.confirms() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = self.peripheral.disconnect().await;
    }
}

/// A device that finished connecting, or did not.
struct Joined {
    ext: String,
    device: String,
    link: Link,
    stop: Vec<Vec<u8>>,
    peripheral: Peripheral,
    result: Result<Characteristic, String>,
    answer: Answer,
}

async fn work(inbox: &mut mpsc::UnboundedReceiver<Order>, tell: &Tell) -> Result<(), String> {
    let manager = Manager::new().await.map_err(|e| format!("Bluetooth is not available: {e}"))?;
    let adapter = manager
        .adapters()
        .await
        .ok()
        .and_then(|adapters| adapters.into_iter().next())
        .ok_or("No Bluetooth adapter found. Is Bluetooth turned on?")?;
    let mut events = adapter.events().await.map_err(|e| format!("Bluetooth: {e}"))?;
    lock(&STATE).down = None;

    let mut linked: HashMap<String, Linked> = HashMap::new();
    // When each device was last heard advertising, by its id.
    let mut heard: HashMap<String, Instant> = HashMap::new();
    let (joined_tx, mut joined) = mpsc::unbounded_channel::<Joined>();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut last_sweep = Instant::now();
    let mut scanning = false;

    loop {
        tokio::select! {
            order = inbox.recv() => match order {
                None => return Ok(()),
                Some(Order::Scan { ext, seconds, answer }) => {
                    let result = match adapter.start_scan(ScanFilter::default()).await {
                        Ok(()) => {
                            scanning = true;
                            let now = Instant::now();
                            lock(&STATE).scans.start(&ext, now, now + Duration::from_secs(seconds));
                            Ok(())
                        }
                        Err(e) => Err(format!("Could not look for devices: {e}. Is Bluetooth turned on?")),
                    };
                    let _ = answer.send(result);
                }
                Some(Order::Connect { ext, device, link, stop, answer }) => {
                    if !lock(&STATE).table.claim(&ext, &device) {
                        let _ = answer.send(Err("The device is in use".to_string()));
                        continue;
                    }
                    // The link it had, if it connects again, is replaced by this one.
                    linked.remove(&device);
                    let Some(peripheral) = find(&adapter, &device).await else {
                        lock(&STATE).table.release(&ext, &device);
                        let _ = answer.send(Err("No such device was found. Scan for it first.".to_string()));
                        continue;
                    };
                    let joined_tx = joined_tx.clone();
                    tokio::spawn(async move {
                        let result = match tokio::time::timeout(CONNECT_TIMEOUT, join(&peripheral, &link)).await {
                            Ok(result) => result,
                            Err(_) => Err("it did not answer".to_string()),
                        };
                        let result = result.map_err(|what| format!("Could not connect: {what}. Is the device on, and not connected to another app?"));
                        let _ = joined_tx.send(Joined { ext, device, link, stop, peripheral, result, answer });
                    });
                }
                Some(Order::Drop(devices)) => {
                    // All at once, and done before the next order: a connect that follows finds them gone.
                    let going: Vec<(Linked, Arc<Outbox>)> = devices.into_iter().filter_map(|(device, outbox)| Some((linked.remove(&device)?, outbox))).collect();
                    futures::future::join_all(going.iter().map(|(link, outbox)| link.let_go(outbox))).await;
                    if scanning && !lock(&STATE).scans.expire(Instant::now()) {
                        scanning = false;
                        let _ = adapter.stop_scan().await;
                    }
                }
                Some(Order::Off(answer)) => {
                    let off = matches!(adapter.adapter_state().await, Ok(CentralState::PoweredOff));
                    let _ = answer.send(off.then(|| "Bluetooth is switched off".to_string()));
                }
            },
            event = events.next() => match event {
                None => return Err("Bluetooth stopped".to_string()),
                Some(CentralEvent::DeviceDiscovered(id) | CentralEvent::DeviceUpdated(id)) => {
                    let now = Instant::now();
                    heard.insert(id.to_string(), now);
                    if scanning {
                        if let Ok(peripheral) = adapter.peripheral(&id).await {
                            announce(&peripheral, now, tell).await;
                        }
                    }
                }
                Some(CentralEvent::DeviceDisconnected(id)) => {
                    // Only a device somebody holds connected: one let go on purpose is out of the table already.
                    let device = id.to_string();
                    let holder = lock(&STATE).table.lost(&device);
                    if let Some(ext) = holder {
                        linked.remove(&device);
                        tell(&ext, "bluetooth.lost", json!({ "id": device }));
                    }
                }
                Some(_) => {}
            },
            Some(Joined { ext, device, link, stop, peripheral, result, answer }) = joined.recv() => {
                let result = match result {
                    Ok(tx) => {
                        let outbox = Outbox::new(stop);
                        if lock(&STATE).table.connected(&ext, &device, outbox.clone()) {
                            // With the device's confirmation where it gives one, as the driver that was
                            // once built in always wrote: a Sam Neo 2 sent its two packets (vibration, then suction)
                            // back to back without it obeyed only the first.
                            let how = if tx.properties.contains(CharPropFlags::WRITE) { WriteType::WithResponse } else { WriteType::WithoutResponse };
                            let link_to = Linked { peripheral, tx, how };
                            linked.insert(device.clone(), link_to.clone());
                            tokio::spawn(serve(link_to, link.rx, ext, device, outbox, tell.clone()));
                            Ok(())
                        } else {
                            // Let go while it was connecting. If someone else took it since, it is theirs to keep.
                            if lock(&STATE).table.holder(&device).is_none() {
                                let _ = peripheral.disconnect().await;
                            }
                            Err("The device was let go while it was connecting".to_string())
                        }
                    }
                    Err(reason) => {
                        lock(&STATE).table.release(&ext, &device);
                        let _ = peripheral.disconnect().await;
                        Err(reason)
                    }
                };
                let _ = answer.send(result);
            },
            _ = tick.tick() => {
                if !scanning {
                    continue;
                }
                if !lock(&STATE).scans.expire(Instant::now()) {
                    scanning = false;
                    let _ = adapter.stop_scan().await;
                    continue;
                }
                // A name can arrive without an event saying so (Windows, after the first sighting):
                // while scanning, everything heard is looked over again now and then.
                if last_sweep.elapsed() >= SWEEP_EVERY {
                    last_sweep = Instant::now();
                    for peripheral in adapter.peripherals().await.unwrap_or_default() {
                        if let Some(&at) = heard.get(&peripheral.id().to_string()) {
                            announce(&peripheral, at, tell).await;
                        }
                    }
                }
            },
        }
    }
}

/// The device with this id, among those Bluetooth has heard.
async fn find(adapter: &Adapter, device: &str) -> Option<Peripheral> {
    adapter.peripherals().await.ok()?.into_iter().find(|peripheral| peripheral.id().to_string() == device)
}

/// Tells the scans that have not heard of this device yet, once it has a name.
async fn announce(peripheral: &Peripheral, heard: Instant, tell: &Tell) {
    let device = peripheral.id().to_string();
    if !lock(&STATE).scans.owed(&device, heard) {
        return;
    }
    let Some(name) = peripheral.properties().await.ok().flatten().and_then(|properties| properties.local_name.or(properties.advertisement_name)) else { return };
    let to = lock(&STATE).scans.fresh(&device, heard);
    for ext in to {
        tell(&ext, "bluetooth.found", json!({ "id": device, "name": name }));
    }
}

/// How often a connection is tried before it is given up on, and the wait between tries.
const JOIN_TRIES: u32 = 4;
const JOIN_AGAIN: Duration = Duration::from_millis(700);

/// Connects to `peripheral` and finds where it takes its commands. On Windows the first
/// connection to a device often drops before its services are read ("Not connected"), and the
/// next one holds, so it is tried a few times.
async fn join(peripheral: &Peripheral, link: &Link) -> Result<Characteristic, String> {
    let mut failed = String::new();
    for attempt in 0..JOIN_TRIES {
        if attempt > 0 {
            let _ = peripheral.disconnect().await;
            tokio::time::sleep(JOIN_AGAIN).await;
        }
        match join_once(peripheral, link).await {
            Ok(tx) => return Ok(tx),
            // The device answered and is something else: asking again changes nothing.
            Err(Refused::NotIt) => return Err("it is not the device it seemed to be".into()),
            Err(Refused::Bluetooth(what)) => failed = what,
        }
    }
    Err(failed)
}

enum Refused {
    Bluetooth(String),
    NotIt,
}

async fn join_once(peripheral: &Peripheral, link: &Link) -> Result<Characteristic, Refused> {
    let bluetooth = |e: btleplug::Error| Refused::Bluetooth(e.to_string());
    // Connected still when its extension connects again: the connection is kept.
    if !peripheral.is_connected().await.unwrap_or(false) {
        peripheral.connect().await.map_err(bluetooth)?;
    }
    peripheral.discover_services().await.map_err(bluetooth)?;
    let find = |uuid| peripheral.characteristics().into_iter().find(|c: &Characteristic| c.service_uuid == link.service && c.uuid == uuid);
    let tx = find(link.tx).ok_or(Refused::NotIt)?;
    if let Some(rx) = link.rx.and_then(find) {
        // A device that will not be listened to is still driven.
        let _ = peripheral.subscribe(&rx).await;
    }
    Ok(tx)
}

type Notes = Pin<Box<dyn Stream<Item = ValueNotification> + Send>>;

async fn note(notes: &mut Option<Notes>) -> Option<ValueNotification> {
    match notes {
        Some(notes) => notes.next().await,
        None => std::future::pending().await,
    }
}

/// One connected device's task: sends what is put in its outbox, in order, and passes on
/// what the device says on `rx`. Ends when the device is let go, lost or linked anew.
async fn serve(link: Linked, rx: Option<Uuid>, ext: String, device: String, outbox: Arc<Outbox>, tell: Tell) {
    let mut notes = match rx {
        Some(_) => link.peripheral.notifications().await.ok(),
        None => None,
    };
    let mut shut = outbox.shut.subscribe();
    loop {
        tokio::select! {
            _ = async { drop(shut.wait_for(|shut| *shut).await) } => return,
            _ = outbox.waiting.notified() => {
                // A write that fails is left at that: if the device is gone, Bluetooth says so itself.
                while let Some(bytes) = outbox.next() {
                    link.write(&bytes).await;
                }
            }
            said = note(&mut notes) => match said {
                Some(said) if Some(said.uuid) == rx => tell(&ext, "bluetooth.data", json!({ "id": device, "bytes": said.value })),
                Some(_) => {}
                None => notes = None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVICE: &str = "1775244d-6b43-439b-877c-060f2d9bed07";
    const TX: &str = "1775ff55-6b43-439b-877c-060f2d9bed07";
    const RX: &str = "1775ff51-6b43-439b-877c-060f2d9bed07";

    fn nobody() -> Tell {
        panic!("Bluetooth is not to be started for this")
    }

    #[test]
    fn a_scan_runs_thirty_seconds_unless_told_and_never_over_a_minute() {
        assert_eq!(seconds(&json!({})), 30);
        assert_eq!(seconds(&json!({ "seconds": null })), 30);
        assert_eq!(seconds(&json!({ "seconds": "5" })), 30);
        assert_eq!(seconds(&json!({ "seconds": 5 })), 5);
        assert_eq!(seconds(&json!({ "seconds": 2.6 })), 3);
        assert_eq!(seconds(&json!({ "seconds": 0 })), 1);
        assert_eq!(seconds(&json!({ "seconds": -4 })), 1);
        assert_eq!(seconds(&json!({ "seconds": 3600 })), 60);
        assert_eq!(seconds(&json!({ "seconds": 1e300 })), 60);
    }

    #[test]
    fn a_device_is_named_by_a_short_plain_string() {
        assert_eq!(device(&json!({ "id": "C0:FF:EE:00:11:22" })).unwrap(), "C0:FF:EE:00:11:22");
        assert!(device(&json!({})).is_err());
        assert!(device(&json!({ "id": 7 })).is_err());
        assert!(device(&json!({ "id": "" })).is_err());
        assert!(device(&json!({ "id": "a\nb" })).is_err());
        assert!(device(&json!({ "id": "x".repeat(MAX_ID + 1) })).is_err());
    }

    #[test]
    fn a_link_is_read_as_whole_uuids() {
        let service = Uuid::parse_str(SERVICE).unwrap();
        let (tx, rx) = (Uuid::parse_str(TX).unwrap(), Uuid::parse_str(RX).unwrap());
        assert_eq!(Link::read(&json!({ "id": "a", "service": SERVICE, "tx": TX, "rx": RX })).unwrap(), Link { service, tx, rx: Some(rx) });
        assert_eq!(Link::read(&json!({ "service": SERVICE, "tx": TX })).unwrap(), Link { service, tx, rx: None });
        assert_eq!(Link::read(&json!({ "service": SERVICE, "tx": TX, "rx": null })).unwrap().rx, None);
        assert_eq!(Link::read(&json!({ "service": SERVICE.to_uppercase(), "tx": TX })).unwrap().service, service);
        assert!(Link::read(&json!({ "tx": TX })).is_err());
        assert!(Link::read(&json!({ "service": SERVICE })).is_err());
        assert!(Link::read(&json!({ "service": SERVICE, "tx": "ff55" })).is_err(), "no short forms");
        assert!(Link::read(&json!({ "service": SERVICE.replace('-', ""), "tx": TX })).is_err(), "only the form with dashes");
        assert!(Link::read(&json!({ "service": format!("{{{SERVICE}}}"), "tx": TX })).is_err());
        assert!(Link::read(&json!({ "service": SERVICE, "tx": TX, "rx": "nonsense" })).is_err(), "an rx that is given must be one");
        assert!(Link::read(&json!({ "service": SERVICE, "tx": TX, "rx": 5 })).is_err());
    }

    #[test]
    fn a_write_is_a_short_list_of_bytes() {
        assert_eq!(bytes(&json!({ "bytes": [0, 1, 255] })).unwrap(), [0, 1, 255]);
        assert_eq!(bytes(&json!({ "bytes": vec![7; MAX_WRITE] })).unwrap().len(), MAX_WRITE);
        assert!(bytes(&json!({ "bytes": vec![7; MAX_WRITE + 1] })).is_err());
        assert!(bytes(&json!({ "bytes": [] })).is_err());
        assert!(bytes(&json!({})).is_err());
        assert!(bytes(&json!({ "bytes": "AQI=" })).is_err());
        assert!(bytes(&json!({ "bytes": [1, 256] })).is_err());
        assert!(bytes(&json!({ "bytes": [1, -1] })).is_err());
        assert!(bytes(&json!({ "bytes": [1, 1.5] })).is_err());
        assert!(bytes(&json!({ "bytes": [1, "2"] })).is_err());
        assert!(bytes(&json!({ "bytes": [1, null] })).is_err());
    }

    #[test]
    fn what_makes_a_device_stop_is_a_few_short_packets() {
        assert_eq!(stop_packets(&json!({})).unwrap(), Vec::<Vec<u8>>::new());
        assert_eq!(stop_packets(&json!({ "stop": null })).unwrap(), Vec::<Vec<u8>>::new());
        assert_eq!(stop_packets(&json!({ "stop": [] })).unwrap(), Vec::<Vec<u8>>::new());
        assert_eq!(stop_packets(&json!({ "stop": [[1, 2], [255]] })).unwrap(), [vec![1, 2], vec![255]]);
        assert_eq!(stop_packets(&json!({ "stop": vec![vec![7; MAX_WRITE]; MAX_STOP] })).unwrap().len(), MAX_STOP);
        assert!(stop_packets(&json!({ "stop": vec![vec![7]; MAX_STOP + 1] })).is_err());
        assert!(stop_packets(&json!({ "stop": [vec![7; MAX_WRITE + 1]] })).is_err());
        assert!(stop_packets(&json!({ "stop": [[1], []] })).is_err(), "a packet of nothing is no packet");
        assert!(stop_packets(&json!({ "stop": [1, 2] })).is_err(), "packets, not bytes");
        assert!(stop_packets(&json!({ "stop": [[1, 256]] })).is_err());
        assert!(stop_packets(&json!({ "stop": [[1, -1]] })).is_err());
        assert!(stop_packets(&json!({ "stop": "AQI=" })).is_err());
        assert!(stop_packets(&json!({ "stop": 0 })).is_err());
    }

    #[test]
    fn a_device_let_go_is_told_to_stop_and_nothing_older() {
        // What still waited would only be undone by the stop that follows it.
        let outbox = Outbox::new(vec![vec![9], vec![8]]);
        outbox.push(vec![1]);
        outbox.push(vec![2]);
        outbox.close();
        assert_eq!(outbox.last_words(), [vec![9], vec![8]]);
        assert_eq!(outbox.next(), None, "nothing is left for the task that served it to send after the stop");

        // With no stop given, the page's own last writes are its last words.
        let outbox = Outbox::new(Vec::new());
        outbox.push(vec![1]);
        outbox.push(vec![2]);
        outbox.close();
        assert_eq!(outbox.last_words(), [vec![1], vec![2]]);
        assert_eq!(outbox.next(), None);

        // And nothing is taken for a device that was let go.
        outbox.push(vec![3]);
        assert_eq!(outbox.next(), None);
        assert!(outbox.last_words().is_empty());
    }

    fn briefly<T>(doing: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(doing)
    }

    #[test]
    fn last_words_go_in_order_and_end_at_the_first_that_does_not() {
        let said = std::cell::RefCell::new(Vec::new());
        let write = |bytes: Vec<u8>| {
            said.borrow_mut().push(bytes[0]);
            let went = bytes[0] != 3;
            async move { went }
        };
        briefly(say(vec![vec![1], vec![2]], Duration::from_secs(5), write));
        assert_eq!(*said.borrow(), [1, 2]);
        said.borrow_mut().clear();
        briefly(say(vec![vec![1], vec![3], vec![4]], Duration::from_secs(5), write));
        assert_eq!(*said.borrow(), [1, 3], "the device is gone: no more is tried");
    }

    #[test]
    fn a_device_that_does_not_answer_holds_nothing_up() {
        let tried = std::cell::Cell::new(0);
        let began = Instant::now();
        briefly(say(vec![vec![1], vec![2]], Duration::from_millis(50), |_| {
            tried.set(tried.get() + 1);
            std::future::pending::<bool>()
        }));
        assert_eq!(tried.get(), 1);
        assert!(began.elapsed() >= Duration::from_millis(50) && began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
    }

    /// Through `answer`, against the scans the app really keeps.
    #[test]
    fn a_scan_is_ended_by_its_own_extension_only() {
        let now = Instant::now();
        {
            let mut state = lock(&STATE);
            state.scans.start("test-scan-a", now, now + Duration::from_secs(60));
            state.scans.start("test-scan-b", now, now + Duration::from_secs(60));
        }
        assert!(answer(&nobody, "test-scan-a", "bluetooth.stopScan", &Value::Null).is_ok());
        assert!(!lock(&STATE).scans.scanning("test-scan-a", now));
        assert!(lock(&STATE).scans.scanning("test-scan-b", now), "another extension's scan goes on");
        assert!(answer(&nobody, "test-scan-a", "bluetooth.stopScan", &Value::Null).is_ok(), "harmless when none runs");
        lock(&STATE).scans.forget(Some("test-scan-b"));
    }

    #[test]
    fn a_connect_with_a_stop_that_is_none_is_refused_before_bluetooth_hears_of_it() {
        let link = |stop: Value| json!({ "id": "test-device-of-nobody-2", "service": SERVICE, "tx": TX, "stop": stop });
        assert!(matches!(answer(&nobody, "test-c", "bluetooth.connect", &link(json!([[1, 256]]))), Err(AppError::NotAllowed)));
        assert!(matches!(answer(&nobody, "test-c", "bluetooth.connect", &link(json!(vec![vec![1]; MAX_STOP + 1]))), Err(AppError::NotAllowed)));
        assert_eq!(lock(&STATE).table.holder("test-device-of-nobody-2"), None);
    }

    #[test]
    fn writes_wait_in_order_and_the_oldest_goes_when_too_many_wait() {
        let outbox = Outbox::new(Vec::new());
        outbox.push(vec![1]);
        outbox.push(vec![2]);
        assert_eq!(outbox.next(), Some(vec![1]));
        assert_eq!(outbox.next(), Some(vec![2]));
        assert_eq!(outbox.next(), None);
        for n in 0..MAX_PENDING as u8 + 3 {
            outbox.push(vec![n]);
        }
        let left: Vec<u8> = std::iter::from_fn(|| outbox.next()).map(|bytes| bytes[0]).collect();
        assert_eq!(left, (3..MAX_PENDING as u8 + 3).collect::<Vec<_>>());
    }

    #[test]
    fn a_device_belongs_to_the_extension_that_connected_it() {
        let mut table = Table::default();
        assert!(table.claim("sync", "A"));
        assert_eq!(table.holder("A"), Some("sync"));
        // While it is being connected: taken, but not yet to write to or to count.
        assert!(!table.claim("other", "A"));
        assert!(!table.claim("sync", "A"), "one connect at a time");
        assert!(table.outbox("sync", "A").is_none());
        assert!(table.of("sync").is_empty());

        let outbox = Outbox::new(Vec::new());
        assert!(table.connected("sync", "A", outbox.clone()));
        assert!(Arc::ptr_eq(&table.outbox("sync", "A").unwrap(), &outbox));
        assert_eq!(table.of("sync"), ["A"]);

        // Another extension cannot write to it, take it or let it go.
        assert!(table.outbox("other", "A").is_none());
        assert!(!table.claim("other", "A"));
        assert!(table.release("other", "A").is_none());
        assert!(table.of("other").is_empty());
        assert_eq!(table.holder("A"), Some("sync"));
        assert!(!*outbox.shut.borrow());

        // Its own extension lets it go, and then anyone may have it.
        assert!(Arc::ptr_eq(&table.release("sync", "A").unwrap(), &outbox));
        assert!(*outbox.shut.borrow(), "the task that served it ends");
        assert_eq!(table.holder("A"), None);
        assert!(table.claim("other", "A"));
    }

    #[test]
    fn connecting_again_replaces_the_link_and_a_claim_let_go_is_not_connected() {
        let mut table = Table::default();
        let first = Outbox::new(Vec::new());
        assert!(table.claim("sync", "A") && table.connected("sync", "A", first.clone()));
        assert!(table.claim("sync", "A"), "its own extension may connect again");
        assert!(*first.shut.borrow());
        assert!(table.outbox("sync", "A").is_none(), "no writes until it is connected again");
        let second = Outbox::new(Vec::new());
        assert!(table.connected("sync", "A", second.clone()));
        assert!(Arc::ptr_eq(&table.outbox("sync", "A").unwrap(), &second));

        // Stopped while a device was still connecting: the connection is not kept.
        assert!(table.claim("sync", "B"));
        table.forget(Some("sync"));
        assert!(!table.connected("sync", "B", Outbox::new(Vec::new())));
        assert_eq!(table.holder("B"), None);
        // Nor one that was never claimed, or was claimed by another.
        assert!(table.claim("other", "C"));
        assert!(!table.connected("sync", "C", Outbox::new(Vec::new())));
        assert!(!table.connected("sync", "D", Outbox::new(Vec::new())));
    }

    #[test]
    fn a_lost_device_is_told_to_its_extension_once() {
        let mut table = Table::default();
        let outbox = Outbox::new(Vec::new());
        assert!(table.claim("sync", "A") && table.connected("sync", "A", outbox.clone()));
        assert!(table.claim("sync", "B"));
        assert_eq!(table.lost("B"), None, "one still connecting was not there to lose");
        assert_eq!(table.holder("B"), Some("sync"));
        assert_eq!(table.lost("Z"), None);
        assert_eq!(table.lost("A"), Some("sync".to_string()));
        assert!(*outbox.shut.borrow());
        assert_eq!(table.lost("A"), None);
        assert!(table.of("sync").is_empty());
    }

    #[test]
    fn stopping_an_extension_forgets_what_it_holds_and_nothing_else() {
        let mut table = Table::default();
        let (a, b, c) = (Outbox::new(Vec::new()), Outbox::new(Vec::new()), Outbox::new(Vec::new()));
        assert!(table.claim("sync", "B") && table.connected("sync", "B", b.clone()));
        assert!(table.claim("sync", "A") && table.connected("sync", "A", a.clone()));
        assert!(table.claim("sync", "still-connecting"));
        assert!(table.claim("other", "C") && table.connected("other", "C", c.clone()));
        assert_eq!(table.of("sync"), ["A", "B"]);

        let mut gone = table.forget(Some("sync"));
        gone.sort_by(|x, y| x.1.cmp(&y.1));
        assert_eq!(gone.iter().map(|(ext, device, _)| (ext.as_str(), device.as_str())).collect::<Vec<_>>(), [("sync", "A"), ("sync", "B")]);
        assert!(Arc::ptr_eq(&gone[0].2, &a) && *a.shut.borrow() && *b.shut.borrow());
        assert!(table.of("sync").is_empty());
        assert_eq!(table.holder("still-connecting"), None);
        assert_eq!(table.of("other"), ["C"]);
        assert!(!*c.shut.borrow());

        // On lock: everyone's.
        assert!(table.claim("sync", "A") && table.connected("sync", "A", Outbox::new(Vec::new())));
        assert_eq!(table.forget(None).len(), 2);
        assert!(table.held.is_empty());
        assert!(*c.shut.borrow());
    }

    #[test]
    fn a_scan_tells_of_each_device_once_and_only_of_those_heard_since_it_began() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut scans = Scans::default();
        assert!(!scans.owed("A", at(0)));
        assert!(scans.fresh("A", at(0)).is_empty(), "nobody scans");

        scans.start("sync", at(10), at(40));
        assert!(!scans.owed("old", at(9)));
        assert!(scans.fresh("old", at(9)).is_empty(), "heard before the scan, and maybe long gone");
        assert!(scans.owed("A", at(11)));
        assert_eq!(scans.fresh("A", at(11)), ["sync"]);
        assert!(!scans.owed("A", at(12)));
        assert!(scans.fresh("A", at(12)).is_empty(), "once per scan");
        assert_eq!(scans.fresh("B", at(12)), ["sync"]);

        // Another extension's scan hears of it for itself.
        scans.start("other", at(20), at(30));
        assert_eq!(scans.fresh("A", at(21)), ["other"]);
        // A new scan of the same extension tells again.
        scans.start("sync", at(22), at(52));
        assert_eq!(scans.fresh("A", at(23)), ["sync"]);

        assert!(scans.scanning("other", at(29)) && scans.scanning("sync", at(29)));
        assert!(!scans.scanning("other", at(30)), "over the moment its time is up");
        assert!(scans.expire(at(30)), "one scan is left");
        assert!(scans.fresh("C", at(31)) == ["sync"]);
        assert!(!scans.expire(at(52)));
        assert!(!scans.scanning("sync", at(52)) && !scans.scanning("nobody", at(0)));
        assert!(scans.fresh("D", at(53)).is_empty());
    }

    #[test]
    fn status_tells_an_extension_of_its_own_devices_only() {
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.table.claim("sync", "B") && state.table.connected("sync", "B", Outbox::new(Vec::new())));
        assert!(state.table.claim("sync", "A") && state.table.connected("sync", "A", Outbox::new(Vec::new())));
        assert!(state.table.claim("other", "C") && state.table.connected("other", "C", Outbox::new(Vec::new())));
        state.scans.start("other", now, now + Duration::from_secs(30));
        assert_eq!(status(&state, "sync", None, now), json!({ "available": true, "error": null, "scanning": false, "connected": ["A", "B"] }));
        assert_eq!(status(&state, "other", None, now), json!({ "available": true, "error": null, "scanning": true, "connected": ["C"] }));

        // Why its own last scan or connect failed, and nobody else's.
        state.failed.insert("sync".into(), "Could not connect".into());
        assert_eq!(status(&state, "sync", None, now)["error"], "Could not connect");
        assert_eq!(status(&state, "sync", None, now)["available"], true);
        assert_eq!(status(&state, "other", None, now)["error"], Value::Null);

        // Without Bluetooth that is what is wrong, whatever else was.
        let off = status(&state, "sync", Some("Bluetooth is switched off".into()), now);
        assert_eq!((&off["available"], &off["error"]), (&json!(false), &json!("Bluetooth is switched off")));
    }

    /// Through `answer`, as a page's call arrives, against the table the app really keeps.
    #[test]
    fn one_extension_cannot_write_to_or_let_go_of_anothers_device() {
        let (mine, theirs) = ("test-device-of-a", "test-device-of-b");
        let outbox = Outbox::new(Vec::new());
        {
            let mut state = lock(&STATE);
            assert!(state.table.claim("test-a", mine) && state.table.connected("test-a", mine, Outbox::new(Vec::new())));
            assert!(state.table.claim("test-b", theirs) && state.table.connected("test-b", theirs, outbox.clone()));
        }
        let link = json!({ "id": theirs, "service": SERVICE, "tx": TX });
        assert!(matches!(answer(&nobody, "test-a", "bluetooth.write", &json!({ "id": theirs, "bytes": [1] })), Err(AppError::NotAllowed)));
        assert!(matches!(answer(&nobody, "test-a", "bluetooth.disconnect", &json!({ "id": theirs })), Err(AppError::NotAllowed)));
        assert!(matches!(answer(&nobody, "test-a", "bluetooth.connect", &link), Err(AppError::NotAllowed)));
        assert_eq!(outbox.next(), None);
        assert!(!*outbox.shut.borrow());
        assert_eq!(lock(&STATE).table.holder(theirs), Some("test-b"));

        // Its own it writes to, in order.
        assert!(answer(&nobody, "test-b", "bluetooth.write", &json!({ "id": theirs, "bytes": [1, 2] })).is_ok());
        assert!(answer(&nobody, "test-b", "bluetooth.write", &json!({ "id": theirs, "bytes": [3] })).is_ok());
        assert_eq!((outbox.next(), outbox.next()), (Some(vec![1, 2]), Some(vec![3])));
        // Nothing is written to a device nobody connected, and letting one go twice is no error.
        assert!(matches!(answer(&nobody, "test-b", "bluetooth.write", &json!({ "id": "test-device-of-nobody", "bytes": [1] })), Err(AppError::NotAllowed)));
        assert!(answer(&nobody, "test-b", "bluetooth.disconnect", &json!({ "id": theirs })).is_ok());
        assert!(*outbox.shut.borrow());
        assert!(answer(&nobody, "test-b", "bluetooth.disconnect", &json!({ "id": theirs })).is_ok());
        assert!(matches!(answer(&nobody, "test-b", "bluetooth.write", &json!({ "id": theirs, "bytes": [1] })), Err(AppError::NotAllowed)));
        assert!(matches!(answer(&nobody, "test-a", "bluetooth.pair", &json!({})), Err(AppError::NotAllowed)));
        lock(&STATE).table.forget(Some("test-a"));
    }
}

/// On real hardware: `cargo test --lib extension_bluetooth_on_this_computer -- --ignored --nocapture`.
/// Scans for twenty seconds as an extension would and prints what its pages would be told.
#[cfg(test)]
#[test]
#[ignore]
fn extension_bluetooth_on_this_computer() {
    let tell = || -> Tell { Arc::new(|ext: &str, name: &str, data: Value| println!("to {ext}: {name} {data}")) };
    println!("{:?}", answer(&tell, "probe", "bluetooth.status", &Value::Null));
    println!("scan: {:?}", answer(&tell, "probe", "bluetooth.scan", &json!({ "seconds": 15 })));
    for _ in 0..20 {
        thread::sleep(Duration::from_secs(1));
        println!("{:?}", answer(&tell, "probe", "bluetooth.status", &Value::Null));
    }
}
