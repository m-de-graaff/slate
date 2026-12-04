//! The phone app: its own vault behind a passcode, the desktop it is paired with, and copies
//! of that desktop's videos kept on the phone. The commands are the `phone_*` contract of
//! `src/mobile/api.ts`.
//!
//! Built on every platform so that the desktop's checks cover it; only the Android build runs it.

pub mod commands;
mod serve;
#[cfg(all(test, desktop))]
mod e2e;

use std::collections::HashMap;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use zeroize::Zeroizing;

use crate::crypto::{KdfParams, Key, KEY_LEN};
use crate::media::MediaStore;
use crate::session::Session;
use crate::vault::{Vault, VaultError};
use slate_core::copies::{self, Copy, PhoneVideo};
use slate_core::sync::client::{self, Client, Credentials};
use slate_core::sync::protocol::{Answer, Info, Reply, Request, MAX_READ};
use slate_core::videos::Video;
use slate_core::playlists::Playlist;

/// How the phone names itself to the desktop, in the desktop's list of phones.
const DEVICE_NAME: &str = "Phone";
const DESKTOP_KEY: &str = "phone.desktop";
const LOCK_AFTER_KEY: &str = "phone.lock_after_secs";
const DEFAULT_LOCK_AFTER_SECS: u64 = 300;

pub type PhoneResult<T> = Result<T, String>;

fn fail(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The desktop this phone is paired with, as the interface sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Desktop {
    pub profile: String,
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    pub vault: &'static str,
    pub desktop: Option<Desktop>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhoneSettings {
    pub lock_after_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Library {
    pub reachable: bool,
    pub videos: Vec<PhoneVideo>,
}

#[derive(Clone, Serialize)]
struct CopyProgress {
    id: i64,
    progress: f64,
}

/// What pairing left in the phone's vault: where the desktop is and how to come back.
#[derive(Serialize, Deserialize)]
struct Paired {
    address: String,
    profile: String,
    device_id: String,
    device_key: String,
}

impl Paired {
    fn desktop(&self) -> Desktop {
        Desktop { profile: self.profile.clone(), address: self.address.clone() }
    }

    fn credentials(&self) -> Option<(SocketAddr, Credentials)> {
        let addr = self.address.parse().ok()?;
        let device_id: [u8; 16] = hex::decode(&self.device_id).ok()?.try_into().ok()?;
        let bytes = Zeroizing::new(hex::decode(&self.device_key).ok()?);
        if bytes.len() != KEY_LEN {
            return None;
        }
        let mut device_key: Key = Zeroizing::new([0u8; KEY_LEN]);
        device_key.copy_from_slice(&bytes);
        Some((addr, Credentials { device_id, device_key }))
    }
}

pub struct Phone {
    vault: Vault,
    session: Mutex<Option<Session>>,
    /// The open connection to the desktop, for listing and streaming.
    desktop: Mutex<Option<Client>>,
    /// What the desktop said about each video it streams: its type, length and fragments.
    infos: Mutex<HashMap<i64, Info>>,
}

fn guard<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn locked() -> String {
    "The phone is locked.".into()
}

impl Phone {
    pub fn new(root: PathBuf, kdf: KdfParams) -> Self {
        Self {
            vault: Vault::new(root, kdf),
            session: Mutex::new(None),
            desktop: Mutex::new(None),
            infos: Mutex::new(HashMap::new()),
        }
    }

    fn with_session<T>(&self, f: impl FnOnce(&Session) -> PhoneResult<T>) -> PhoneResult<T> {
        let session = guard(&self.session);
        f(session.as_ref().ok_or_else(locked)?)
    }

    fn paired(&self) -> PhoneResult<Option<Paired>> {
        self.with_session(|session| {
            let text = slate_core::db::get_meta(session.db(), DESKTOP_KEY).map_err(fail)?;
            Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
        })
    }

    /// The desktop's credentials and the id copies from it are kept under.
    fn credentials(&self) -> PhoneResult<(SocketAddr, Credentials, String)> {
        let paired = self.paired()?.ok_or("No desktop is paired.")?;
        let (addr, credentials) = paired.credentials().ok_or("The pairing is damaged. Forget the desktop and pair again.")?;
        Ok((addr, credentials, paired.device_id))
    }

    fn origin(&self) -> PhoneResult<Option<String>> {
        Ok(self.paired()?.map(|p| p.device_id))
    }

    pub fn status(&self) -> PhoneResult<Status> {
        let open = guard(&self.session).is_some();
        if open {
            return Ok(Status { vault: "open", desktop: self.paired()?.map(|p| p.desktop()) });
        }
        let none = self.vault.profiles().map_err(fail)?.is_empty();
        Ok(Status { vault: if none { "none" } else { "locked" }, desktop: None })
    }

    fn open(&self, unlocked: crate::vault::Unlocked) -> PhoneResult<()> {
        let session = Session::open(unlocked).map_err(fail)?;
        copies::init(session.db()).map_err(fail)?;
        self.close();
        *guard(&self.session) = Some(session);
        Ok(())
    }

    pub fn create(&self, passcode: &str) -> PhoneResult<()> {
        if !self.vault.profiles().map_err(fail)?.is_empty() {
            return Err("This phone already has a passcode.".into());
        }
        let unlocked = self.vault.create_profile(passcode).map_err(|e| match e {
            VaultError::PasscodeTooShort => format!("Use at least {} characters.", crate::vault::MIN_PASSCODE_LEN),
            other => fail(other),
        })?;
        self.open(unlocked)
    }

    pub fn unlock(&self, passcode: &str) -> PhoneResult<bool> {
        match self.vault.unlock(passcode) {
            Ok(unlocked) => self.open(unlocked).map(|()| true),
            Err(VaultError::WrongPasscode) => Ok(false),
            Err(e) => Err(fail(e)),
        }
    }

    /// Closes the vault: the database, the keys and the desktop's connection go.
    pub fn close(&self) {
        *guard(&self.desktop) = None;
        guard(&self.infos).clear();
        *guard(&self.session) = None;
    }

    pub fn pair(&self, code: &str) -> PhoneResult<Desktop> {
        let (addr, key) = client::parse_pairing(code.trim()).ok_or("That is not a Slate pairing code.")?;
        let (connection, credentials) =
            Client::pair(addr, &key, DEVICE_NAME).map_err(|e| format!("Could not pair with the desktop: {e}"))?;
        let paired = Paired {
            address: addr.to_string(),
            profile: connection.profile.clone(),
            device_id: hex::encode(credentials.device_id),
            device_key: hex::encode(&credentials.device_key[..]),
        };
        let text = Zeroizing::new(serde_json::to_string(&paired).map_err(fail)?);
        self.with_session(|session| slate_core::db::set_meta(session.db(), DESKTOP_KEY, &text).map_err(fail))?;
        guard(&self.infos).clear();
        *guard(&self.desktop) = Some(connection);
        Ok(paired.desktop())
    }

    /// Forgets the desktop. Copies kept from it stay, and play, until they are deleted.
    pub fn forget(&self) -> PhoneResult<()> {
        self.with_session(|session| {
            session.db().execute("DELETE FROM meta WHERE key = ?1", [DESKTOP_KEY]).map_err(fail)?;
            Ok(())
        })?;
        *guard(&self.desktop) = None;
        guard(&self.infos).clear();
        Ok(())
    }

    /// Runs `f` on the desktop's connection, connecting first if there is none. A connection
    /// that has gone stale is dropped and made again, once.
    pub(crate) fn ask<T>(&self, mut f: impl FnMut(&mut Client) -> io::Result<T>) -> PhoneResult<T> {
        let (addr, credentials, _) = self.credentials()?;
        let mut desktop = guard(&self.desktop);
        if let Some(client) = desktop.as_mut() {
            match f(client) {
                Ok(value) => return Ok(value),
                Err(_) => *desktop = None,
            }
        }
        let mut client = Client::connect(addr, &credentials, DEVICE_NAME).map_err(|e| format!("The desktop is not reachable: {e}"))?;
        let value = f(&mut client).map_err(fail)?;
        *desktop = Some(client);
        Ok(value)
    }

    fn desktop_videos(&self) -> PhoneResult<Vec<Video>> {
        self.ask(|client| match client.request(&Request::Videos)? {
            Answer::Reply(Reply::Videos { videos }) => Ok(videos),
            other => Err(unexpected(other)),
        })
    }

    fn copies(&self) -> PhoneResult<Vec<Copy>> {
        let Some(origin) = self.origin()? else { return Ok(Vec::new()) };
        self.with_session(|session| copies::list(session.db(), &origin).map_err(fail))
    }

    pub fn videos(&self) -> PhoneResult<Library> {
        let copies = self.copies()?;
        let desktop = self.desktop_videos().ok();
        Ok(Library { reachable: desktop.is_some(), videos: copies::merge(desktop.as_deref(), &copies) })
    }

    pub fn playlists(&self) -> PhoneResult<Vec<Playlist>> {
        self.ask(|client| match client.request(&Request::Playlists)? {
            Answer::Reply(Reply::Playlists { playlists }) => Ok(playlists),
            other => Err(unexpected(other)),
        })
    }

    pub(crate) fn info(&self, id: i64) -> PhoneResult<Info> {
        if let Some(info) = guard(&self.infos).get(&id) {
            return Ok(info.clone());
        }
        let info = self.ask(|client| client.info(id))?;
        guard(&self.infos).insert(id, info.clone());
        Ok(info)
    }

    /// The copy of video `id` on the phone and the store it is in, if there is one. Without
    /// one, the video plays from the desktop.
    pub(crate) fn kept(&self, id: i64) -> PhoneResult<Option<(MediaStore, Copy)>> {
        let origin = self.origin()?;
        self.with_session(|session| {
            let found = match origin {
                Some(origin) => copies::get(session.db(), &origin, id).map_err(fail)?,
                None => None,
            };
            Ok(found.map(|copy| (session.media().clone(), copy)))
        })
    }

    /// Copies video `id` from the desktop into the phone's encrypted store, on a connection
    /// of its own so that playing goes on meanwhile. Tells `progress` how far it has got.
    pub fn keep(&self, id: i64, progress: impl Fn(f64)) -> PhoneResult<()> {
        let (addr, credentials, origin) = self.credentials()?;
        let mut client = Client::connect(addr, &credentials, DEVICE_NAME).map_err(|e| format!("The desktop is not reachable: {e}"))?;
        let video = match client.request(&Request::Videos).map_err(fail)? {
            Answer::Reply(Reply::Videos { videos }) => videos.into_iter().find(|v| v.id == id).ok_or("The desktop no longer has this video.")?,
            other => return Err(fail(unexpected(other))),
        };
        let info = client.info(id).map_err(fail)?;
        let store = self.with_session(|session| Ok(session.media().clone()))?;
        progress(0.0);
        let mut reader = Download { client: &mut client, id, offset: 0, len: info.len, buffer: Vec::new(), at: 0, progress: &progress };
        let blob = store.put(&mut reader).map_err(fail)?;
        let thumb = match client.request(&Request::Poster { id }) {
            Ok(Answer::Bytes(jpeg)) if !jpeg.is_empty() => store.put(jpeg.as_slice()).ok(),
            _ => None,
        };
        let copy = Copy {
            id,
            origin,
            blob: blob.clone(),
            thumb: thumb.clone(),
            title: video.title,
            duration_ms: video.duration_ms,
            width: video.width,
            height: video.height,
            bytes: info.len,
            mime: info.mime,
        };
        let kept = self.with_session(|session| copies::put(session.db(), &copy, now()).map_err(fail));
        let old = match kept {
            Ok(old) => old,
            Err(e) => {
                for made in std::iter::once(blob).chain(thumb) {
                    let _ = store.delete(&made);
                }
                return Err(e);
            }
        };
        for gone in old {
            let _ = store.delete(&gone);
        }
        progress(1.0);
        Ok(())
    }

    pub fn drop_copy(&self, id: i64) -> PhoneResult<()> {
        let Some(origin) = self.origin()? else { return Ok(()) };
        self.with_session(|session| {
            for blob in copies::remove(session.db(), &origin, id).map_err(fail)? {
                let _ = session.media().delete(&blob);
            }
            Ok(())
        })
    }

    pub fn delete_copies(&self) -> PhoneResult<usize> {
        self.with_session(|session| {
            let (count, blobs) = copies::remove_all(session.db()).map_err(fail)?;
            for blob in blobs {
                let _ = session.media().delete(&blob);
            }
            Ok(count)
        })
    }

    pub fn settings(&self) -> PhoneResult<PhoneSettings> {
        self.with_session(|session| {
            let stored = slate_core::db::get_meta(session.db(), LOCK_AFTER_KEY).map_err(fail)?;
            let lock_after_secs = stored.and_then(|text| text.parse().ok()).unwrap_or(DEFAULT_LOCK_AFTER_SECS);
            Ok(PhoneSettings { lock_after_secs })
        })
    }

    pub fn set_settings(&self, settings: PhoneSettings) -> PhoneResult<PhoneSettings> {
        let lock_after_secs = settings.lock_after_secs.clamp(30, 24 * 60 * 60);
        self.with_session(|session| {
            slate_core::db::set_meta(session.db(), LOCK_AFTER_KEY, &lock_after_secs.to_string()).map_err(fail)
        })?;
        Ok(PhoneSettings { lock_after_secs })
    }

    pub fn change_passcode(&self, old: &str, next: &str) -> PhoneResult<bool> {
        let id = self.with_session(|session| Ok(session.id().to_string()))?;
        match self.vault.change_passcode(&id, old, next) {
            Ok(()) => Ok(true),
            Err(VaultError::WrongPasscode) => Ok(false),
            Err(VaultError::PasscodeTooShort) => Err(format!("Use at least {} characters.", crate::vault::MIN_PASSCODE_LEN)),
            Err(e) => Err(fail(e)),
        }
    }
}

fn unexpected(answer: Answer) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("unexpected answer: {answer:?}"))
}

/// A video read from the desktop one `Read` at a time, as a stream for the media store.
struct Download<'a, P: Fn(f64)> {
    client: &'a mut Client,
    id: i64,
    offset: u64,
    len: u64,
    buffer: Vec<u8>,
    at: usize,
    progress: &'a P,
}

impl<P: Fn(f64)> Read for Download<'_, P> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at == self.buffer.len() {
            if self.offset >= self.len {
                return Ok(0);
            }
            let want = (self.len - self.offset).min(MAX_READ);
            self.buffer = self.client.read(self.id, self.offset, want)?;
            self.at = 0;
            if self.buffer.is_empty() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the desktop sent nothing"));
            }
            self.offset += self.buffer.len() as u64;
            // Never 1 here: 1 means the copy is kept, which only `keep` says.
            (self.progress)((self.offset as f64 / self.len.max(1) as f64).min(0.99));
        }
        let n = out.len().min(self.buffer.len() - self.at);
        out[..n].copy_from_slice(&self.buffer[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

fn emit_progress(app: &AppHandle, id: i64, progress: f64) {
    let _ = app.emit("phone-copy", CopyProgress { id, progress });
}

/// The phone app's entry.
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    builder
        // The phone's copies, and the desktop's videos streamed through the paired channel.
        .register_asynchronous_uri_scheme_protocol("media", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            let range = request.headers().get("range").and_then(|value| value.to_str().ok()).map(String::from);
            std::thread::spawn(move || responder.respond(serve::respond(&app.state::<Phone>(), &path, range.as_deref())));
        })
        .setup(|app| {
            let root = app.path().app_local_data_dir()?;
            app.manage(Phone::new(root, KdfParams::PRODUCTION));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::phone_status,
            commands::phone_create,
            commands::phone_unlock,
            commands::phone_lock,
            commands::phone_pair,
            commands::phone_forget,
            commands::phone_videos,
            commands::phone_playlists,
            commands::phone_keep,
            commands::phone_drop,
            commands::phone_copies_delete,
            commands::phone_settings,
            commands::phone_set_settings,
            commands::phone_change_passcode,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Slate");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone() -> (tempfile::TempDir, Phone) {
        let dir = tempfile::tempdir().unwrap();
        let phone = Phone::new(dir.path().to_path_buf(), KdfParams::TEST);
        (dir, phone)
    }

    #[test]
    fn a_passcode_is_made_once_then_opens_and_locks_the_vault() {
        let (_dir, phone) = phone();
        assert_eq!(phone.status().unwrap(), Status { vault: "none", desktop: None });
        assert!(phone.create("12").is_err());
        phone.create("1234").unwrap();
        assert_eq!(phone.status().unwrap().vault, "open");
        assert!(phone.create("5678").is_err());
        phone.close();
        assert_eq!(phone.status().unwrap().vault, "locked");
        assert!(phone.settings().is_err());
        assert!(!phone.unlock("9999").unwrap());
        assert!(phone.unlock("1234").unwrap());
        assert_eq!(phone.settings().unwrap().lock_after_secs, DEFAULT_LOCK_AFTER_SECS);
        assert_eq!(phone.set_settings(PhoneSettings { lock_after_secs: 60 }).unwrap().lock_after_secs, 60);
        assert!(!phone.change_passcode("0000", "4321").unwrap());
        assert!(phone.change_passcode("1234", "4321").unwrap());
        phone.close();
        assert!(!phone.unlock("1234").unwrap());
        assert!(phone.unlock("4321").unwrap());
        assert_eq!(phone.settings().unwrap().lock_after_secs, 60);
    }

    #[test]
    fn unpaired_the_library_is_empty_and_pairing_needs_a_real_code() {
        let (_dir, phone) = phone();
        phone.create("1234").unwrap();
        assert_eq!(phone.videos().unwrap(), Library { reachable: false, videos: Vec::new() });
        assert!(phone.pair("hello").is_err());
        assert!(phone.keep(1, |_| {}).is_err());
        assert_eq!(phone.delete_copies().unwrap(), 0);
        phone.forget().unwrap();
        assert_eq!(phone.status().unwrap().desktop, None);
    }
}
