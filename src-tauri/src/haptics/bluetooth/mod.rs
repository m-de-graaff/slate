//! Slate's own Bluetooth: finds The Handy and the Svakom Sam Neo 2 (Pro), connects to them and
//! drives them, with no Intiface in between. Runs on a thread of its own; the app hands it the
//! same `Command`s it would send Intiface.

pub mod protocol;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use btleplug::api::{Central, CentralEvent, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral, PeripheralId};
use futures::StreamExt;
use serde::Serialize;
use tokio::sync::{mpsc, watch};

use super::buttplug::{Command, Device};
use protocol::{Kind, Want};

/// Device numbers from here on are Slate's own; Intiface's start at 0 and never get this far.
pub const FIRST_INDEX: u32 = 1_000_000;

/// How long a search runs once started.
const SEARCH_FOR: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How often a search looks over every device seen so far.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BluetoothStatus {
    /// Bluetooth is in use: devices are found and kept connected.
    pub on: bool,
    /// Looking for devices now.
    pub searching: bool,
    pub devices: Vec<Device>,
    pub error: Option<String>,
}

enum Order {
    Command(Command),
    Search,
}

pub struct Bluetooth {
    orders: mpsc::UnboundedSender<Order>,
    status: Arc<Mutex<BluetoothStatus>>,
    quit: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Bluetooth {
    /// Starts looking for devices, and connects to each one Slate can drive as it is found.
    pub fn start() -> Bluetooth {
        let status = Arc::new(Mutex::new(BluetoothStatus { on: true, searching: true, ..BluetoothStatus::default() }));
        let quit = Arc::new(AtomicBool::new(false));
        let (orders, inbox) = mpsc::unbounded_channel();
        {
            let (status, quit) = (status.clone(), quit.clone());
            thread::spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(e) => return fail(&status, format!("Bluetooth could not start: {e}")),
                };
                runtime.block_on(async {
                    if let Err(reason) = run(inbox, status.clone(), quit).await {
                        fail(&status, reason);
                    }
                });
            });
        }
        Bluetooth { orders, status, quit }
    }

    pub fn send(&self, command: Command) {
        let _ = self.orders.send(Order::Command(command));
    }

    /// Looks for devices again, for a while.
    pub fn search(&self) {
        let _ = self.orders.send(Order::Search);
    }

    pub fn status(&self) -> BluetoothStatus {
        lock(&self.status).clone()
    }

    pub fn devices(&self) -> Vec<Device> {
        lock(&self.status).devices.clone()
    }
}

impl Drop for Bluetooth {
    /// Stops every device and lets them go.
    fn drop(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        let _ = self.orders.send(Order::Command(Command::StopAll));
    }
}

fn fail(status: &Mutex<BluetoothStatus>, reason: String) {
    let mut now = lock(status);
    now.searching = false;
    now.devices.clear();
    now.error = Some(reason);
}

/// A device that is connected, and the line to the task that writes to it.
struct Linked {
    index: u32,
    peripheral: Peripheral,
    wants: watch::Sender<Option<(Want, Instant)>>,
}

/// A device that finished connecting, or did not.
type Joined = (PeripheralId, Result<(Linked, Device), String>);

async fn run(mut inbox: mpsc::UnboundedReceiver<Order>, status: Arc<Mutex<BluetoothStatus>>, quit: Arc<AtomicBool>) -> Result<(), String> {
    let manager = Manager::new().await.map_err(|e| format!("Bluetooth is not available: {e}"))?;
    let adapter = manager
        .adapters()
        .await
        .ok()
        .and_then(|adapters| adapters.into_iter().next())
        .ok_or("No Bluetooth adapter found. Is Bluetooth turned on?")?;
    let mut events = adapter.events().await.map_err(|e| format!("Bluetooth: {e}"))?;
    let mut search_until = search(&adapter, &status).await;

    let mut linked: HashMap<PeripheralId, Linked> = HashMap::new();
    let mut connecting: Vec<PeripheralId> = Vec::new();
    // Each device keeps its number for as long as Bluetooth is on, across reconnects.
    let mut numbers: HashMap<PeripheralId, u32> = HashMap::new();
    let (joined_tx, mut joined) = mpsc::unbounded_channel::<Joined>();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut last_sweep = Instant::now();

    loop {
        if quit.load(Ordering::SeqCst) {
            break;
        }
        tokio::select! {
            order = inbox.recv() => match order {
                None => break,
                Some(Order::Search) => search_until = search(&adapter, &status).await,
                Some(Order::Command(command)) => {
                    for link in linked.values() {
                        if let Some(want) = want_of(&command, link.index) {
                            let _ = link.wants.send(Some((want, Instant::now())));
                        }
                    }
                }
            },
            event = events.next() => {
                let Some(event) = event else { break };
                match event {
                    CentralEvent::DeviceDiscovered(id) | CentralEvent::DeviceUpdated(id) => {
                        if linked.contains_key(&id) || connecting.contains(&id) {
                            continue;
                        }
                        let Ok(peripheral) = adapter.peripheral(&id).await else { continue };
                        if let Some(found) = drivable(peripheral).await {
                            start_join(found, &mut numbers, &mut connecting, &joined_tx);
                        }
                    }
                    CentralEvent::DeviceDisconnected(id) if linked.remove(&id).is_some() => {
                        let gone = numbers.get(&id).copied();
                        lock(&status).devices.retain(|d| Some(d.index) != gone);
                        // It may come back: look for it again for a while.
                        search_until = search(&adapter, &status).await;
                    }
                    _ => {}
                }
            },
            Some((id, result)) = joined.recv() => {
                connecting.retain(|c| c != &id);
                match result {
                    Ok((link, device)) => {
                        let mut now = lock(&status);
                        now.devices.retain(|d| d.index != device.index);
                        now.devices.push(device);
                        now.error = None;
                        linked.insert(id, link);
                    }
                    Err(reason) => lock(&status).error = Some(reason),
                }
            },
            _ = tick.tick() => {
                if search_until.is_some_and(|until| Instant::now() >= until) {
                    search_until = None;
                    let _ = adapter.stop_scan().await;
                    lock(&status).searching = false;
                }
                // A name can arrive without an event saying so (Windows, after the first sighting):
                // while searching, everything seen is looked over again now and then.
                if search_until.is_some() && last_sweep.elapsed() >= SWEEP_EVERY {
                    last_sweep = Instant::now();
                    for peripheral in adapter.peripherals().await.unwrap_or_default() {
                        let id = peripheral.id();
                        if linked.contains_key(&id) || connecting.contains(&id) {
                            continue;
                        }
                        if let Some(found) = drivable(peripheral).await {
                            start_join(found, &mut numbers, &mut connecting, &joined_tx);
                        }
                    }
                }
            },
        }
    }

    // Stop every device, then let go of them.
    for link in linked.values() {
        let _ = link.wants.send(Some((Want::Stop, Instant::now())));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _ = adapter.stop_scan().await;
    for (_, link) in linked.drain() {
        let _ = link.peripheral.disconnect().await;
    }
    let mut now = lock(&status);
    *now = BluetoothStatus { on: false, ..BluetoothStatus::default() };
    Ok(())
}

/// A device seen in a search that Slate can drive: it, its kind and the name it advertised.
async fn drivable(peripheral: Peripheral) -> Option<(Peripheral, Kind, String)> {
    let properties = peripheral.properties().await.ok()??;
    let name = properties.local_name.or(properties.advertisement_name)?;
    let kind = protocol::identify(&name)?;
    Some((peripheral, kind, name))
}

/// Connects a found device in a task of its own; the result comes back on `report`.
fn start_join(
    (peripheral, kind, name): (Peripheral, Kind, String),
    numbers: &mut HashMap<PeripheralId, u32>,
    connecting: &mut Vec<PeripheralId>,
    report: &mpsc::UnboundedSender<Joined>,
) {
    let id = peripheral.id();
    let next = FIRST_INDEX + numbers.len() as u32;
    let index = *numbers.entry(id.clone()).or_insert(next);
    connecting.push(id.clone());
    let report = report.clone();
    tokio::spawn(async move {
        let result = join(peripheral, kind, &name, index).await;
        let _ = report.send((id, result));
    });
}

/// Starts a search; when it ends.
async fn search(adapter: &Adapter, status: &Mutex<BluetoothStatus>) -> Option<Instant> {
    match adapter.start_scan(ScanFilter::default()).await {
        Ok(()) => {
            lock(status).searching = true;
            Some(Instant::now() + SEARCH_FOR)
        }
        Err(e) => {
            let mut now = lock(status);
            now.searching = false;
            now.error = Some(format!("Could not look for devices: {e}. Is Bluetooth turned on?"));
            None
        }
    }
}

/// What `command` asks of the device numbered `index`, if anything.
fn want_of(command: &Command, index: u32) -> Option<Want> {
    match *command {
        Command::StopAll => Some(Want::Stop),
        Command::Linear { device, position, duration_ms } if device == index => Some(Want::Move { position, duration_ms }),
        Command::Scalar { device, value } if device == index => Some(Want::Level(value)),
        _ => None,
    }
}

/// Connects to `peripheral`, makes it ready, and starts the task that writes to it.
async fn join(peripheral: Peripheral, kind: Kind, advertised: &str, index: u32) -> Result<(Linked, Device), String> {
    let name = kind.display_name(advertised);
    let refused = |what: &str| format!("Could not connect to {name}: {what}. Is it on, and not connected to another app such as Intiface?");
    tokio::time::timeout(CONNECT_TIMEOUT, peripheral.connect())
        .await
        .map_err(|_| refused("it did not answer"))?
        .map_err(|e| refused(&e.to_string()))?;
    let ready = async {
        peripheral.discover_services().await.map_err(|e| refused(&e.to_string()))?;
        let link = kind.link();
        let find = |uuid| peripheral.characteristics().into_iter().find(|c: &Characteristic| c.service_uuid == link.service && c.uuid == uuid);
        let tx = find(link.tx).ok_or_else(|| refused("it is not the device it seemed to be"))?;
        if let Some(rx) = link.rx.and_then(find) {
            // Its answers are not needed, but the Handy expects someone to be listening.
            let _ = peripheral.subscribe(&rx).await;
        }
        let mut seq = 0;
        for packet in protocol::hello(kind, &mut seq) {
            write(&peripheral, &tx, &packet).await.map_err(|e| refused(&e))?;
        }
        Ok::<_, String>((tx, seq))
    };
    let (tx, seq) = match ready.await {
        Ok(ready) => ready,
        Err(reason) => {
            let _ = peripheral.disconnect().await;
            return Err(reason);
        }
    };
    let (wants, inbox) = watch::channel(None);
    tokio::spawn(drive(peripheral.clone(), tx, kind, inbox, seq));
    let device = Device { index, name, linear: u32::from(kind.moves()), scalars: kind.scalars() };
    Ok((Linked { index, peripheral, wants }, device))
}

async fn write(peripheral: &Peripheral, tx: &Characteristic, packet: &[u8]) -> Result<(), String> {
    peripheral.write(tx, packet, WriteType::WithResponse).await.map_err(|e| e.to_string())
}

/// Writes what the device is asked, the latest ask only, and keeps it awake in between. Ends
/// when the device is let go or a write fails (it was lost; the disconnect is reported apart).
async fn drive(peripheral: Peripheral, tx: Characteristic, kind: Kind, mut wants: watch::Receiver<Option<(Want, Instant)>>, mut seq: u32) {
    let mut last: Option<Want> = None;
    loop {
        let packets = match tokio::time::timeout(protocol::KEEPALIVE, wants.changed()).await {
            Ok(Err(_)) => return,
            Ok(Ok(())) => {
                let Some((want, asked)) = *wants.borrow_and_update() else { continue };
                // A move that waited for the last write to finish has that much less time.
                let want = match want {
                    Want::Move { position, duration_ms } => {
                        let waited = asked.elapsed().as_millis().min(u128::from(duration_ms)) as u32;
                        Want::Move { position, duration_ms: (duration_ms - waited).max(1) }
                    }
                    other => other,
                };
                last = Some(want);
                protocol::encode(kind, want, &mut seq)
            }
            Err(_) => protocol::keepalive(kind, last, &mut seq),
        };
        for packet in packets {
            if write(&peripheral, &tx, &packet).await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_reaches_only_the_device_it_names() {
        let index = FIRST_INDEX + 1;
        assert_eq!(want_of(&Command::Linear { device: index, position: 0.5, duration_ms: 300 }, index), Some(Want::Move { position: 0.5, duration_ms: 300 }));
        assert_eq!(want_of(&Command::Scalar { device: FIRST_INDEX, value: 0.5 }, index), None);
        assert_eq!(want_of(&Command::StopAll, index), Some(Want::Stop));
        assert_eq!(want_of(&Command::Scan, index), None);
    }
}

/// On real hardware: `cargo test --lib bluetooth_on_this_computer -- --ignored --nocapture`.
/// Looks for devices for twenty seconds and says what it found.
#[cfg(test)]
#[test]
#[ignore]
fn bluetooth_on_this_computer() {
    let bluetooth = Bluetooth::start();
    for _ in 0..20 {
        thread::sleep(Duration::from_secs(1));
        println!("{:?}", bluetooth.status());
    }
}

/// On real hardware: `cargo test --lib bluetooth_drives_devices_on_this_computer -- --ignored --nocapture`.
/// Connects whatever it finds within thirty seconds, then strokes each stroker twice and runs
/// each other device at half and full for a second each.
#[cfg(test)]
#[test]
#[ignore]
fn bluetooth_drives_devices_on_this_computer() {
    let bluetooth = Bluetooth::start();
    let end = Instant::now() + Duration::from_secs(30);
    let mut seen = 0;
    while Instant::now() < end {
        thread::sleep(Duration::from_secs(1));
        let status = bluetooth.status();
        if status.devices.len() != seen || status.error.is_some() {
            seen = status.devices.len();
            println!("{status:?}");
        }
        if seen >= 2 {
            break;
        }
    }
    for device in bluetooth.devices() {
        println!("driving {} ({})", device.name, device.index);
        if device.can_move() {
            for position in [1.0, 0.0, 1.0, 0.0] {
                bluetooth.send(Command::Linear { device: device.index, position, duration_ms: 500 });
                thread::sleep(Duration::from_millis(600));
            }
        } else {
            for value in [0.5, 1.0, 0.0] {
                bluetooth.send(Command::Scalar { device: device.index, value });
                thread::sleep(Duration::from_secs(1));
            }
        }
    }
    println!("final {:?}", bluetooth.status());
    drop(bluetooth);
    thread::sleep(Duration::from_secs(1));
}
