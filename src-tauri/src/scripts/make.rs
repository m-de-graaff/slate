//! Making a script for a library video on this computer. The video stays encrypted on disk:
//! a server on the loopback address, at a random path, hands ffmpeg the decrypted bytes it asks
//! for, and ffmpeg hands back small grey frames for `slate_core::motion`.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use slate_core::media::MediaStore;
use slate_core::motion::{self, Motion, Region, Tuning, FPS, SIZE};
use slate_core::{scripts, videos};
use tauri::{AppHandle, Manager};

use crate::state::AppState;

/// The name a made script is attached under.
pub const MADE_NAME: &str = "Made by Slate";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MakeStatus {
    pub video: i64,
    /// "running", "done" or "failed".
    pub state: &'static str,
    /// From 0 to 1 while running.
    pub progress: f32,
    /// Why it failed, in words for the user.
    pub error: Option<String>,
    /// Actions in the script made.
    pub actions: usize,
}

/// A made script shaped with some tuning, for the player to draw before keeping it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shaped {
    pub video: i64,
    pub actions: usize,
    /// Positions from 0 to 100 at even steps over the video, at most `GRAPH` of them.
    pub graph: Vec<u8>,
}

/// The most points in a shaped script's graph.
pub const GRAPH: usize = 600;

/// The one script being made, if any.
#[derive(Default)]
pub struct Making {
    status: Mutex<Option<MakeStatus>>,
    cancel: Arc<AtomicBool>,
    /// The motion of the last video made for, kept to shape its script again.
    signal: Mutex<Option<(i64, Vec<f32>)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Making {
    pub fn status(&self) -> Option<MakeStatus> {
        lock(&self.status).clone()
    }

    /// Stops the running job, if any.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Stops the running job and forgets the motion kept. On lock.
    pub fn clear(&self) {
        self.cancel();
        *lock(&self.signal) = None;
    }

    /// The last made script shaped again with `tuning`, if its motion is still kept.
    pub fn shape(&self, tuning: Tuning) -> Option<Shaped> {
        let kept = lock(&self.signal);
        let (video, signal) = kept.as_ref()?;
        let actions = motion::shape(signal, tuning);
        let duration_ms = ((signal.len() + 1) as f64 * 1000.0 / FPS) as u64;
        Some(Shaped { video: *video, actions: actions.len(), graph: graph(&actions, duration_ms, GRAPH) })
    }

    /// The last made script shaped with `tuning`, with the video it was made for.
    pub fn shaped_actions(&self, tuning: Tuning) -> Option<(i64, Vec<scripts::Action>)> {
        let kept = lock(&self.signal);
        let (video, signal) = kept.as_ref()?;
        Some((*video, motion::shape(signal, tuning)))
    }

    /// Attaches the last made script, shaped with `tuning`, in place of the one made first.
    /// The number of actions, or why not.
    pub fn keep(&self, app: &AppHandle, tuning: Tuning) -> Result<usize, String> {
        let (video, actions) = {
            let kept = lock(&self.signal);
            let (video, signal) = kept.as_ref().ok_or("Make the script again: it was forgotten when the app locked.")?;
            (*video, motion::shape(signal, tuning))
        };
        if actions.len() < 4 {
            return Err("With these settings there are too few strokes.".into());
        }
        let text = funscript(&actions);
        app.state::<AppState>()
            .with_session(|session| Ok(scripts::attach(session.db(), video, MADE_NAME, &text)?))
            .map_err(|_| "The profile is locked.".to_string())
            .map(|attached| attached.map_or(0, |a| a.actions))
    }

    fn update(&self, f: impl FnOnce(&mut MakeStatus)) {
        if let Some(status) = lock(&self.status).as_mut() {
            f(status);
        }
    }

    /// Starts making a script for `video`, unless one is being made already. Returns the
    /// status of whichever job is running.
    pub fn start(&self, app: &AppHandle, video: i64, region: Region) -> MakeStatus {
        {
            let mut status = lock(&self.status);
            if let Some(running) = status.as_ref().filter(|s| s.state == "running") {
                return running.clone();
            }
            *status = Some(MakeStatus { video, state: "running", progress: 0.0, error: None, actions: 0 });
        }
        self.cancel.store(false, Ordering::SeqCst);
        let app = app.clone();
        thread::spawn(move || {
            let making = &app.state::<super::Scripts>().making;
            let result = make(&app, video, region, &making.cancel, |progress| making.update(|s| s.progress = progress));
            let result = result.map(|(actions, signal)| {
                *lock(&making.signal) = Some((video, signal));
                actions
            });
            making.update(|status| match result {
                Ok(actions) => {
                    status.state = "done";
                    status.progress = 1.0;
                    status.actions = actions;
                }
                Err(reason) => {
                    status.state = "failed";
                    status.error = Some(reason);
                }
            });
        });
        self.status().unwrap_or(MakeStatus { video, state: "running", progress: 0.0, error: None, actions: 0 })
    }
}

/// Reads the video, makes the script and attaches it. The number of actions and the motion
/// found, or why not.
fn make(app: &AppHandle, video: i64, region: Region, cancel: &AtomicBool, progress: impl Fn(f32)) -> Result<(usize, Vec<f32>), String> {
    let state = app.state::<AppState>();
    let found = state
        .with_session(|session| {
            let stored = videos::stored(session.db(), video)?;
            let info = videos::get(session.db(), video)?;
            Ok(stored.zip(info).map(|(stored, info)| (session.media().clone(), stored.blob, info.duration_ms)))
        })
        .map_err(|_| "The profile is locked.".to_string())?;
    let Some((store, blob, duration_ms)) = found else { return Err("That video is no longer in the library.".into()) };
    let tools = crate::capture::tools::find(app.state::<crate::capture::Jobs>().tools_dir());
    let Some(ffmpeg) = tools.ffmpeg else {
        return Err("ffmpeg is needed to read the video. Add it in Settings → Videos.".into());
    };

    let server = Server::start(store, blob).map_err(|e| format!("Could not open the video: {e}"))?;
    let mut command = Command::new(ffmpeg);
    // Only ever the loopback server: no proxy, however the environment is set up.
    for name in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"] {
        command.env_remove(name);
    }
    command.env("no_proxy", "*").env("NO_PROXY", "*");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let filter = format!("fps={FPS},scale={SIZE}:{SIZE}:flags=area,format=gray");
    let mut child = command
        .args(["-nostdin", "-v", "error", "-i", &server.url, "-map", "0:v:0", "-an", "-sn", "-dn", "-vf", &filter])
        .args(["-f", "rawvideo", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start ffmpeg: {e}"))?;
    let stderr = child.stderr.take().map(|err| {
        thread::spawn(move || BufReader::new(err).lines().map_while(Result::ok).last().unwrap_or_default())
    });
    let mut stdout = child.stdout.take().ok_or("ffmpeg gave no output.")?;
    let expected = (duration_ms as f64 / 1000.0 * FPS).max(1.0);
    let mut motion = Motion::with_region(region);
    let mut frame = vec![0u8; SIZE * SIZE];
    let mut cancelled = false;
    while stdout.read_exact(&mut frame).is_ok() {
        motion.push(&frame);
        if motion.frames().is_multiple_of(24) {
            progress((motion.frames() as f64 / expected).min(0.99) as f32);
            if cancel.load(Ordering::SeqCst) {
                cancelled = true;
                let _ = child.kill();
                break;
            }
        }
    }
    let _ = child.wait();
    drop(server);
    let said = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
    if cancelled {
        return Err("Stopped.".into());
    }
    if motion.frames() < FPS as usize * 2 {
        return Err(if said.is_empty() { "ffmpeg could not read the video.".into() } else { format!("ffmpeg could not read the video: {said}") });
    }
    let signal = motion.signal();
    let actions = motion::shape(&signal, Tuning::default());
    if actions.len() < 4 {
        return Err("No clear up-and-down movement was found in this video.".into());
    }
    let text = funscript(&actions);
    let attached = state
        .with_session(|session| Ok(scripts::attach(session.db(), video, MADE_NAME, &text)?))
        .map_err(|_| "The profile was locked before the script was saved.".to_string())?;
    Ok((attached.map_or(0, |a| a.actions), signal))
}

/// Where the script puts the device at `points` even steps over `duration_ms`, from 0 to 100,
/// moving in straight lines between actions.
fn graph(actions: &[scripts::Action], duration_ms: u64, points: usize) -> Vec<u8> {
    if actions.is_empty() || points == 0 {
        return Vec::new();
    }
    let points = points.min(duration_ms.max(1) as usize);
    let mut next = 0;
    (0..points)
        .map(|i| {
            let at = duration_ms * i as u64 / points as u64;
            while next < actions.len() && actions[next].at <= at {
                next += 1;
            }
            match (next.checked_sub(1).map(|i| actions[i]), actions.get(next)) {
                (Some(a), Some(b)) if b.at > a.at => {
                    let t = (at - a.at) as f64 / (b.at - a.at) as f64;
                    (a.pos as f64 + (b.pos as f64 - a.pos as f64) * t).round() as u8
                }
                (Some(a), _) => a.pos,
                (None, Some(b)) => b.pos,
                (None, None) => 50,
            }
        })
        .collect()
}

/// The script as a `.funscript` file holds it.
pub fn funscript(actions: &[scripts::Action]) -> String {
    serde_json::json!({ "version": "1.0", "inverted": false, "range": 100, "actions": actions }).to_string()
}

/// Serves one encrypted video, decrypted, at a random path on the loopback address, until
/// dropped.
struct Server {
    url: String,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Server {
    fn start(store: MediaStore, blob: String) -> io::Result<Server> {
        let len = store.len(&blob).map_err(|e| io::Error::other(e.to_string()))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let path = format!("/{}", hex::encode(rand::random::<[u8; 16]>()));
        let url = format!("http://127.0.0.1:{}{path}", listener.local_addr()?.port());
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (store, blob, path, stopped) = (store.clone(), blob.clone(), path.clone(), stopped.clone());
                        thread::spawn(move || {
                            let _ = answer(stream, &store, &blob, len, &path, &stopped);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
                    Err(_) => return,
                }
            }
        });
        Ok(Server { url, stop })
    }
}

/// What a request asks for: the first byte and, if given, the last.
#[derive(Debug, PartialEq)]
enum Asked {
    Range(u64, Option<u64>),
    Whole,
    Elsewhere,
}

/// Reads the head of a request for `path`.
fn read_head(head: &str, path: &str) -> Asked {
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or("").split(' ');
    if first.next() != Some("GET") || first.next() != Some(path) {
        return Asked::Elsewhere;
    }
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        if !name.trim().eq_ignore_ascii_case("range") {
            continue;
        }
        let Some(bytes) = value.trim().strip_prefix("bytes=") else { return Asked::Whole };
        let Some((from, to)) = bytes.split_once('-') else { return Asked::Whole };
        let Ok(from) = from.trim().parse() else { return Asked::Whole };
        return Asked::Range(from, to.trim().parse().ok());
    }
    Asked::Whole
}

fn answer(mut stream: TcpStream, store: &MediaStore, blob: &str, len: u64, path: &str, stop: &AtomicBool) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16 * 1024 {
        if stream.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let (start, end, partial) = match read_head(&String::from_utf8_lossy(&head), path) {
        Asked::Elsewhere => return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        Asked::Whole => (0, len, false),
        Asked::Range(from, _) if from >= len => {
            return stream.write_all(format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
        }
        Asked::Range(from, to) => (from, to.map_or(len, |to| (to + 1).min(len)), true),
    };
    let status = if partial {
        format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{}/{len}\r\n", end.saturating_sub(1))
    } else {
        "HTTP/1.1 200 OK\r\n".to_string()
    };
    stream.write_all(
        format!("{status}Content-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", end - start)
            .as_bytes(),
    )?;
    let mut at = start;
    while at < end && !stop.load(Ordering::SeqCst) {
        let take = (end - at).min(1024 * 1024) as usize;
        let bytes = store.read_range(blob, at, take).map_err(|e| io::Error::other(e.to_string()))?;
        if bytes.is_empty() {
            break;
        }
        // ffmpeg hangs up when it seeks; that ends this answer.
        stream.write_all(&bytes)?;
        at += bytes.len() as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_secret_path_is_served_and_ranges_are_read() {
        let path = "/abc123";
        assert_eq!(read_head("GET /abc123 HTTP/1.1\r\nHost: x\r\n\r\n", path), Asked::Whole);
        assert_eq!(read_head("GET /abc123 HTTP/1.1\r\nRange: bytes=100-\r\n\r\n", path), Asked::Range(100, None));
        assert_eq!(read_head("GET /abc123 HTTP/1.1\r\nrange: bytes=5-9\r\n\r\n", path), Asked::Range(5, Some(9)));
        assert_eq!(read_head("GET /other HTTP/1.1\r\n\r\n", path), Asked::Elsewhere);
        assert_eq!(read_head("POST /abc123 HTTP/1.1\r\n\r\n", path), Asked::Elsewhere);
        assert_eq!(read_head("GET /abc123/x HTTP/1.1\r\n\r\n", path), Asked::Elsewhere);
    }

    #[test]
    fn the_graph_follows_the_strokes_in_straight_lines() {
        let actions = [scripts::Action { at: 0, pos: 0 }, scripts::Action { at: 1000, pos: 100 }, scripts::Action { at: 2000, pos: 0 }];
        assert_eq!(graph(&actions, 2000, 4), [0, 50, 100, 50]);
        assert_eq!(graph(&actions, 2000, GRAPH).len(), GRAPH);
        assert_eq!(graph(&actions, 3, GRAPH).len(), 3, "never more points than milliseconds");
        assert!(graph(&[], 2000, 10).is_empty());
    }

    #[test]
    fn a_made_script_is_a_funscript() {
        let text = funscript(&[scripts::Action { at: 0, pos: 0 }, scripts::Action { at: 500, pos: 100 }]);
        assert_eq!(scripts::parse(&text).map(|s| s.actions.len()), Some(2));
    }
}
