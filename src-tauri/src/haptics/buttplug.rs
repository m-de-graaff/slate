//! A small client for the Buttplug protocol (spec v3), spoken by Intiface Central over a local
//! WebSocket. Intiface pairs the devices; this side lists them and tells them what to do.
//! Only the messages Slate needs: handshake, scanning, the device list, moves, intensities,
//! stop.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

/// One device Intiface offers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Device {
    pub index: u32,
    pub name: String,
    /// Features that move to a place over a time (strokers): `LinearCmd`.
    pub linear: u32,
    /// Features set to an intensity, with their kind ("Vibrate", "Oscillate", "Constrict"...): `ScalarCmd`.
    pub scalars: Vec<String>,
}

impl Device {
    pub fn can_move(&self) -> bool {
        self.linear > 0
    }
}

/// What the app asks of the connection.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Scan,
    /// Move every movable feature of `device` to `position` (0 to 1) over `duration_ms`.
    Linear { device: u32, position: f64, duration_ms: u32 },
    /// Set every intensity feature of `device` to `value` (0 to 1).
    Scalar { device: u32, value: f64 },
    StopAll,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    pub connected: bool,
    pub server: String,
    pub devices: Vec<Device>,
    pub error: Option<String>,
}

/// The `Device` a `DeviceList` entry or a `DeviceAdded` message describes.
pub fn read_device(value: &Value) -> Option<Device> {
    let index = value.get("DeviceIndex")?.as_u64()? as u32;
    let name = value.get("DeviceDisplayName").and_then(Value::as_str).filter(|s| !s.is_empty())
        .or_else(|| value.get("DeviceName").and_then(Value::as_str))?
        .to_string();
    let messages = value.get("DeviceMessages")?;
    let linear = messages.get("LinearCmd").and_then(Value::as_array).map_or(0, |a| a.len() as u32);
    let scalars = messages
        .get("ScalarCmd")
        .and_then(Value::as_array)
        .map(|features| {
            features
                .iter()
                .map(|f| f.get("ActuatorType").and_then(Value::as_str).unwrap_or("Vibrate").to_string())
                .collect()
        })
        .unwrap_or_default();
    Some(Device { index, name, linear, scalars })
}

/// The JSON message for `command`, numbered `id`. `None` when the device has no such feature.
pub fn encode(command: &Command, id: u32, devices: &[Device]) -> Option<Value> {
    let device_of = |index: u32| devices.iter().find(|d| d.index == index);
    Some(match command {
        Command::Scan => json!([{ "StartScanning": { "Id": id } }]),
        Command::StopAll => json!([{ "StopAllDevices": { "Id": id } }]),
        Command::Linear { device, position, duration_ms } => {
            let features = device_of(*device)?.linear;
            if features == 0 {
                return None;
            }
            let vectors: Vec<Value> = (0..features)
                .map(|i| json!({ "Index": i, "Duration": duration_ms, "Position": position.clamp(0.0, 1.0) }))
                .collect();
            json!([{ "LinearCmd": { "Id": id, "DeviceIndex": device, "Vectors": vectors } }])
        }
        Command::Scalar { device, value } => {
            let kinds = &device_of(*device)?.scalars;
            if kinds.is_empty() {
                return None;
            }
            let scalars: Vec<Value> = kinds
                .iter()
                .enumerate()
                .map(|(i, kind)| json!({ "Index": i, "Scalar": value.clamp(0.0, 1.0), "ActuatorType": kind }))
                .collect();
            json!([{ "ScalarCmd": { "Id": id, "DeviceIndex": device, "Scalars": scalars } }])
        }
    })
}

/// The connection to Intiface, run by a thread of its own.
pub struct Client {
    commands: Sender<Command>,
    status: Arc<Mutex<Status>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Client {
    /// Connects to the Intiface server at `address` (`ws://127.0.0.1:12345`), introduces
    /// itself and starts scanning for devices. Only addresses on this computer are accepted:
    /// the connection does not pass the proxy, so it must not leave the machine.
    pub fn connect(address: &str) -> Result<Client, String> {
        let url = url::Url::parse(address).map_err(|_| "That is not an address.".to_string())?;
        let host = url.host_str().unwrap_or("");
        if url.scheme() != "ws" || !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
            return Err("Intiface must be on this computer: ws://127.0.0.1:port".to_string());
        }
        let port = url.port().unwrap_or(12345);
        let target = (if host == "[::1]" { "::1" } else { host }, port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addresses| addresses.next())
            .ok_or("That is not an address.")?;
        let stream = TcpStream::connect_timeout(&target, Duration::from_secs(3))
            .map_err(|_| "Intiface is not answering. Is Intiface Central running with its server started?".to_string())?;
        stream.set_nodelay(true).ok();
        let (mut socket, _) = tungstenite::client(address, stream).map_err(|e| format!("Intiface refused the connection: {e}"))?;

        socket
            .send(Message::text(json!([{ "RequestServerInfo": { "Id": 1, "ClientName": "Slate", "MessageVersion": 3 } }]).to_string()))
            .map_err(|e| e.to_string())?;
        socket.get_ref().set_read_timeout(Some(Duration::from_secs(5))).ok();
        let (server, ping_ms) = loop {
            match socket.read().map_err(|e| format!("Intiface did not answer: {e}"))? {
                Message::Text(text) => {
                    let reply: Value = serde_json::from_str(&text).unwrap_or_default();
                    let first = &reply[0];
                    if let Some(info) = first.get("ServerInfo") {
                        let name = info.get("ServerName").and_then(Value::as_str).unwrap_or("Intiface").to_string();
                        break (name, info.get("MaxPingTime").and_then(Value::as_u64).unwrap_or(0));
                    }
                    if let Some(error) = first.get("Error") {
                        return Err(format!("Intiface: {}", error.get("ErrorMessage").and_then(Value::as_str).unwrap_or("error")));
                    }
                }
                Message::Close(_) => return Err("Intiface closed the connection.".to_string()),
                _ => {}
            }
        };
        socket.get_ref().set_read_timeout(Some(Duration::from_millis(10))).ok();

        let status = Arc::new(Mutex::new(Status { connected: true, server, ..Status::default() }));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (commands, inbox) = mpsc::channel();
        {
            let (status, stop) = (status.clone(), stop.clone());
            thread::spawn(move || run(socket, inbox, status, stop, ping_ms));
        }
        let client = Client { commands, status, stop };
        client.send(Command::Scan);
        Ok(client)
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    pub fn devices(&self) -> Vec<Device> {
        lock(&self.status).devices.clone()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::StopAll);
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

fn run(
    mut socket: WebSocket<TcpStream>,
    inbox: Receiver<Command>,
    status: Arc<Mutex<Status>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    ping_ms: u64,
) {
    let mut id = 2u32;
    let mut next_id = || {
        id = id.wrapping_add(1).max(2);
        id
    };
    let list = json!([{ "RequestDeviceList": { "Id": next_id() } }]).to_string();
    let _ = socket.send(Message::text(list));
    let mut last_ping = Instant::now();
    let ended = |reason: String| {
        let mut now = lock(&status);
        now.connected = false;
        now.devices.clear();
        now.error = Some(reason);
    };
    loop {
        // Everything the app asked for, newest last. Moves superseded before they went out are
        // dropped: only the latest per device matters.
        let mut pending: Vec<Command> = Vec::new();
        loop {
            match inbox.try_recv() {
                Ok(command) => {
                    let same = |c: &Command| match (c, &command) {
                        (Command::Linear { device: a, .. }, Command::Linear { device: b, .. }) => a == b,
                        (Command::Scalar { device: a, .. }, Command::Scalar { device: b, .. }) => a == b,
                        _ => false,
                    };
                    pending.retain(|c| !same(c));
                    pending.push(command);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = socket.send(Message::text(json!([{ "StopAllDevices": { "Id": next_id() } }]).to_string()));
                    let _ = socket.close(None);
                    return;
                }
            }
        }
        let devices = lock(&status).devices.clone();
        for command in pending {
            if let Some(message) = encode(&command, next_id(), &devices) {
                if socket.send(Message::text(message.to_string())).is_err() {
                    ended("The connection to Intiface was lost.".to_string());
                    return;
                }
            }
        }
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = socket.send(Message::text(json!([{ "StopAllDevices": { "Id": next_id() } }]).to_string()));
            let _ = socket.close(None);
            return;
        }
        if ping_ms > 0 && last_ping.elapsed() >= Duration::from_millis(ping_ms / 2) {
            last_ping = Instant::now();
            let _ = socket.send(Message::text(json!([{ "Ping": { "Id": next_id() } }]).to_string()));
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let messages: Value = serde_json::from_str(&text).unwrap_or_default();
                for message in messages.as_array().into_iter().flatten() {
                    let mut now = lock(&status);
                    if let Some(list) = message.get("DeviceList") {
                        now.devices = list
                            .get("Devices")
                            .and_then(Value::as_array)
                            .map(|all| all.iter().filter_map(read_device).collect())
                            .unwrap_or_default();
                    } else if let Some(added) = message.get("DeviceAdded").and_then(read_device) {
                        now.devices.retain(|d| d.index != added.index);
                        now.devices.push(added);
                    } else if let Some(removed) = message.get("DeviceRemoved") {
                        let index = removed.get("DeviceIndex").and_then(Value::as_u64).unwrap_or(u64::MAX);
                        now.devices.retain(|d| d.index as u64 != index);
                    } else if let Some(error) = message.get("Error") {
                        now.error = error.get("ErrorMessage").and_then(Value::as_str).map(String::from);
                    }
                }
            }
            Ok(Message::Close(_)) => {
                ended("Intiface closed the connection.".to_string());
                return;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => {
                ended("The connection to Intiface was lost.".to_string());
                return;
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A stand-in for Intiface: answers the handshake, lists one stroker and one vibrator, and
    /// records every message it is sent.
    pub fn fake_intiface() -> (String, Arc<Mutex<Vec<Value>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("ws://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let log = log.clone();
                thread::spawn(move || {
                    let mut socket = tungstenite::accept(stream).unwrap();
                    while let Ok(message) = socket.read() {
                        let Message::Text(text) = message else { continue };
                        let value: Value = serde_json::from_str(&text).unwrap();
                        let first = value[0].clone();
                        lock(&log).push(first.clone());
                        let id = first.as_object().and_then(|o| o.values().next()).and_then(|v| v["Id"].as_u64()).unwrap_or(0);
                        let reply = if first.get("RequestServerInfo").is_some() {
                            json!([{ "ServerInfo": { "Id": id, "ServerName": "Fake Intiface", "MessageVersion": 3, "MaxPingTime": 0 } }])
                        } else if first.get("RequestDeviceList").is_some() {
                            json!([{ "DeviceList": { "Id": id, "Devices": [
                                { "DeviceName": "The Handy", "DeviceIndex": 0, "DeviceMessages": {
                                    "LinearCmd": [{ "StepCount": 100, "ActuatorType": "Position" }], "StopDeviceCmd": {} } }
                            ] } }])
                        } else if first.get("StartScanning").is_some() {
                            json!([{ "Ok": { "Id": id } }, { "DeviceAdded": { "Id": 0, "DeviceName": "Svakom Sam Neo 2 Pro", "DeviceIndex": 1,
                                "DeviceMessages": { "ScalarCmd": [{ "StepCount": 20, "ActuatorType": "Vibrate" }, { "StepCount": 20, "ActuatorType": "Constrict" }] } } }])
                        } else {
                            json!([{ "Ok": { "Id": id } }])
                        };
                        if socket.send(Message::text(reply.to_string())).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        (address, seen)
    }

    fn wait(mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if done() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn devices_are_listed_and_driven_the_way_they_can_be() {
        let (address, seen) = fake_intiface();
        let client = Client::connect(&address).unwrap();
        assert!(wait(|| client.devices().len() == 2), "{:?}", client.status());
        let status = client.status();
        assert_eq!(status.server, "Fake Intiface");
        let handy = status.devices.iter().find(|d| d.index == 0).unwrap();
        let neo = status.devices.iter().find(|d| d.index == 1).unwrap();
        assert!(handy.can_move() && !neo.can_move());
        assert_eq!(neo.scalars, ["Vibrate", "Constrict"]);

        client.send(Command::Linear { device: 0, position: 0.25, duration_ms: 400 });
        client.send(Command::Scalar { device: 1, value: 0.5 });
        client.send(Command::Linear { device: 1, position: 1.0, duration_ms: 100 });
        client.send(Command::StopAll);
        assert!(wait(|| lock(&seen).iter().any(|m| m.get("StopAllDevices").is_some())));
        let log = lock(&seen).clone();
        let linear = log.iter().find_map(|m| m.get("LinearCmd")).unwrap();
        assert_eq!(linear["DeviceIndex"], 0);
        assert_eq!(linear["Vectors"][0]["Position"], 0.25);
        assert_eq!(linear["Vectors"][0]["Duration"], 400);
        let scalar = log.iter().find_map(|m| m.get("ScalarCmd")).unwrap();
        assert_eq!(scalar["Scalars"].as_array().unwrap().len(), 2, "both the vibration and the suction");
        assert_eq!(log.iter().filter(|m| m.get("LinearCmd").is_some()).count(), 1, "the vibrator cannot be moved to a place");
    }

    #[test]
    fn only_this_computer_is_accepted() {
        assert!(Client::connect("ws://192.168.1.5:12345").is_err());
        assert!(Client::connect("wss://127.0.0.1:12345").is_err());
        let refused = Client::connect("ws://127.0.0.1:9").err().unwrap();
        assert!(refused.contains("Intiface is not answering"), "{refused}");
    }
}
