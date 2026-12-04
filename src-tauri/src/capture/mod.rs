//! Saving a page's video into the open profile.
//!
//! Every download is one ffmpeg process that reads the address itself, through the app's
//! proxy, and writes fragmented MP4 to a pipe. This side of the pipe indexes the fragments as
//! they pass and seals them into the profile's media store. Nothing unencrypted is written
//! to disk. See `docs/plans/2026-12-03-capture-download.md`.

pub mod commands;
pub mod detect;
pub mod fetch;
pub mod ffmpeg;
pub mod hls;
pub use slate_core::fmp4;
pub use slate_core::videos as library;
pub mod tools;
pub mod ytdlp;

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::browser::{self, blocker, policy, Browser};
use crate::error::AppError;
use crate::media::MediaStore;
use crate::net::Net;
use ffmpeg::{Input, Line};

/// Downloads that run at the same time. The rest wait their turn.
const MAX_RUNNING: usize = 2;

/// One download as the interface shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JobInfo {
    pub id: u32,
    pub title: String,
    pub site: String,
    /// "queued", "running", "done", "failed" or "cancelled".
    pub state: &'static str,
    /// 0 to 1, or `None` while the length is not known.
    pub progress: Option<f32>,
    pub bytes: u64,
    /// Why it failed: "no_ffmpeg", "no_ytdlp", "not_found", "refused", "unsupported",
    /// "network" or "failed".
    pub error: Option<&'static str>,
}

/// Where the video is.
pub enum What {
    /// An address the page itself loaded.
    Direct(Input),
    /// A page for yt-dlp to look at.
    Page(String),
}

pub struct Request {
    pub title: String,
    pub page_url: String,
    pub what: What,
    /// Attach the script remembered for the page, if there is one, to the saved video.
    pub with_script: bool,
}

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    /// The outside program working for this job right now.
    child: Mutex<Option<Child>>,
}

impl Control {
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = lock(&self.child).as_mut() {
            let _ = child.kill();
        }
    }

    /// Hands `child` over so that a cancel can kill it. Kills it at once if the cancel came first.
    fn adopt(&self, child: Child) {
        let mut slot = lock(&self.child);
        *slot = Some(child);
        if self.cancelled() {
            if let Some(child) = slot.as_mut() {
                let _ = child.kill();
            }
        }
    }

    /// Waits for the adopted program to end. True if it reported success.
    fn finish(&self) -> bool {
        // Not while holding the lock: a cancel must be able to reach the program meanwhile.
        loop {
            {
                let mut slot = lock(&self.child);
                match slot.as_mut().map(|child| child.try_wait()) {
                    Some(Ok(Some(status))) => {
                        *slot = None;
                        return status.success();
                    }
                    Some(Ok(None)) => {}
                    _ => {
                        *slot = None;
                        return false;
                    }
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

struct Job {
    info: JobInfo,
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Inner {
    last_id: u32,
    running: usize,
    jobs: Vec<Job>,
}

pub struct Jobs {
    inner: Mutex<Inner>,
    slot: Condvar,
    tools_dir: PathBuf,
    emit_pending: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Jobs {
    pub fn new(data_root: &Path) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            slot: Condvar::new(),
            tools_dir: data_root.join("tools"),
            emit_pending: AtomicBool::new(false),
        }
    }

    pub fn tools_dir(&self) -> &Path {
        &self.tools_dir
    }

    pub fn list(&self) -> Vec<JobInfo> {
        lock(&self.inner).jobs.iter().map(|job| job.info.clone()).collect()
    }

    fn update(&self, id: u32, f: impl FnOnce(&mut JobInfo)) {
        if let Some(job) = lock(&self.inner).jobs.iter_mut().find(|job| job.info.id == id) {
            f(&mut job.info);
        }
    }

    fn emit(&self, app: &AppHandle) {
        let _ = app.emit("downloads-changed", self.list());
    }

    /// Like `emit`, but many calls in a quarter of a second become one event.
    fn emit_soon(&self, app: &AppHandle) {
        if self.emit_pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            let jobs = app.state::<Jobs>();
            jobs.emit_pending.store(false, Ordering::SeqCst);
            jobs.emit(&app);
        });
    }

    /// Queues a download for the session that is open now. Returns its id.
    pub fn start(&self, app: &AppHandle, request: Request) -> u32 {
        let generation = app.state::<Browser>().generation();
        let control = Arc::new(Control::default());
        let mut inner = lock(&self.inner);
        inner.last_id += 1;
        let id = inner.last_id;
        let info = JobInfo {
            id,
            title: request.title.clone(),
            site: blocker::site_of(&request.page_url).unwrap_or_default(),
            state: "queued",
            progress: None,
            bytes: 0,
            error: None,
        };
        let (handle, theirs) = (app.clone(), control.clone());
        let thread = thread::spawn(move || run_job(&handle, id, &theirs, generation, request));
        inner.jobs.push(Job { info, control, thread: Some(thread) });
        drop(inner);
        self.emit(app);
        id
    }

    pub fn cancel(&self, id: u32) {
        if let Some(job) = lock(&self.inner).jobs.iter().find(|job| job.info.id == id) {
            job.control.cancel();
        }
        self.slot.notify_all();
    }

    /// Forgets the downloads that are over.
    pub fn clear_finished(&self, app: &AppHandle) {
        lock(&self.inner).jobs.retain(|job| matches!(job.info.state, "queued" | "running"));
        self.emit(app);
    }

    /// Stops every download and forgets the list. Called on every lock, before the session
    /// closes: when this returns no job is writing to the profile any more.
    pub fn cancel_all(&self, app: &AppHandle) {
        let threads: Vec<JoinHandle<()>> = {
            let mut inner = lock(&self.inner);
            inner.jobs.iter().for_each(|job| job.control.cancel());
            inner.jobs.iter_mut().filter_map(|job| job.thread.take()).collect()
        };
        if threads.is_empty() && lock(&self.inner).jobs.is_empty() {
            return;
        }
        self.slot.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while threads.iter().any(|thread| !thread.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        lock(&self.inner).jobs.clear();
        self.emit(app);
    }

    /// Debug builds only: the number of downloads holding a turn.
    #[cfg(debug_assertions)]
    pub fn running(&self) -> usize {
        lock(&self.inner).running
    }
}

/// The body of a job's thread: waits for a turn, runs, records how it ended.
fn run_job(app: &AppHandle, id: u32, control: &Control, generation: u64, request: Request) {
    let jobs = app.state::<Jobs>();
    {
        let mut inner = lock(&jobs.inner);
        while inner.running >= MAX_RUNNING && !control.cancelled() {
            inner = jobs.slot.wait(inner).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        if control.cancelled() {
            if let Some(job) = inner.jobs.iter_mut().find(|job| job.info.id == id) {
                job.info.state = "cancelled";
            }
            drop(inner);
            jobs.emit_soon(app);
            return;
        }
        inner.running += 1;
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.info.id == id) {
            job.info.state = "running";
        }
    }
    jobs.emit(app);
    let outcome = download(app, id, control, generation, request);
    {
        let mut inner = lock(&jobs.inner);
        inner.running = inner.running.saturating_sub(1);
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.info.id == id) {
            match outcome {
                _ if control.cancelled() => job.info.state = "cancelled",
                Ok(()) => {
                    job.info.state = "done";
                    job.info.progress = Some(1.0);
                }
                Err(code) => {
                    job.info.state = "failed";
                    job.info.error = Some(code);
                }
            }
        }
    }
    jobs.slot.notify_all();
    jobs.emit(app);
    if outcome.is_ok() {
        let _ = app.emit("library-changed", ());
    }
}

/// Passes ffmpeg's output on to the media store, noting the fragments on the way. Fails once
/// the job is cancelled, so that a killed ffmpeg is not taken for a finished one.
struct Tap<'a> {
    from: ChildStdout,
    scanner: &'a mut fmp4::Scanner,
    control: &'a Control,
    bytes: &'a AtomicU64,
}

impl Read for Tap<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(buf)?;
        if self.control.cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        self.scanner.push(&buf[..read]);
        self.bytes.fetch_add(read as u64, Ordering::Relaxed);
        Ok(read)
    }
}

/// Runs `program`, gives it `input` on standard input and returns what it wrote, if it
/// succeeded in writing anything.
fn piped(program: &Path, proxy_url: &str, args: &[String], input: Vec<u8>) -> Option<Vec<u8>> {
    let mut child = tools::command(program, proxy_url)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    // On a thread of its own: the program may stop reading before everything is written, and
    // may fill its output pipe before it has read everything.
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let mut out = Vec::new();
    let read = child.stdout.take()?.read_to_end(&mut out);
    let _ = child.wait();
    let _ = writer.join();
    (read.is_ok() && !out.is_empty()).then_some(out)
}

/// Asks yt-dlp where the video of `page_url` is.
fn ask_ytdlp(ytdlp: &Path, proxy_url: &str, page_url: &str, control: &Control) -> Result<ytdlp::Found, &'static str> {
    let mut child = tools::command(ytdlp, proxy_url)
        .args(ytdlp::args(proxy_url, page_url))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "no_ytdlp")?;
    let stdout = child.stdout.take();
    control.adopt(child);
    let mut answer = Vec::new();
    if let Some(mut stdout) = stdout {
        let _ = stdout.read_to_end(&mut answer);
    }
    if !control.finish() {
        return Err("not_found");
    }
    ytdlp::parse(&String::from_utf8_lossy(&answer)).ok_or("not_found")
}

/// How a download gets its stream into ffmpeg.
enum Plan {
    /// ffmpeg reads these addresses itself.
    Read(Vec<Input>),
    /// The app fetches these MPEG-TS pieces, several at a time, and hands them to ffmpeg joined.
    Pieces { input: Input, urls: Vec<String>, duration_ms: u64 },
}

/// For an HLS playlist: the best quality it offers, and the pieces to fetch when the app can
/// fetch them itself. Whatever cannot be worked out here is left to ffmpeg.
fn plan_stream(agent: &ureq::Agent, net: &Net, input: Input, stop: &(dyn Fn() -> bool + Sync)) -> Plan {
    let want = |url: &str| {
        if let Some(host) = policy::host_of(url) {
            net.gate().want(&host);
        }
    };
    want(&input.url);
    let Ok(text) = fetch::text(agent, &input.url, &input, stop) else { return Plan::Read(vec![input]) };
    let (input, media) = match hls::parse(&text, &input.url) {
        Some(hls::Playlist::Master { variants, audio }) => {
            let Some(best) = hls::best(&variants) else { return Plan::Read(vec![input]) };
            let video = Input { url: best.url.clone(), ..input.clone() };
            if let Some(sound) = hls::sound_for(best, &audio) {
                let sound = Input { url: sound.url.clone(), ..input };
                return Plan::Read(vec![video, sound]);
            }
            want(&video.url);
            match fetch::text(agent, &video.url, &video, stop).ok().and_then(|text| hls::parse(&text, &video.url)) {
                Some(hls::Playlist::Media(media)) => (video, media),
                _ => return Plan::Read(vec![video]),
            }
        }
        Some(hls::Playlist::Media(media)) => (input, media),
        None => return Plan::Read(vec![input]),
    };
    if hls::fetchable(&media) {
        Plan::Pieces { input, urls: media.segments, duration_ms: media.duration_ms }
    } else {
        Plan::Read(vec![input])
    }
}

fn download(app: &AppHandle, id: u32, control: &Control, generation: u64, request: Request) -> Result<(), &'static str> {
    let jobs = app.state::<Jobs>();
    let net = app.state::<Net>();
    let proxy_url = net.proxy_url();
    let found = tools::find(&jobs.tools_dir);
    let (Some(ffmpeg), Some(ffprobe)) = (found.ffmpeg, found.ffprobe) else { return Err("no_ffmpeg") };

    let (inputs, title) = match request.what {
        What::Direct(input) => (vec![input], request.title),
        What::Page(url) => {
            let ytdlp = found.ytdlp.ok_or("no_ytdlp")?;
            let answer = ask_ytdlp(&ytdlp, &proxy_url, &url, control)?;
            let title = answer.title.unwrap_or(request.title);
            jobs.update(id, |info| info.title = title.clone());
            jobs.emit_soon(app);
            (answer.inputs, title)
        }
    };
    let store: MediaStore =
        browser::with_session_of(app, generation, |session| Ok(session.media().clone())).map_err(|_| "failed")?;
    let stop = || control.cancelled();
    let agent = fetch::agent(&proxy_url);
    let one_playlist = inputs.len() == 1 && ffmpeg::is_playlist(&inputs[0].url);
    let plan = match &agent {
        Some(agent) if one_playlist => plan_stream(agent, &net, inputs[0].clone(), &stop),
        _ => Plan::Read(inputs),
    };
    if control.cancelled() {
        return Err("failed");
    }
    // The user asked for these addresses: the proxy must not refuse them as unasked-for.
    let mut hosts: Vec<String> = match &plan {
        Plan::Read(inputs) => inputs.iter().filter_map(|input| policy::host_of(&input.url)).collect(),
        Plan::Pieces { input, urls, .. } => {
            std::iter::once(&input.url).chain(urls).filter_map(|url| policy::host_of(url)).collect()
        }
    };
    hosts.sort();
    hosts.dedup();
    hosts.iter().for_each(|host| net.gate().want(host));

    let (args, known_length) = match &plan {
        Plan::Read(inputs) => (ffmpeg::download_args(&proxy_url, inputs), 0),
        Plan::Pieces { duration_ms, .. } => (ffmpeg::remux_args(), *duration_ms),
    };
    let piped_in = matches!(plan, Plan::Pieces { .. });
    let mut child = tools::command(&ffmpeg, &proxy_url)
        .args(args)
        .stdin(if piped_in { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "no_ffmpeg")?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else { return Err("failed") };
    let stdin = child.stdin.take();
    control.adopt(child);

    let bytes = Arc::new(AtomicU64::new(0));
    let out_ms = Arc::new(AtomicU64::new(0));
    let reader = {
        let (app, bytes, out_ms) = (app.clone(), bytes.clone(), out_ms.clone());
        thread::spawn(move || {
            let (jobs, net) = (app.state::<Jobs>(), app.state::<Net>());
            let mut said: VecDeque<String> = VecDeque::new();
            let mut length = known_length;
            let mut lines = BufReader::new(stderr);
            let mut raw = Vec::new();
            while lines.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
                match ffmpeg::read_line(&String::from_utf8_lossy(&raw)) {
                    Line::OutTime(ms) => {
                        out_ms.fetch_max(ms, Ordering::Relaxed);
                        let progress = (length > 0).then(|| (ms as f32 / length as f32).min(1.0));
                        let size = bytes.load(Ordering::Relaxed);
                        jobs.update(id, |info| {
                            info.progress = progress;
                            info.bytes = size;
                        });
                        jobs.emit_soon(&app);
                        // Vouchers run out after a minute; a long download needs them renewed.
                        hosts.iter().for_each(|host| net.gate().want(host));
                    }
                    // With picture and sound from two addresses, the longer one counts.
                    Line::Duration(ms) => length = length.max(ms),
                    Line::Text(text) => {
                        if said.len() == 12 {
                            said.pop_front();
                        }
                        said.push_back(text);
                    }
                    Line::Noise => {}
                }
                raw.clear();
            }
            said.into_iter().collect::<Vec<String>>()
        })
    };

    let mut scanner = fmp4::Scanner::new();
    let (sealed, fed) = thread::scope(|scope| {
        let feeder = match (&plan, &agent, stdin) {
            (Plan::Pieces { input, urls, .. }, Some(agent), Some(mut stdin)) => Some(scope.spawn(move || {
                let fed = fetch::pieces(agent, urls, input, &mut stdin, &stop);
                // Closing ffmpeg's input is how it learns the stream has ended.
                drop(stdin);
                fed
            })),
            _ => None,
        };
        let sealed = store.put(Tap { from: stdout, scanner: &mut scanner, control, bytes: &bytes });
        let fed = feeder.map_or(Ok(()), |feeder| feeder.join().unwrap_or(Err("failed")));
        (sealed, fed)
    });
    let succeeded = control.finish();
    let said = reader.join().unwrap_or_default();
    let index = scanner.finish();
    let blob = sealed.map_err(|_| "failed")?;
    let discard = |code: &'static str| {
        let _ = store.delete(&blob);
        Err(code)
    };
    if control.cancelled() {
        return discard("failed");
    }
    if let Err(code) = fed {
        return discard(code);
    }
    if !succeeded || index.fragments.is_empty() {
        return discard(ffmpeg::failure_code(&said));
    }

    // What was saved, read back from the store: the stream's start for ffprobe, and a
    // fragment a tenth of the way in for the poster.
    let duration_ms = out_ms.load(Ordering::Relaxed).max(index.fragments.last().map_or(0, |last| last.1));
    let part = |fragment: usize| -> Option<Vec<u8>> {
        let (start, end) = index.range(fragment)?;
        let mut bytes = store.read_range(&blob, 0, index.init_len as usize).ok()?;
        bytes.extend(store.read_range(&blob, start, (end - start) as usize).ok()?);
        Some(bytes)
    };
    let probe = part(0)
        .and_then(|head| piped(&ffprobe, &proxy_url, &ffmpeg::probe_args(), head))
        .and_then(|json| ffmpeg::parse_probe(&String::from_utf8_lossy(&json)));
    let Some(probe) = probe else { return discard("unsupported") };
    let thumb = index
        .at(duration_ms / 10)
        .and_then(part)
        .and_then(|bytes| piped(&ffmpeg, &proxy_url, &ffmpeg::poster_args(), bytes))
        .and_then(|jpeg| store.put(&jpeg[..]).ok());

    let video = library::NewVideo {
        blob: blob.clone(),
        thumb: thumb.clone(),
        title,
        site: blocker::site_of(&request.page_url).unwrap_or_default(),
        page_url: request.page_url,
        duration_ms,
        width: probe.width,
        height: probe.height,
        bytes: index.end,
        mime: probe.mime,
        index,
    };
    let with_script = request.with_script;
    let recorded = browser::with_session_of(app, generation, |session| {
        let id = library::insert(session.db(), &video, browser::unix_now())?;
        if with_script {
            if let Some((name, text)) = slate_core::scripts::page_text(session.db(), &video.page_url)? {
                slate_core::scripts::attach(session.db(), id, &name, &text)?;
            }
        }
        Ok(id)
    });
    if recorded.is_err() {
        // The session closed meanwhile: nothing of the download may stay.
        if let Some(thumb) = &thumb {
            let _ = store.delete(thumb);
        }
        return discard("failed");
    }
    jobs.update(id, |info| info.bytes = video.bytes);
    Ok(())
}

static USER_AGENT: Mutex<Option<String>> = Mutex::new(None);

/// Remembers what the engine calls itself, to send the same with a download.
pub fn note_user_agent(agent: String) {
    if !agent.is_empty() {
        let mut slot = lock(&USER_AGENT);
        if slot.as_deref() != Some(agent.as_str()) {
            *slot = Some(agent);
        }
    }
}

pub(crate) fn user_agent() -> Option<String> {
    lock(&USER_AGENT).clone()
}

/// Starts saving from tab `tab`: the address `url`, which must be one the tab's page loaded,
/// or with `None` whatever yt-dlp finds for the page. Not for the main thread.
pub fn save_from_tab(app: &AppHandle, tab: u32, url: Option<&str>) -> Result<u32, AppError> {
    save_from_tab_with(app, tab, url, true)
}

/// As `save_from_tab`; `with_script` says whether the page's script, if it has one, goes with
/// the video into the library.
pub fn save_from_tab_with(app: &AppHandle, tab: u32, url: Option<&str>, with_script: bool) -> Result<u32, AppError> {
    let browser = app.state::<Browser>();
    let (page_url, title, candidates) = browser
        .with_list(|list| list.get(tab).map(|t| (t.url.clone(), t.title.clone(), t.media.clone())))
        .ok_or(AppError::NoSuchTab)?;
    if !page_url.starts_with("https://") && !page_url.starts_with("http://") {
        return Err(AppError::InvalidAddress);
    }
    let what = match url {
        Some(url) => {
            let candidate = candidates.into_iter().find(|c| c.url == url).ok_or(AppError::InvalidAddress)?;
            let cookies = browser::session_cookies(app).and_then(|all| detect::cookies_for(&all, url, browser::unix_now()));
            What::Direct(Input {
                url: candidate.url,
                referer: Some(candidate.referer),
                user_agent: user_agent(),
                cookies,
            })
        }
        None => What::Page(page_url.clone()),
    };
    let title = if title.trim().is_empty() { blocker::site_of(&page_url).unwrap_or_default() } else { title };
    Ok(app.state::<Jobs>().start(app, Request { title, page_url, what, with_script }))
}
