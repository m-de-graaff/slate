//! The desktop's side: listens on the local network while the user has phone access on, and
//! answers paired phones from the open profile.

use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::crypto::Key;
use crate::sync::channel::{self, Mode};
use crate::sync::protocol::{bytes_frame, json_frame, Info, Reply, Request, MAX_READ};

/// How long a pairing code works.
pub const PAIRING_LIFETIME: Duration = Duration::from_secs(120);
/// Phones connected at the same time.
const MAX_CONNECTIONS: usize = 4;
/// A connection that says nothing for this long is closed.
const IDLE: Duration = Duration::from_secs(120);

/// Where the answers come from. The app's open profile; a fake one in tests.
pub trait Source: Send + Sync + 'static {
    fn profile_name(&self) -> Result<String, &'static str>;
    fn videos(&self) -> Result<Reply, &'static str>;
    fn playlists(&self) -> Result<Reply, &'static str>;
    fn bookmarks(&self) -> Result<Reply, &'static str>;
    fn info(&self, id: i64) -> Result<Info, &'static str>;
    fn read(&self, id: i64, offset: u64, len: u64) -> Result<Vec<u8>, &'static str>;
    fn poster(&self, id: i64) -> Result<Vec<u8>, &'static str>;
    /// Records a newly paired phone; returns its id and key.
    fn add_device(&self, name: &str) -> Result<([u8; 16], Key), &'static str>;
    fn device_key(&self, id: &[u8; 16]) -> Option<Key>;
    fn device_seen(&self, id: &[u8; 16]);
}

struct Shared<S: Source> {
    source: S,
    stop: AtomicBool,
    pairing: Mutex<Option<(Key, Instant)>>,
    connections: AtomicUsize,
}

pub struct Server<S: Source> {
    shared: Arc<Shared<S>>,
    addr: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl<S: Source> Server<S> {
    /// Starts listening on `bind`.
    pub fn start(bind: SocketAddr, source: S) -> io::Result<Self> {
        let listener = TcpListener::bind(bind)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared { source, stop: AtomicBool::new(false), pairing: Mutex::new(None), connections: AtomicUsize::new(0) });
        let theirs = shared.clone();
        let thread = thread::spawn(move || listen(listener, theirs));
        Ok(Self { shared, addr, thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Makes a new one-time pairing key, replacing any earlier one.
    pub fn new_pairing(&self) -> Key {
        let key = crate::crypto::random_key();
        *lock(&self.shared.pairing) = Some((key.clone(), Instant::now()));
        key
    }

    /// Seconds the current pairing key still works, or `None`.
    pub fn pairing_left(&self) -> Option<u64> {
        let pairing = lock(&self.shared.pairing);
        let (_, made) = pairing.as_ref()?;
        PAIRING_LIFETIME.checked_sub(made.elapsed()).map(|left| left.as_secs())
    }

    pub fn source(&self) -> &S {
        &self.shared.source
    }

    /// Stops listening and closes every connection.
    pub fn stop(mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.shared.connections.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn listen<S: Source>(listener: TcpListener, shared: Arc<Shared<S>>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if shared.connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue;
                }
                shared.connections.fetch_add(1, Ordering::SeqCst);
                let theirs = shared.clone();
                thread::spawn(move || {
                    let _ = serve(stream, &theirs);
                    theirs.connections.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(50)),
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn serve<S: Source>(stream: TcpStream, shared: &Shared<S>) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    // Short while the handshake runs; the stop flag is checked between requests.
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let source = &shared.source;
    let (mut channel, mode) = channel::accept(stream.try_clone()?, |mode| match mode {
        // A pairing key works once, and only while fresh.
        Mode::Pair => lock(&shared.pairing)
            .take()
            .filter(|(_, made)| made.elapsed() < PAIRING_LIFETIME)
            .map(|(key, _)| key),
        Mode::Device(id) => source.device_key(&id),
    })?;
    let mut idle_since = Instant::now();
    let mut greeted = false;
    loop {
        if shared.stop.load(Ordering::SeqCst) || idle_since.elapsed() > IDLE {
            return Ok(());
        }
        let frame = match channel.recv() {
            Ok(frame) => frame,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
            Err(e) => return Err(e),
        };
        idle_since = Instant::now();
        let Ok(request) = serde_json::from_slice::<Request>(&frame) else {
            channel.send(&json_frame(&Reply::Error { code: "bad_request".into() }))?;
            continue;
        };
        let answer = match (&request, greeted) {
            (Request::Hello { name }, false) => {
                greeted = true;
                hello(source, mode, name).map(|reply| json_frame(&reply))
            }
            (_, false) | (Request::Hello { .. }, true) => Err("bad_request"),
            (Request::Videos, true) => source.videos().map(|reply| json_frame(&reply)),
            (Request::Playlists, true) => source.playlists().map(|reply| json_frame(&reply)),
            (Request::Bookmarks, true) => source.bookmarks().map(|reply| json_frame(&reply)),
            (Request::Info { id }, true) => source.info(*id).map(|info| json_frame(&Reply::Info { info })),
            (Request::Read { id, offset, len }, true) => source.read(*id, *offset, (*len).min(MAX_READ)).map(|bytes| bytes_frame(&bytes)),
            (Request::Poster { id }, true) => source.poster(*id).map(|bytes| bytes_frame(&bytes)),
        };
        match answer {
            Ok(frame) => channel.send(&frame)?,
            Err(code) => {
                channel.send(&json_frame(&Reply::Error { code: code.into() }))?;
                if !greeted {
                    return Ok(());
                }
            }
        }
    }
}

fn hello<S: Source>(source: &S, mode: Mode, name: &str) -> Result<Reply, &'static str> {
    let profile = source.profile_name()?;
    match mode {
        Mode::Pair => {
            let name: String = name.trim().chars().take(60).collect();
            let (id, key) = source.add_device(if name.is_empty() { "Phone" } else { &name })?;
            Ok(Reply::Paired { device_id: hex::encode(id), device_key: hex::encode(&key[..]), profile })
        }
        Mode::Device(id) => {
            source.device_seen(&id);
            Ok(Reply::Welcome { profile })
        }
    }
}
