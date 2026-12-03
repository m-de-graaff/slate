//! Phone access: a paired phone on the same network can list, stream and copy the open
//! profile's videos, playlists and bookmarks. Off unless the user switches it on, and only
//! while that profile stays open. See `docs/plans/2026-12-03-phone-sync.md`.

pub mod channel;
pub mod client;
pub mod devices;
pub mod protocol;
pub mod server;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::browser::{self, places, unix_now, Browser};
use crate::capture::library;
use crate::crypto::Key;
use crate::error::AppError;
use crate::library::playlists;
use crate::state::AppState;
use protocol::{Info, Reply, MAX_READ};
use server::{Server, Source};

/// The open profile as the phone sees it. Answers only while the session that switched phone
/// access on is still open.
pub struct AppSource {
    app: AppHandle,
    generation: u64,
}

impl AppSource {
    fn with<T>(&self, f: impl FnOnce(&crate::session::Session) -> Result<T, AppError>) -> Result<T, &'static str> {
        browser::with_session_of(&self.app, self.generation, f).map_err(|e| match e {
            AppError::Locked => "locked",
            _ => "not_found",
        })
    }
}

impl Source for AppSource {
    fn profile_name(&self) -> Result<String, &'static str> {
        self.with(|session| Ok(session.info()?.name))
    }

    fn videos(&self) -> Result<Reply, &'static str> {
        self.with(|session| Ok(Reply::Videos { videos: library::list(session.db())? }))
    }

    fn playlists(&self) -> Result<Reply, &'static str> {
        self.with(|session| Ok(Reply::Playlists { playlists: playlists::list(session.db())? }))
    }

    fn bookmarks(&self) -> Result<Reply, &'static str> {
        self.with(|session| Ok(Reply::Bookmarks { bookmarks: places::bookmarks(session.db())? }))
    }

    fn info(&self, id: i64) -> Result<Info, &'static str> {
        let (store, stored) = self.with(|session| Ok((session.media().clone(), library::stored(session.db(), id)?)))?;
        let stored = stored.ok_or("not_found")?;
        let len = store.len(&stored.blob).map_err(|_| "not_found")?;
        Ok(Info { mime: stored.mime, len, index: stored.index })
    }

    fn read(&self, id: i64, offset: u64, len: u64) -> Result<Vec<u8>, &'static str> {
        let (store, stored) = self.with(|session| Ok((session.media().clone(), library::stored(session.db(), id)?)))?;
        let stored = stored.ok_or("not_found")?;
        // Out of the session lock: reading 4 MiB must not hold up the app.
        store.read_range(&stored.blob, offset, len.min(MAX_READ) as usize).map_err(|_| "not_found")
    }

    fn poster(&self, id: i64) -> Result<Vec<u8>, &'static str> {
        let (store, stored) = self.with(|session| Ok((session.media().clone(), library::stored(session.db(), id)?)))?;
        let thumb = stored.and_then(|stored| stored.thumb).ok_or("not_found")?;
        let len = store.len(&thumb).map_err(|_| "not_found")?;
        store.read_range(&thumb, 0, len as usize).map_err(|_| "not_found")
    }

    fn add_device(&self, name: &str) -> Result<([u8; 16], Key), &'static str> {
        let added = self.with(|session| Ok(devices::add(session.db(), name, unix_now())?));
        let _ = tauri::Emitter::emit(&self.app, "devices-changed", ());
        added
    }

    fn device_key(&self, id: &[u8; 16]) -> Option<Key> {
        self.with(|session| Ok(devices::key(session.db(), id)?)).ok().flatten()
    }

    fn device_seen(&self, id: &[u8; 16]) {
        let _ = self.with(|session| Ok(devices::seen(session.db(), id, unix_now())?));
        let _ = tauri::Emitter::emit(&self.app, "devices-changed", ());
    }
}

/// The address this PC has on the local network: the one it would use to reach the internet.
/// A UDP socket's `connect` only picks a route; nothing is sent.
fn lan_ip() -> IpAddr {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect("192.0.2.1:9")?;
            socket.local_addr()
        })
        .map(|addr| addr.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

/// An SVG of `text` as a QR code, dark on light so that every phone camera reads it.
pub fn qr_svg(text: &str) -> Option<String> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color>()
            .min_dimensions(220, 220)
            .dark_color(qrcode::render::svg::Color("#0a0a0b"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build(),
    )
}

#[derive(Default)]
pub struct Sharing {
    server: Mutex<Option<Server<AppSource>>>,
    /// The QR text of the current pairing, while it works.
    pairing: Mutex<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SharingStatus {
    pub on: bool,
    pub address: Option<String>,
    /// The pairing QR code as SVG, while a pairing is open.
    pub qr: Option<String>,
    pub pairing_left: Option<u64>,
    pub devices: Vec<devices::Device>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Sharing {
    pub fn status(&self, state: &AppState) -> SharingStatus {
        let server = lock(&self.server);
        let left = server.as_ref().and_then(|server| server.pairing_left());
        let mut pairing = lock(&self.pairing);
        if left.is_none() {
            *pairing = None;
        }
        SharingStatus {
            on: server.is_some(),
            address: server.as_ref().map(|server| SocketAddr::new(lan_ip(), server.port()).to_string()),
            qr: pairing.as_deref().and_then(qr_svg),
            pairing_left: left,
            devices: state.with_session(|session| Ok(devices::list(session.db())?)).unwrap_or_default(),
        }
    }

    /// Switches phone access off. Called on every lock.
    pub fn stop(&self) {
        let server = lock(&self.server).take();
        *lock(&self.pairing) = None;
        if let Some(server) = server {
            server.stop();
        }
    }

    /// The port phone access is listening on, if it is on.
    /// The current pairing's QR text, for the self-test to pair with.
    #[cfg(debug_assertions)]
    pub fn pairing_text(&self) -> Option<String> {
        lock(&self.pairing).clone()
    }

    pub fn port(&self) -> Option<u16> {
        lock(&self.server).as_ref().map(|server| server.port())
    }
}

/// Port the profile listened on last time, so that a paired phone finds it again.
const PORT_KEY: &str = "phone_port";

#[tauri::command]
pub fn sharing_status(state: State<'_, AppState>, sharing: State<'_, Sharing>) -> SharingStatus {
    sharing.status(&state)
}

/// Switches phone access on for the open profile. Not for an ephemeral session.
#[tauri::command(async)]
pub fn sharing_start(app: AppHandle, state: State<'_, AppState>, sharing: State<'_, Sharing>) -> Result<SharingStatus, AppError> {
    let saved_port = state.with_session(|session| {
        if session.is_ephemeral() {
            return Err(AppError::Ephemeral);
        }
        Ok(crate::db::get_meta(session.db(), PORT_KEY)?.and_then(|port| port.parse::<u16>().ok()))
    })?;
    if sharing.port().is_none() {
        let source = AppSource { app: app.clone(), generation: app.state::<Browser>().generation() };
        let any = |port: u16| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
        let server = match saved_port.map(|port| Server::start(any(port), AppSource { app: app.clone(), generation: source.generation })) {
            Some(Ok(server)) => server,
            _ => Server::start(any(0), source)?,
        };
        let port = server.port();
        let _ = state.with_session(|session| Ok(crate::db::set_meta(session.db(), PORT_KEY, &port.to_string())?));
        *lock(&sharing.server) = Some(server);
    }
    Ok(sharing.status(&state))
}

#[tauri::command]
pub fn sharing_stop(state: State<'_, AppState>, sharing: State<'_, Sharing>) -> SharingStatus {
    sharing.stop();
    sharing.status(&state)
}

/// Opens a two-minute window in which one phone can pair by scanning the QR code.
#[tauri::command]
pub fn sharing_pair(state: State<'_, AppState>, sharing: State<'_, Sharing>) -> Result<SharingStatus, AppError> {
    {
        let server = lock(&sharing.server);
        let server = server.as_ref().ok_or(AppError::Locked)?;
        let key = server.new_pairing();
        let addr = SocketAddr::new(lan_ip(), server.port());
        *lock(&sharing.pairing) = Some(client::pairing_text(addr, &key));
    }
    Ok(sharing.status(&state))
}

#[tauri::command]
pub fn devices_remove(state: State<'_, AppState>, sharing: State<'_, Sharing>, id: String) -> Result<SharingStatus, AppError> {
    state.with_session(|session| Ok(devices::remove(session.db(), &id)?))?;
    Ok(sharing.status(&state))
}

#[cfg(test)]
mod tests {
    use super::client::{parse_pairing, pairing_text, Client};
    use super::protocol::{Answer, Request};
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// A profile in memory.
    #[derive(Default)]
    struct Fake {
        devices: Mutex<HashMap<[u8; 16], Key>>,
        locked: std::sync::atomic::AtomicBool,
    }

    const VIDEO: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    impl Source for Arc<Fake> {
        fn profile_name(&self) -> Result<String, &'static str> {
            if self.locked.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("locked");
            }
            Ok("Quiet Harbor".into())
        }
        fn videos(&self) -> Result<Reply, &'static str> {
            self.profile_name().map(|_| Reply::Videos { videos: Vec::new() })
        }
        fn playlists(&self) -> Result<Reply, &'static str> {
            Ok(Reply::Playlists { playlists: Vec::new() })
        }
        fn bookmarks(&self) -> Result<Reply, &'static str> {
            Ok(Reply::Bookmarks { bookmarks: vec![places::Bookmark { url: "https://a.example/".into(), title: "A".into() }] })
        }
        fn info(&self, id: i64) -> Result<Info, &'static str> {
            (id == 1).then(|| Info { mime: "video/mp4".into(), len: VIDEO.len() as u64, index: Default::default() }).ok_or("not_found")
        }
        fn read(&self, id: i64, offset: u64, len: u64) -> Result<Vec<u8>, &'static str> {
            self.profile_name()?;
            if id != 1 {
                return Err("not_found");
            }
            let start = (offset as usize).min(VIDEO.len());
            let end = (start + len as usize).min(VIDEO.len());
            Ok(VIDEO[start..end].to_vec())
        }
        fn poster(&self, _id: i64) -> Result<Vec<u8>, &'static str> {
            Err("not_found")
        }
        fn add_device(&self, _name: &str) -> Result<([u8; 16], Key), &'static str> {
            let id = crate::crypto::random_bytes::<16>();
            let key = crate::crypto::random_key();
            lock(&self.devices).insert(id, key.clone());
            Ok((id, key))
        }
        fn device_key(&self, id: &[u8; 16]) -> Option<Key> {
            lock(&self.devices).get(id).cloned()
        }
        fn device_seen(&self, _id: &[u8; 16]) {}
    }

    fn start() -> (Server<Arc<Fake>>, Arc<Fake>, SocketAddr) {
        let fake = Arc::new(Fake::default());
        let server = Server::start("127.0.0.1:0".parse().unwrap(), fake.clone()).unwrap();
        let addr: SocketAddr = format!("127.0.0.1:{}", server.port()).parse().unwrap();
        (server, fake, addr)
    }

    #[test]
    fn the_qr_text_carries_the_address_and_key() {
        let key = crate::crypto::random_key();
        let addr: SocketAddr = "192.168.1.20:41234".parse().unwrap();
        let text = pairing_text(addr, &key);
        let (back_addr, back_key) = parse_pairing(&text).unwrap();
        assert_eq!((back_addr, &back_key[..]), (addr, &key[..]));
        assert!(parse_pairing("slate-pair:1?h=1.2.3.4:5&k=00").is_none());
        assert!(parse_pairing("https://example.com/").is_none());
        assert!(qr_svg(&text).unwrap().starts_with("<?xml"));
    }

    #[test]
    fn a_phone_pairs_once_comes_back_and_streams_a_video() {
        let (server, _fake, addr) = start();
        let key = server.new_pairing();
        let (mut phone, credentials) = Client::pair(addr, &key, "Pixel").unwrap();
        assert_eq!(phone.profile, "Quiet Harbor");
        assert_eq!(phone.read(1, 10, 5).unwrap(), b"abcde");
        // The pairing key worked once.
        assert!(Client::pair(addr, &key, "Second").is_err());
        assert_eq!(server.pairing_left(), None);
        drop(phone);
        let mut again = Client::connect(addr, &credentials, "Pixel").unwrap();
        assert_eq!(again.info(1).unwrap().len, VIDEO.len() as u64);
        let mut whole = Vec::new();
        while (whole.len() as u64) < VIDEO.len() as u64 {
            let piece = again.read(1, whole.len() as u64, 7).unwrap();
            assert!(!piece.is_empty());
            whole.extend(piece);
        }
        assert_eq!(whole, VIDEO);
        assert!(matches!(again.request(&Request::Bookmarks).unwrap(), Answer::Reply(Reply::Bookmarks { .. })));
        assert!(matches!(again.request(&Request::Read { id: 7, offset: 0, len: 1 }).unwrap(), Answer::Reply(Reply::Error { code }) if code == "not_found"));
        server.stop();
    }

    #[test]
    fn strangers_and_stale_codes_are_turned_away() {
        let (server, _fake, addr) = start();
        // No pairing open.
        assert!(Client::pair(addr, &crate::crypto::random_key(), "x").is_err());
        // A pairing open, but the wrong key.
        let _key = server.new_pairing();
        assert!(Client::pair(addr, &crate::crypto::random_key(), "x").is_err());
        // A device the desktop does not know.
        let unknown = client::Credentials { device_id: [5; 16], device_key: crate::crypto::random_key() };
        assert!(Client::connect(addr, &unknown, "x").is_err());
        server.stop();
    }

    #[test]
    fn nothing_is_answered_before_hello_or_after_the_profile_locks() {
        let (server, fake, addr) = start();
        let key = server.new_pairing();
        let (mut phone, _) = Client::pair(addr, &key, "Pixel").unwrap();
        fake.locked.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(phone.request(&Request::Read { id: 1, offset: 0, len: 4 }).unwrap(), Answer::Reply(Reply::Error { code }) if code == "locked"));
        assert!(matches!(phone.request(&Request::Hello { name: "again".into() }).unwrap(), Answer::Reply(Reply::Error { .. })));
        server.stop();
        // Stopping closed the connection.
        assert!(phone.request(&Request::Videos).is_err());
    }
}
