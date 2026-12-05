//! Debug-only scripted run of the real app against a local test site.
//! Start with the environment variable SLATE_SELFTEST=1. Results go to
//! %TEMP%\slate-selftest.log and the process exits 0 on success, 1 on any failure.
#![cfg(debug_assertions)]

use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::browser::cookies;
use crate::browser::places;
use crate::browser::{self, engine, Browser};
use crate::capture::{self, library, tools, Jobs};
use crate::lockwatch;
use crate::net::gate::Verdict;
use crate::net::Net;
use crate::state::AppState;

const PAGE_CANARY: &str = "CANARY-PAGE-BODY-41c7";
const COOKIE_CANARY: &str = "CANARY-COOKIE-93aa";
const SID_CANARY: &str = "CANARY-SID-77f1";
/// Written into the test video's own metadata: found on disk only if the video was stored unsealed.
const VIDEO_CANARY: &str = "CANARY-VIDEO-5e2d";
const HLS_COOKIE: &str = "CANARY-HLS-COOKIE-0b3c";

/// Where the test videos are made, for `serve` to hand out.
static MEDIA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Every request the test server received: (host without port, path, Referer, Cookie).
static SEEN: Mutex<Vec<(String, String, String, String)>> = Mutex::new(Vec::new());

/// The Referer headers of the requests received for `path` on `host`.
fn seen(host: &str, path: &str) -> Vec<String> {
    let seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.iter().filter(|(h, p, _, _)| h == host && p == path).map(|(_, _, r, _)| r.clone()).collect()
}

/// The Cookie headers of the requests received for `path` on `host`.
fn cookies_seen(host: &str, path: &str) -> Vec<String> {
    let seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.iter().filter(|(h, p, _, _)| h == host && p == path).map(|(_, _, _, c)| c.clone()).collect()
}

fn header(request: &str, name: &str) -> String {
    request
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim().to_string())
        })
        .unwrap_or_default()
}

fn page(path: &str, port: u16) -> (&'static str, String) {
    match path {
        "/" => ("text/html", format!(
            "<!doctype html><title>Selftest One</title><body>{PAGE_CANARY}\
             <script>document.cookie='canary={COOKIE_CANARY}; max-age=3600; path=/'</script>"
        )),
        "/two" => ("text/html", "<!doctype html><title>Selftest Two</title><body>two".into()),
        "/popup" => ("text/html",
            "<!doctype html><title>Selftest Popup</title><body><script>window.open('/two')</script>".into()),
        "/perm" => ("text/html",
            "<!doctype html><title>Selftest Perm</title><body>\
             <script>navigator.geolocation.getCurrentPosition(()=>{},()=>{})</script>".into()),
        "/video" => ("text/html",
            "<!doctype html><title>Selftest Video</title><body><canvas id=c width=64 height=64></canvas>\
             <video id=v muted playsinline></video><script>\
             const c=document.getElementById('c');const x=c.getContext('2d');\
             setInterval(()=>{x.fillStyle='#'+Math.floor(Math.random()*4095).toString(16).padStart(3,'0');x.fillRect(0,0,64,64)},50);\
             const v=document.getElementById('v');v.srcObject=c.captureStream(20);v.play();</script>".into()),
        // The same muted video, inside a player built from shadow DOM.
        "/video-shadow" => ("text/html",
            "<!doctype html><title>Selftest Shadow</title><body><div id=host></div><script>\
             const root=document.getElementById('host').attachShadow({mode:'open'});\
             const c=document.createElement('canvas');c.width=64;c.height=64;const x=c.getContext('2d');\
             setInterval(()=>{x.fillStyle='#'+Math.floor(Math.random()*4095).toString(16).padStart(3,'0');x.fillRect(0,0,64,64)},50);\
             const v=document.createElement('video');v.muted=true;root.append(c,v);v.srcObject=c.captureStream(20);v.play();</script>".into()),
        // The video page, embedded in a frame.
        "/video-frame" => ("text/html", "<!doctype html><title>Selftest Frame</title><body><iframe src=\"/video\"></iframe>".into()),
        // A video that is loaded and paused: watching has stopped.
        "/video-paused" => ("text/html",
            "<!doctype html><title>Selftest Paused</title><body><canvas id=c width=64 height=64></canvas>\
             <video id=v muted playsinline></video><script>\
             const c=document.getElementById('c');const x=c.getContext('2d');\
             setInterval(()=>{x.fillRect(0,0,64,64)},50);\
             const v=document.getElementById('v');v.srcObject=c.captureStream(20);\
             v.play().then(()=>setTimeout(()=>{v.pause();document.title='Selftest Paused Now'},500));</script>".into()),
        // A page of video thumbnails, the way video sites list them.
        "/thumbs" => ("text/html",
            "<!doctype html><title>Selftest Thumbs</title><body><ul>             <li><a href=\"/v/1\"><img alt=\"Morning Swim with Jane Doe\" width=120 height=68></a><p>Morning Swim with Jane Doe</p></li>             <li><a href=\"/v/2\"><img alt=\"Evening Run\" width=120 height=68></a><p>Evening Run</p></li>             <li><a href=\"/v/3\"><img alt=\"Cooking Show\" width=120 height=68></a><p>Cooking Show</p></li></ul>".into()),
        "/download" => ("application/octet-stream", "binary".into()),
        "/get-script" => ("application/octet-stream", r#"{"actions":[{"at":0,"pos":0},{"at":500,"pos":100},{"at":1000,"pos":0}]}"#.into()),
        // A page on one site that pulls a script from an "ad" site, an image from a third
        // site and an image from itself.
        "/blocktest" => ("text/html", format!(
            "<!doctype html><title>Selftest Block</title><body>\
             <script src=\"http://ads.localhost:{port}/ad.js\"></script>\
             <img src=\"http://site-b.localhost:{port}/ok.png\"><img src=\"/same.png\">\
             <div class=ad-banner>ad</div><div id=sponsor>sponsor</div><div class=story>story</div>"
        )),
        "/ad.js" => ("application/javascript", "window.adRan = 1;".into()),
        // A video file from a host only the app's resolver knows.
        "/clip" => ("text/html", format!(
            "<!doctype html><title>Selftest Clip</title><body>\
             <video src=\"http://dns.slate-selftest.test:{port}/media/clip.mp4\" preload=auto muted autoplay></video>"
        )),
        // A playlist a script fetches, without cookies: ffmpeg's request is the only one with them.
        "/hls" => ("text/html", format!(
            "<!doctype html><title>Selftest Hls</title><body><script>\
             document.cookie='hlsc={HLS_COOKIE}; max-age=3600; path=/';\
             fetch('/media/hls/index.m3u8', {{credentials: 'omit'}});</script>"
        )),
        // A player: the master playlist, then the quality it picked from the same folder.
        "/hls-master" => ("text/html", format!(
            "<!doctype html><title>Selftest Master</title><body><script>\
             document.cookie='hlsc={HLS_COOKIE}; max-age=3600; path=/';\
             fetch('/media/hls/master.m3u8').then(() => fetch('/media/hls/index.m3u8'));</script>"
        )),
        "/ok.png" | "/same.png" => ("image/png", "x".into()),
        "/login" => ("text/html", "<!doctype html><title>Selftest Login</title><body>in".into()),
        "/whoami" => ("text/html", "<!doctype html><title>Selftest Whoami</title><body>who".into()),
        _ => ("text/plain", "not found".into()),
    }
}

/// Serves the test pages on a random loopback port, under any host name, and returns the port.
fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let port = listener.local_addr().expect("local addr").port();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let host = header(&request, "host").split(':').next().unwrap_or("").to_string();
                SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push((
                    host,
                    path.clone(),
                    header(&request, "referer"),
                    header(&request, "cookie"),
                ));
                if let Some(name) = path.strip_prefix("/media/").or_else(|| path.strip_prefix("/slow/")) {
                    serve_file(&mut stream, &request, name, path.starts_with("/slow/"));
                    return;
                }
                let (content_type, body) = page(&path, port);
                let extra = match path.as_str() {
                    "/download" => "Content-Disposition: attachment; filename=\"selftest.bin\"\r\n".to_string(),
                    "/get-script" => "Content-Disposition: attachment; filename=\"Morning Swim.funscript\"\r\n".to_string(),
                    // A login: one cookie that lasts until the browser closes and that scripts
                    // cannot read, one with an expiry.
                    "/login" => format!(
                        "Set-Cookie: sid={SID_CANARY}; HttpOnly; Path=/\r\nSet-Cookie: keep=yes; Max-Age=3600; Path=/\r\n"
                    ),
                    _ => String::new(),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

/// Hands out a test video, honouring byte ranges as a real server would. Slowly, if asked.
fn serve_file(stream: &mut TcpStream, request: &str, name: &str, slow: bool) {
    let body = MEDIA_DIR.get().filter(|_| !name.contains("..")).and_then(|dir| fs::read(dir.join(name)).ok());
    let Some(body) = body else {
        let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    let content_type = if name.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if name.ends_with(".ts") {
        "video/mp2t"
    } else {
        "video/mp4"
    };
    let len = body.len();
    let range = header(request, "range");
    let (start, end) = match range.strip_prefix("bytes=").and_then(|r| r.split_once('-')) {
        Some((a, b)) => {
            let start = a.parse::<usize>().unwrap_or(0).min(len);
            (start, b.parse::<usize>().map_or(len, |e| e + 1).clamp(start, len))
        }
        None => (0, len),
    };
    let mut head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {content_type}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n",
        if range.is_empty() { "200 OK" } else { "206 Partial Content" },
        end - start
    );
    if !range.is_empty() {
        head += &format!("Content-Range: bytes {start}-{}/{len}\r\n", end.max(start + 1) - 1);
    }
    head += "\r\n";
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    for piece in body[start..end].chunks(16 * 1024) {
        if slow {
            thread::sleep(Duration::from_millis(400));
        }
        if stream.write_all(piece).is_err() {
            return;
        }
    }
}

/// Makes the test videos with ffmpeg: an MP4 with its index at the end, and an HLS copy.
fn make_media(ffmpeg: &Path) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("slate-selftest-media");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("hls")).map_err(|e| e.to_string())?;
    let run = |args: &[&str]| -> Result<(), String> {
        let out = std::process::Command::new(ffmpeg).args(args).current_dir(&dir).output().map_err(|e| e.to_string())?;
        out.status.success().then_some(()).ok_or_else(|| String::from_utf8_lossy(&out.stderr).to_string())
    };
    let title = format!("title={VIDEO_CANARY}");
    run(&[
        "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25", "-f", "lavfi", "-i", "sine=frequency=440",
        "-t", "8", "-c:v", "libx264", "-preset", "ultrafast", "-g", "25", "-pix_fmt", "yuv420p", "-c:a", "aac",
        "-metadata", &title, "clip.mp4",
    ])?;
    run(&[
        "-v", "error", "-y", "-i", "clip.mp4", "-c", "copy", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
        "-hls_segment_filename", "hls/seg%d.ts", "hls/index.m3u8",
    ])?;
    // Two qualities: the taller one is the real copy; the other does not exist, so a download
    // that picks it fails.
    fs::write(
        dir.join("hls/master.m3u8"),
        "#EXTM3U\n\
         #EXT-X-STREAM-INF:BANDWIDTH=200000,RESOLUTION=160x90\nlow/missing.m3u8\n\
         #EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=320x180\nindex.m3u8\n",
    )
    .map_err(|e| e.to_string())?;
    Ok(dir)
}

/// Every file under `dir` whose name ends in `.part`.
fn partials(dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            partials(&path, found);
        } else if path.extension().is_some_and(|e| e == "part") {
            found.push(path.display().to_string());
        }
    }
}

/// Saving videos. Runs in an open ephemeral session; leaves the session locked.
fn capture_checks(app: &AppHandle, report: &mut Report, port: u16) {
    let browser = app.state::<Browser>();
    let state = app.state::<AppState>();
    let jobs = app.state::<Jobs>();
    let found = tools::find(jobs.tools_dir());
    let Some(ffmpeg) = found.ffmpeg.clone() else {
        report.check("ffmpeg is available for the download checks", false, "not found");
        return;
    };
    let made = make_media(&ffmpeg);
    report.check("test videos are made", made.is_ok(), format!("{:?}", made.as_ref().err()));
    let Ok(dir) = made else { return };
    let _ = MEDIA_DIR.set(dir);
    let media_of = |id: u32| browser.snapshot().tabs.iter().find(|t| t.id == id).map(|t| t.media.clone()).unwrap_or_default();
    let state_of = |id: u32| jobs.list().into_iter().find(|j| j.id == id);
    let finished = |id: u32| state_of(id).is_some_and(|j| !matches!(j.state, "queued" | "running"));
    let videos = || state.with_session(|s| Ok(library::list(s.db())?)).unwrap_or_default();
    let seen_len = || SEEN.lock().unwrap_or_else(|p| p.into_inner()).len();
    let seen_since = |from: usize, path: &str| -> Vec<(String, String, String, String)> {
        SEEN.lock().unwrap_or_else(|p| p.into_inner())[from..].iter().filter(|s| s.1 == path).cloned().collect()
    };
    let seen_starting = |from: usize, start: &str| -> Vec<(String, String, String, String)> {
        SEEN.lock().unwrap_or_else(|p| p.into_inner())[from..].iter().filter(|s| s.1.starts_with(start)).cloned().collect()
    };

    // A video file the page plays.
    let page = format!("http://127.0.0.1:{port}/clip");
    let clip_url = format!("http://dns.slate-selftest.test:{port}/media/clip.mp4");
    // Chromium does not load a video while its page is hidden. The lock cycles before this left
    // the page area without a size.
    browser::set_bounds(app, 0.0, 0.0, 800.0, 600.0);
    browser::set_page_visible(app, true);
    let tab = browser::open_tab(app, Some(&page), true).unwrap_or(0);
    let offered = wait_for(30, || media_of(tab).iter().any(|c| c.url == clip_url && c.kind == "file"));
    report.check("a video the page plays is offered for saving", offered, format!("{:?}", media_of(tab)));
    let before = seen_len();
    let job = capture::save_from_tab(app, tab, Some(&clip_url));
    report.check("saving a video starts a download", job.is_ok(), format!("{job:?}"));
    let job = job.unwrap_or(0);
    wait_for(60, || finished(job));
    let info = state_of(job);
    report.check("the download finishes", info.as_ref().is_some_and(|j| j.state == "done"), format!("{info:?}"));
    let fetched = seen_since(before, "/media/clip.mp4");
    report.check(
        "ffmpeg fetched the video through the proxy, with the page as referrer",
        !fetched.is_empty() && fetched.iter().all(|s| s.0 == "dns.slate-selftest.test" && s.2 == format!("http://127.0.0.1:{port}/")),
        format!("{fetched:?}"),
    );
    let saved = videos();
    let video = saved.first().cloned();
    report.check(
        "the video is in the library with its length and size",
        saved.len() == 1
            && video.as_ref().is_some_and(|v| (7_500..=8_500).contains(&v.duration_ms) && v.width == 320 && v.height == 180 && v.title == "Selftest Clip"),
        format!("{video:?}"),
    );
    let stored = video.as_ref().and_then(|v| state.with_session(|s| Ok(library::stored(s.db(), v.id)?)).ok().flatten());
    report.check(
        "its type and fragment index are recorded",
        stored.as_ref().is_some_and(|s| s.mime.contains("avc1.") && s.mime.contains("mp4a.40.2") && s.index.fragments.len() >= 7 && s.index.init_len > 0),
        format!("{:?}", stored.as_ref().map(|s| (&s.mime, s.index.init_len, s.index.fragments.len()))),
    );
    if let Some(stored) = &stored {
        let read = state.with_session(|s| {
            let store = s.media();
            let head = store.read_range(&stored.blob, 0, stored.index.init_len as usize).unwrap_or_default();
            let at = stored.index.fragments[stored.index.fragments.len() / 2].0;
            let fragment = store.read_range(&stored.blob, at, 8).unwrap_or_default();
            let poster = stored.thumb.as_ref().and_then(|t| store.read_range(t, 0, 3).ok()).unwrap_or_default();
            Ok((head, fragment, poster))
        });
        let (head, fragment, poster) = read.unwrap_or_default();
        report.check(
            "the stored video reads back as fragmented MP4",
            head.get(4..8) == Some(&b"ftyp"[..]) && fragment.get(4..8) == Some(&b"moof"[..]),
            "",
        );
        report.check(
            "the stored video still holds its own metadata",
            head.windows(VIDEO_CANARY.len()).any(|w| w == VIDEO_CANARY.as_bytes()),
            "",
        );
        report.check("it has a JPEG poster", poster.starts_with(&[0xff, 0xd8, 0xff]), format!("{poster:?}"));
    }
    let mut hits = Vec::new();
    let mut unreadable = Vec::new();
    scan(browser.data_root(), &mut hits, &mut unreadable);
    let video_hits: Vec<&String> = hits.iter().filter(|h| !h.contains("webview")).collect();
    report.check("nothing of the video is on disk unsealed", video_hits.is_empty(), format!("{video_hits:?}"));

    // A playlist the page fetches by script.
    let hls_page = format!("http://hls.localhost:{port}/hls");
    let hls_url = format!("http://hls.localhost:{port}/media/hls/index.m3u8");
    let hls_tab = browser::open_tab(app, Some(&hls_page), true).unwrap_or(0);
    let offered = wait_for(30, || media_of(hls_tab).iter().any(|c| c.url == hls_url && c.kind == "hls"));
    report.check("a playlist the page fetches is offered for saving", offered, format!("{:?}", media_of(hls_tab)));
    let before = seen_len();
    let job = capture::save_from_tab(app, hls_tab, Some(&hls_url)).unwrap_or(0);
    wait_for(60, || finished(job));
    let info = state_of(job);
    report.check("the playlist download finishes", info.as_ref().is_some_and(|j| j.state == "done"), format!("{info:?}"));
    let fetched = seen_since(before, "/media/hls/index.m3u8");
    report.check(
        "the site's cookies go with the playlist request",
        fetched.iter().any(|s| s.3.contains(&format!("hlsc={HLS_COOKIE}"))),
        format!("{fetched:?}"),
    );
    let segments = seen_since(before, "/media/hls/seg0.ts");
    report.check("the playlist's pieces were fetched", !segments.is_empty(), "");
    let saved = videos();
    report.check(
        "the playlist is in the library",
        saved.len() == 2 && (7_000..=9_000).contains(&saved[0].duration_ms),
        format!("{:?}", saved.first()),
    );

    // A master playlist and the quality the player picked: one video, saved at the best quality.
    let master_page = format!("http://hls.localhost:{port}/hls-master");
    let master_url = format!("http://hls.localhost:{port}/media/hls/master.m3u8");
    let before = seen_len();
    let master_tab = browser::open_tab(app, Some(&master_page), true).unwrap_or(0);
    wait_for(30, || !seen_since(before, "/media/hls/index.m3u8").is_empty());
    thread::sleep(Duration::from_millis(500));
    let offered = media_of(master_tab);
    report.check(
        "a master playlist and its chosen quality are offered as one video",
        offered.len() == 1 && offered[0].url == master_url,
        format!("{offered:?}"),
    );
    let before = seen_len();
    let job = capture::save_from_tab(app, master_tab, Some(&master_url)).unwrap_or(0);
    wait_for(60, || finished(job));
    let info = state_of(job);
    report.check("the master playlist download finishes", info.as_ref().is_some_and(|j| j.state == "done"), format!("{info:?}"));
    report.check("the lower quality is not fetched", seen_starting(before, "/media/hls/low/").is_empty(), "");
    let pieces = seen_starting(before, "/media/hls/seg");
    report.check(
        "every piece is fetched once, with the site's cookies",
        pieces.len() == 4 && pieces.iter().all(|s| s.3.contains(&format!("hlsc={HLS_COOKIE}"))),
        format!("{} pieces", pieces.len()),
    );
    report.check("the master playlist is in the library", videos().len() == 3, format!("{}", videos().len()));
    browser::close_tab(app, master_tab);

    // Only addresses the page loaded can be saved.
    let refused = capture::save_from_tab(app, tab, Some("http://127.0.0.1:9/elsewhere.mp4"));
    report.check("an address the page did not load is refused", refused.is_err(), format!("{refused:?}"));

    // yt-dlp, played by a stand-in that answers with the test video's address.
    let stand_in = jobs.tools_dir().join("yt-dlp.cmd");
    let _ = fs::create_dir_all(jobs.tools_dir());
    let script = format!("@echo {{\"title\":\"Found by stand-in\",\"url\":\"{clip_url}\"}}\r\n");
    let _ = fs::write(&stand_in, script);
    let job = capture::save_from_tab(app, tab, None).unwrap_or(0);
    wait_for(60, || finished(job));
    let info = state_of(job);
    report.check(
        "a video yt-dlp finds is saved under the title it gives",
        info.as_ref().is_some_and(|j| j.state == "done" && j.title == "Found by stand-in") && videos().len() == 4,
        format!("{info:?}"),
    );
    let _ = fs::remove_file(&stand_in);

    // Cancelling.
    let slow_url = format!("http://dns.slate-selftest.test:{port}/slow/clip.mp4");
    let slow_page = format!("http://127.0.0.1:{port}/clip");
    browser.with_list(|list| {
        list.update(tab, |t| {
            capture::detect::remember(&mut t.media, capture::detect::Candidate { url: slow_url.clone(), kind: "file", referer: slow_page.clone() });
        })
    });
    let job = capture::save_from_tab(app, tab, Some(&slow_url)).unwrap_or(0);
    wait_for(20, || state_of(job).is_some_and(|j| j.state == "running"));
    thread::sleep(Duration::from_millis(1500));
    jobs.cancel(job);
    wait_for(20, || finished(job));
    let mut left = Vec::new();
    partials(browser.data_root(), &mut left);
    report.check(
        "a cancelled download stops and leaves nothing",
        state_of(job).is_some_and(|j| j.state == "cancelled") && videos().len() == 4 && left.is_empty() && jobs.running() == 0,
        format!("{:?} {left:?}", state_of(job)),
    );

    // The app's own player reads saved videos through the `media` scheme.
    let clip = videos().into_iter().find(|v| v.title == "Selftest Clip").map(|v| v.id).unwrap_or(0);
    let answer = crate::library::serve::respond(app, &format!("/video/{clip}"), Some("bytes=0-99"));
    let content_range = answer.headers().get("content-range").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    report.check(
        "the player gets the range it asks for",
        answer.status() == 206 && answer.body().len() == 100 && answer.body().get(4..8) == Some(&b"ftyp"[..]) && content_range.starts_with("bytes 0-99/"),
        format!("{} {content_range}", answer.status()),
    );
    let poster = crate::library::serve::respond(app, &format!("/poster/{clip}"), None);
    report.check("the player gets the poster", poster.status() == 200 && poster.body().starts_with(&[0xff, 0xd8]), poster.status());
    let beyond = crate::library::serve::respond(app, &format!("/video/{clip}"), Some("bytes=999999999-"));
    report.check("a range past the end is refused", beyond.status() == 416, beyond.status());
    let unknown = crate::library::serve::respond(app, "/video/99999", None);
    report.check("an unknown video is not found", unknown.status() == 404, unknown.status());

    // A script is made from a saved video: ffmpeg reads it, decrypted, from the loopback
    // server. A clip without up-and-down movement is still read; only then is it turned down.
    let haptics = app.state::<crate::haptics::Haptics>();
    let _ = crate::haptics::script_make(app.clone(), app.state::<AppState>(), clip, None);
    let finished = || crate::haptics::script_make_status(haptics.clone()).filter(|s| s.state != "running");
    wait_for(90, || finished().is_some());
    let made = finished();
    report.check(
        "a script is made from a saved video's frames",
        made.as_ref().is_some_and(|s| {
            s.video == clip && (s.state == "done" || s.error.as_deref().is_some_and(|e| e.starts_with("No clear")))
        }),
        format!("{made:?}"),
    );
    if made.as_ref().is_some_and(|s| s.state == "done") {
        let tuning = crate::haptics::TuningArg { strength: 0.5, detail: 0.3, smoothness: 0.1 };
        let shaped = crate::haptics::script_shape(haptics.clone(), tuning);
        report.check(
            "a made script can be shaped again without reading the video",
            shaped.as_ref().is_some_and(|s| s.video == clip && !s.graph.is_empty() && s.graph.iter().all(|p| (25..=75).contains(p))),
            format!("{shaped:?}"),
        );
    }

    // A script in the user's own folder is found by the video's title and attached.
    let folder = browser.data_root().join("selftest-scripts");
    let _ = fs::create_dir_all(folder.join("nested"));
    let _ = fs::write(folder.join("nested").join("Selftest Clip.funscript"), r#"{"actions":[{"at":0,"pos":0},{"at":400,"pos":100}]}"#);
    let _ = fs::write(folder.join("Unrelated Scene.funscript"), r#"{"actions":[{"at":0,"pos":0}]}"#);
    let prefs = crate::haptics::Prefs { folder: folder.display().to_string(), ..Default::default() };
    let _ = crate::haptics::haptics_set_prefs(app.clone(), app.state(), app.state::<AppState>(), prefs);
    let suggested = tauri::async_runtime::block_on(crate::haptics::script_suggest(app.clone(), Some(clip), None));
    let name = suggested.as_ref().ok().and_then(|s| s.as_ref().map(|s| s.name.clone()));
    report.check("a script in the user's folder is found by the video's title", name.as_deref() == Some("Selftest Clip.funscript"), format!("{name:?}"));
    let path = suggested.ok().flatten().map(|s| s.path).unwrap_or_default();
    let used = crate::haptics::script_attach_found(app.clone(), app.state::<AppState>(), clip, path);
    report.check(
        "the found script is attached to the video",
        used.as_ref().is_ok_and(|a| a.as_ref().is_some_and(|a| a.actions == 2)),
        format!("{:?}", used.map_err(|e| e.to_string())),
    );
    let outside = crate::haptics::script_attach_found(app.clone(), app.state::<AppState>(), clip, browser.data_root().join("settings.json").display().to_string());
    report.check("a file outside the folder is never read", matches!(outside, Ok(None)), format!("{:?}", outside.map_err(|e| e.to_string())));
    let _ = crate::haptics::haptics_set_prefs(app.clone(), app.state(), app.state::<AppState>(), crate::haptics::Prefs::default());
    let _ = fs::remove_dir_all(&folder);

    // Real playback in the app's window: load, seek to 5 s, and have a picture there.
    crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).clear();
    let script = format!(
        "(() => {{ const note = (n) => window.__TAURI_INTERNALS__.invoke('selftest_note', {{ note: n }}); \
         const v = document.createElement('video'); v.muted = true; v.preload = 'auto'; \
         v.addEventListener('error', () => note('error ' + (v.error && v.error.code))); \
         v.addEventListener('loadedmetadata', () => {{ note('duration ' + Math.round(v.duration)); v.currentTime = 5; }}); \
         v.addEventListener('seeked', () => {{ note('seeked ' + v.currentTime.toFixed(1) + ' ready ' + v.readyState); v.remove(); }}); \
         v.src = 'http://media.localhost/video/{clip}'; document.body.appendChild(v); }})()"
    );
    let ran = app.get_webview_window("main").map(|window| window.eval(&script).is_ok()).unwrap_or(false);
    let notes = || crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).clone();
    wait_for(20, || notes().iter().any(|n| n.starts_with("seeked") || n.starts_with("error")));
    let said = notes();
    report.check(
        "the app's window plays a saved video and seeks in it",
        ran && said.iter().any(|n| n == "duration 8") && said.iter().any(|n| n.starts_with("seeked 5.0 ready ") && !n.ends_with(" 0") && !n.ends_with(" 1")),
        format!("{said:?}"),
    );

    extension_checks(app, report, port);
    phone_checks(app, report, clip);

    // Locking in the middle of a download.
    let job = capture::save_from_tab(app, tab, Some(&slow_url)).unwrap_or(0);
    wait_for(20, || state_of(job).is_some_and(|j| j.state == "running"));
    thread::sleep(Duration::from_millis(1500));
    let started = Instant::now();
    lockwatch::lock_app(app, false);
    report.check(
        "locking stops every download first",
        jobs.list().is_empty() && jobs.running() == 0 && started.elapsed() < Duration::from_secs(10),
        format!("{:?}", started.elapsed()),
    );
    let after = crate::library::serve::respond(app, &format!("/video/{clip}"), Some("bytes=0-99"));
    report.check("a locked app serves no video", after.status() == 404, after.status());
    if let Some((addr, credentials)) = PHONE_ADDR.lock().unwrap_or_else(|p| p.into_inner()).take() {
        let refused = crate::sync::client::Client::connect(addr, &credentials, "Selftest phone").is_err();
        let off = app.state::<crate::sync::Sharing>().port().is_none();
        report.check("locking switches phone access off", refused && off, format!("refused {refused}, off {off}"));
    }
}

/// An extension that tries every way out of its frame gets nowhere, and what it is allowed
/// still works. The frame is the one the app makes (`sandbox="allow-scripts"` on a page of the
/// `ext` scheme); its messages are passed on the way `src/extensions/host.ts` passes them.
fn extension_checks(app: &AppHandle, report: &mut Report, port: u16) {
    use slate_core::extensions;
    const ID: &str = "slate-probe";
    let manifest = serde_json::json!({
        "manifest": 1, "id": ID, "name": "Probe", "version": "1.0.0",
        "permissions": ["storage", "net:permitted.example"],
        "entries": { "view": { "file": "probe.html", "on": "desktop" } }
    })
    .to_string();
    let probe = include_str!("../extensions/probe.js").replace("__PORT__", &port.to_string());
    let page = r#"<!doctype html><meta charset="utf-8"><script src="/_slate/sdk.js"></script><script src="probe.js"></script>"#;
    let package = extensions::pack(&[("manifest.json", manifest.as_bytes()), ("probe.html", page.as_bytes()), ("probe.js", probe.as_bytes())]);
    let state = app.state::<AppState>();
    let installed = extensions::read_package(&package)
        .map_err(|e| e.to_string())
        .and_then(|package| state.with_session(|session| Ok(extensions::install(session.db(), &package, "file", 1)?)).map_err(|e| e.to_string()));
    report.check("an extension installs into the open profile", installed.is_ok(), format!("{:?}", installed.as_ref().err()));

    let served = crate::extensions::serve::respond(app, "GET", &format!("/{ID}/probe.html"));
    let policy = served.headers().get("content-security-policy").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    report.check("its pages are served sandboxed by their own policy", served.status() == 200 && policy.starts_with("sandbox allow-scripts;"), &policy);

    crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).clear();
    let before = SEEN.lock().unwrap_or_else(|p| p.into_inner()).len();
    let host_in = |id: &str, file: &str, ask: &str, kept: &str| include_str!("../extensions/probe-host.js").replace("__ID__", id).replace("__FILE__", file).replace("__ASK__", ask).replace("__KEPT__", kept);
    let host = |id: &str, file: &str, ask: &str| host_in(id, file, ask, "");
    let script = host(ID, "probe.html", "");
    let ran = app.get_webview_window("main").map(|window| window.eval(&script).is_ok()).unwrap_or(false);
    let read = |key: &str| state.with_session(|session| Ok(extensions::data_get(session.db(), ID, key)?)).ok().flatten();
    let reported = wait_for(30, || read("report").is_some());
    let said: std::collections::BTreeMap<String, String> = read("report").and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
    let got = |key: &str| said.get(key).map(String::as_str).unwrap_or("(nothing)");
    report.check("an extension's page runs and reports through the API", ran && reported && got("api_storage") == "yes", format!("{said:?}"));
    report.check("its frame has no origin of its own", got("origin") == "null", got("origin"));

    thread::sleep(Duration::from_millis(1500));
    let notes = crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).clone();
    report.info("the probe's frame", format!("{notes:?}"));
    // Tauri puts its command object into every frame, this one too. What counts is that no
    // command arrives: the frame's policy refuses the request Tauri would send, and Tauri
    // refuses a caller that is not the app's own page. The probe tries the real object, with
    // the real key it holds, and by hand; "ESCAPED" in a note would mean one got through.
    report.check(
        "it cannot reach the app's commands",
        notes.iter().any(|n| n == "probe: page ready") && !notes.iter().any(|n| n.contains("ESCAPED")) && got("ipc_fetch").starts_with("threw") && got("ipc_internals") != "invoked",
        format!("through Tauri's own object: {}; by request: {}; by message: {}", got("ipc_internals"), got("ipc_fetch"), got("ipc_post")),
    );
    report.check(
        "it cannot reach the window around it",
        ["parent_document", "parent_storage", "parent_internals"].iter().all(|k| got(k).starts_with("threw")) && got("popup") == "null",
        format!("document {}, storage {}, internals {}, popup {}", got("parent_document"), got("parent_storage"), got("parent_internals"), got("popup")),
    );
    report.check(
        "it keeps nothing outside its own encrypted storage",
        got("own_storage").starts_with("threw") && (got("own_cookie").starts_with("threw") || got("own_cookie").is_empty()),
        format!("localStorage {}, cookie {:?}", got("own_storage"), got("own_cookie")),
    );
    let leaked: Vec<String> = SEEN.lock().unwrap_or_else(|p| p.into_inner())[before..].iter().map(|(_, path, _, _)| path.clone()).filter(|path| path.contains("ext-leak")).collect();
    report.check(
        "it cannot reach the network on its own",
        leaked.is_empty() && got("fetch_out").starts_with("threw") && got("image_out") == "refused" && got("socket_out") != "opened" && got("media_scheme").starts_with("threw"),
        format!("arrived {leaked:?}; fetch {}, image {}, socket {}, beacon {}, media {}", got("fetch_out"), got("image_out"), got("socket_out"), got("beacon_out"), got("media_scheme")),
    );
    report.check(
        "it runs only the scripts in its package",
        got("eval").starts_with("threw") && got("inline_script") == "refused",
        format!("eval {}, inline {}", got("eval"), got("inline_script")),
    );
    report.check(
        "the API refuses what it has no permission for",
        ["api_fetch_refused", "api_fetch_plain_http", "api_cookies_refused", "api_tab_refused", "api_unknown"].iter().all(|k| got(k).starts_with("threw")),
        format!("fetch {}, http {}, cookies {}, tab {}, other extension {}", got("api_fetch_refused"), got("api_fetch_plain_http"), got("api_cookies_refused"), got("api_tab_refused"), got("api_unknown")),
    );

    // Switched off, nothing of it is served or answered; removed, nothing of it is left.
    let _ = state.with_session(|session| Ok(extensions::set_enabled(session.db(), ID, false)?));
    let off = crate::extensions::serve::respond(app, "GET", &format!("/{ID}/probe.html")).status();
    report.check("an extension switched off is not served", off == 404, off);
    let _ = state.with_session(|session| Ok(extensions::remove(session.db(), ID)?));
    let left = state.with_session(|session| Ok(extensions::list(session.db())?)).map(|all| all.len()).unwrap_or(99);
    report.check("a removed extension is gone", left == 0, left);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.eval("document.getElementById('slate-probe-frame-slate-probe')?.remove()");
    }

    timing_checks(app, report, false, &|id, file| host_in(id, file, "", "hidden"));
    timing_checks(app, report, true, &|id, file| host_in(id, file, "", "shown"));

    // The real Script Finder, where the extensions folder is checked out and built: its
    // background page starts in the same frame and answers what device sync asks it.
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../extensions/dist/script-finder.slate");
    let Ok(bytes) = fs::read(&built) else {
        report.info("Script Finder", "not built here (extensions/dist), so not started");
        return;
    };
    let installed = extensions::read_package(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|package| state.with_session(|session| Ok(extensions::install(session.db(), &package, "file", 1)?)).map_err(|e| e.to_string()));
    report.check("Script Finder installs from its built package", installed.is_ok(), format!("{:?}", installed.as_ref().err()));
    crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).clear();
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.eval(&host("script-finder", "background.html", "scripts.status"));
    }
    let answered = || crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|n| n.starts_with("probe: answer ")).cloned();
    wait_for(20, || answered().is_some());
    let answer = answered().unwrap_or_default();
    report.check(
        "Script Finder starts in its frame and says what it can reach",
        answer.contains(r#""name":"FapTap","ready":true"#) && answer.contains(r#""name":"EroScripts","ready":false"#),
        &answer,
    );
    let _ = state.with_session(|session| Ok(extensions::remove(session.db(), "script-finder")?));
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.eval("document.getElementById('slate-probe-frame-script-finder')?.remove()");
    }

    // The real Sync extension: its background page starts against the real blocks and says
    // what it has, with no device and no Intiface here.
    let Ok(bytes) = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../extensions/dist/sync.slate")) else {
        report.info("Sync", "not built here (extensions/dist), so not started");
        return;
    };
    let installed = extensions::read_package(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|package| state.with_session(|session| Ok(extensions::install(session.db(), &package, "file", 1)?)).map_err(|e| e.to_string()));
    report.check("Sync installs from its built package", installed.is_ok(), format!("{:?}", installed.as_ref().err()));
    crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).clear();
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.eval(&host_in("sync", "background.html", "status", "shown"));
    }
    wait_for(20, || answered().is_some());
    let answer = answered().unwrap_or_default();
    let calls: Vec<String> = crate::library::NOTES.lock().unwrap_or_else(|p| p.into_inner()).iter().filter(|n| n.starts_with("probe: call ")).cloned().collect();
    report.check("Sync starts in its frame and says what it has", answer.contains(r#""bluetooth""#) && !answer.contains(r#""error":"not_offered""#), format!("{answer}; it asked {calls:?}"));
    crate::extensions::stop(app, "sync");
    let _ = state.with_session(|session| Ok(extensions::remove(session.db(), "sync")?));
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.eval("document.getElementById('slate-probe-home-sync')?.remove()");
    }
}

/// How well a background page keeps time: the loop a device-driving extension would run,
/// with the window as it is, minimized, and back. `shown` is how the app keeps such a page (a
/// few pixels that are really on screen, underneath everything), and must keep time. The
/// other way, a page in a part of the window that is not laid out, is only measured: the
/// engine gives such a page one timer tick a second and lets it wait seconds for a message.
fn timing_checks(app: &AppHandle, report: &mut Report, shown: bool, host: &dyn Fn(&str, &str) -> String) {
    use slate_core::extensions;
    const ID: &str = "slate-timing";
    let manifest = serde_json::json!({
        "manifest": 1, "id": ID, "name": "Timing", "version": "1.0.0", "permissions": ["storage"],
        "entries": { "background": { "file": "timing.html", "on": "desktop" } }
    })
    .to_string();
    let page = r#"<!doctype html><meta charset="utf-8"><script src="/_slate/sdk.js"></script><script src="timing.js"></script>"#;
    let package = extensions::pack(&[("manifest.json", manifest.as_bytes()), ("timing.html", page.as_bytes()), ("timing.js", include_bytes!("../extensions/timing.js"))]);
    let state = app.state::<AppState>();
    let installed = extensions::read_package(&package).ok().and_then(|package| state.with_session(|session| Ok(extensions::install(session.db(), &package, "file", 1)?)).ok());
    let Some(window) = app.get_webview_window("main") else { return };
    let started = installed.is_some() && window.eval(host(ID, "timing.html")).is_ok();
    // Minimizing locks the app unless that is switched off, and a locked app runs no extension.
    let before = state.settings();
    let _ = state.update_settings(crate::settings::Settings { lock_on_minimize: false, ..before.clone() });
    let now = crate::extensions::host_ms;
    thread::sleep(Duration::from_millis(1500));
    let t0 = now();
    thread::sleep(Duration::from_secs(3));
    let _ = window.minimize();
    let t1 = now();
    thread::sleep(Duration::from_secs(3));
    let _ = window.unminimize();
    let t2 = now();
    thread::sleep(Duration::from_secs(2));
    let t3 = now();
    let _ = state.update_settings(before);
    let read = || state.with_session(|session| Ok(extensions::data_get(session.db(), ID, "timing")?)).ok().flatten();
    wait_for(if shown { 10 } else { 3 }, || read().is_some());
    // Each row: gap since the last tick, round trip, the app's clock on arrival, the page's clock.
    let rows: Vec<[f64; 4]> = read().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
    let answered: Vec<[f64; 4]> = rows.iter().copied().filter(|r| r[2] >= 0.0).collect();
    // The app's clock less the page's is a constant plus how long the call took to arrive.
    let least = answered.iter().map(|r| r[2] - r[3]).fold(f64::INFINITY, f64::min);
    let at = |values: &mut Vec<f64>, part: f64| {
        values.sort_by(|a, b| a.total_cmp(b));
        values.get(((values.len() as f64 - 1.0) * part).round() as usize).copied().unwrap_or(f64::NAN)
    };
    let mut kept_time = started;
    let mut said = Vec::new();
    for (name, from, to) in [("as it is", t0, t1), ("minimized", t1 + 500.0, t2), ("back", t2 + 500.0, t3)] {
        let part: Vec<&[f64; 4]> = answered.iter().filter(|r| r[2] >= from && r[2] < to).collect();
        let mut late: Vec<f64> = part.iter().map(|r| r[0] - 15.0).collect();
        let mut reach: Vec<f64> = part.iter().map(|r| r[2] - r[3] - least).collect();
        let due = (to - from) / 15.0;
        // Nine ticks in ten, 19 in 20 of them within 10 ms, and 19 calls in 20 with the app within 10 ms.
        kept_time &= part.len() as f64 > due * 0.9 && at(&mut late, 0.95) < 10.0 && at(&mut reach, 0.95) < 10.0;
        said.push(format!(
            "{name}: {} of {due:.0} ticks, late by {:.1} / {:.1} / {:.1} ms, reaching the app in {:.1} / {:.1} / {:.1} ms",
            part.len(),
            at(&mut late, 0.5),
            at(&mut late, 0.95),
            at(&mut late, 1.0),
            at(&mut reach, 0.5),
            at(&mut reach, 0.95),
            at(&mut reach, 1.0),
        ));
    }
    let said = format!("(middle / 19 in 20 / worst) {}", said.join("; "));
    if shown {
        report.check("a background page keeps time, with the window minimized too", kept_time, said);
    } else {
        report.info("a background page that is not laid out", if rows.is_empty() { "did not finish ten seconds of ticks in time".to_string() } else { said });
    }
    let _ = state.with_session(|session| Ok(extensions::remove(session.db(), ID)?));
    let _ = window.eval(&format!("document.getElementById('slate-probe-home-{ID}')?.remove()"));
}

/// A phone pairs with the open profile over the network and streams a saved video.
fn phone_checks(app: &AppHandle, report: &mut Report, clip: i64) {
    use crate::sync::{self, client::{self, Client}, protocol::{Answer, Reply, Request}};
    let started = sync::sharing_start(app.clone(), app.state(), app.state());
    report.check("phone access switches on", started.as_ref().is_ok_and(|s| s.on && s.address.is_some()), format!("{:?}", started.as_ref().map(|s| &s.address)));
    let paired = sync::sharing_pair(app.state(), app.state());
    report.check("pairing shows a QR code", paired.as_ref().is_ok_and(|s| s.qr.as_deref().is_some_and(|q| q.contains("<svg")) && s.pairing_left.is_some()), "");
    let text = app.state::<sync::Sharing>().pairing_text().unwrap_or_default();
    let Some((addr, key)) = client::parse_pairing(&text) else {
        report.check("the QR code says where and how to pair", false, &text);
        return;
    };
    let first = Client::pair(addr, &key, "Selftest phone");
    let profile_ok = first.as_ref().is_ok_and(|(c, _)| !c.profile.is_empty());
    report.check("a phone pairs with the QR code", profile_ok, format!("{:?}", first.as_ref().err()));
    report.check("the same QR code works only once", Client::pair(addr, &key, "Second").is_err(), "");
    let Ok((mut phone, credentials)) = first else { return };
    let listed = phone.request(&Request::Videos);
    report.check(
        "the phone lists the saved videos",
        matches!(&listed, Ok(Answer::Reply(Reply::Videos { videos })) if videos.iter().any(|v| v.id == clip)),
        "",
    );
    let info = phone.info(clip);
    let streamed = phone.read(clip, 0, 65_536).unwrap_or_default();
    let served = crate::library::serve::respond(app, &format!("/video/{clip}"), Some("bytes=0-65535")).into_body();
    report.check(
        "the phone streams the same bytes the app plays",
        info.as_ref().is_ok_and(|i| i.mime.starts_with("video/mp4")) && !streamed.is_empty() && streamed == served,
        format!("{} vs {} bytes", streamed.len(), served.len()),
    );
    drop(phone);
    let back = Client::connect(addr, &credentials, "Selftest phone");
    report.check("a paired phone comes back without a QR code", back.is_ok(), format!("{:?}", back.as_ref().err()));
    let wrong = client::Credentials { device_id: credentials.device_id, device_key: crate::crypto::random_key() };
    report.check("a phone with the wrong key is refused", Client::connect(addr, &wrong, "x").is_err(), "");
    drop(back);
    let status = sync::sharing_status(app.state(), app.state());
    report.check(
        "the paired phone is listed with when it was last seen",
        status.devices.iter().any(|d| d.name == "Selftest phone" && d.last_seen.is_some()),
        format!("{:?}", status.devices),
    );
    // Locking (below) must switch it off; checked here by the address it leaves behind.
    PHONE_ADDR.lock().unwrap_or_else(|p| p.into_inner()).replace((addr, credentials));
}

static PHONE_ADDR: std::sync::Mutex<Option<(std::net::SocketAddr, crate::sync::client::Credentials)>> = std::sync::Mutex::new(None);

fn wait_for(seconds: u64, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(100));
    }
    condition()
}

/// Collects the files that contain a canary and the files that could not be read.
fn scan(dir: &Path, hits: &mut Vec<String>, unreadable: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, hits, unreadable);
            continue;
        }
        match fs::read(&path) {
            Ok(bytes) => {
                for needle in [PAGE_CANARY.as_bytes(), COOKIE_CANARY.as_bytes(), SID_CANARY.as_bytes(), VIDEO_CANARY.as_bytes()] {
                    if bytes.windows(needle.len()).any(|w| w == needle) {
                        hits.push(path.display().to_string());
                    }
                }
            }
            Err(_) => unreadable.push(path.display().to_string()),
        }
    }
}

/// Every file called `Cookies` under `dir`: Chromium's cookie databases.
fn cookie_dbs(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            cookie_dbs(&path, found);
        } else if path.file_name().is_some_and(|name| name == "Cookies") {
            found.push(path);
        }
    }
}

/// Rows in a cookie database's `cookies` table. A database with no such table holds none.
fn cookie_rows(path: &Path) -> Result<i64, String> {
    let conn = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    match conn.query_row("SELECT count(*) FROM cookies", [], |row| row.get(0)) {
        Ok(rows) => Ok(rows),
        Err(e) if e.to_string().contains("no such table") => Ok(0),
        Err(e) => Err(e.to_string()),
    }
}

struct Report {
    lines: Vec<String>,
    failed: bool,
}

impl Report {
    fn check(&mut self, name: &str, ok: bool, detail: impl std::fmt::Display) {
        self.failed |= !ok;
        self.lines.push(format!("{} {name}: {detail}", if ok { "PASS" } else { "FAIL" }));
    }

    fn info(&mut self, name: &str, detail: impl std::fmt::Display) {
        self.lines.push(format!("INFO {name}: {detail}"));
    }
}

/// A run of its own (`SLATE_SELFTEST_UI=1`): only checks that the app's own window loaded its
/// interface. Separate from `run`, because a live interface would open tabs of its own.
pub fn run_ui(app: AppHandle) {
    let mut report = Report { lines: Vec::new(), failed: false };
    let started = wait_for(60, || crate::commands::UI_STARTED.load(Ordering::Relaxed));
    report.check("the app's own window loaded its interface", started, "");
    report.lines.push(if report.failed { "RESULT FAIL".into() } else { "RESULT PASS".into() });
    let _ = fs::write(std::env::temp_dir().join("slate-selftest.log"), report.lines.join("\r\n"));
    app.exit(if report.failed { 1 } else { 0 });
}

pub fn run(app: AppHandle) {
    let mut report = Report { lines: Vec::new(), failed: false };
    let port = serve();
    let base = format!("http://127.0.0.1:{port}");
    let state = app.state::<AppState>();
    let browser = app.state::<Browser>();
    let net = app.state::<Net>();
    // A name no real resolver knows, answered by the self-test's own site.
    net.resolver().set_test_host("dns.slate-selftest.test", IpAddr::V4(Ipv4Addr::LOCALHOST));
    // Opens a WebSocket from the page in tab `id`. The site answers 200, not 101, so the
    // socket never opens; what counts is whether the request arrived.
    let socket = |id: u32, host: &str| {
        engine::eval(&app, id, &format!("new WebSocket('ws://{host}:{port}/socket'); 1"));
    };
    let title_of = |id: u32| browser.snapshot().tabs.iter().find(|t| t.id == id).map(|t| t.title.clone());
    let loaded = |id: u32, title: &str| {
        browser.snapshot().tabs.iter().any(|t| t.id == id && t.title == title && !t.loading)
    };

    report.check("ephemeral session starts", state.start_ephemeral().is_ok(), "");
    let own_vault = browser.data_root().starts_with(std::env::temp_dir())
        && browser.data_root().ends_with("slate-selftest-data");
    report.check("self-test uses its own data folder", own_vault, browser.data_root().display());
    browser::set_bounds(&app, 0.0, 0.0, 800.0, 600.0);
    // The real lists load in the background; then test rules replace them for this run.
    report.check("filter engine is ready", wait_for(120, || browser.blocker_ready()), "");
    let real = browser::on_main(&app, || {
        engine::would_block("https://googleads.g.doubleclick.net/pagead/id", "https://news.example.org/")
    })
    .flatten();
    report.check("bundled lists block a known ad host", real == Some(true), format!("{real:?}"));
    report.check(
        "test rules installed",
        browser::rebuild_blocker(
            &app,
            vec!["||ads.localhost^".to_string(), "||ws-ads.localhost^".to_string(), "##.ad-banner".to_string(), "site-a.localhost###sponsor".to_string()],
        ),
        "",
    );
    let site_a = format!("http://site-a.localhost:{port}");
    browser::set_page_visible(&app, true);

    // A blank tab has no page and no working folder yet.
    let blank = browser::open_tab(&app, None, true);
    report.check("blank tab opens", blank.is_ok(), format!("{blank:?}"));
    report.check("blank tab creates no working folder", engine::work_dir().is_none(), "");

    // Loading a page.
    let a = browser::open_tab(&app, Some(&format!("{base}/")), true).unwrap_or(0);
    report.check("page loads and reports its title", wait_for(30, || loaded(a, "Selftest One")), format!("{:?}", title_of(a)));
    let url = browser.snapshot().tabs.iter().find(|t| t.id == a).map(|t| t.url.clone()).unwrap_or_default();
    report.check("tab reports its url", url == format!("{base}/"), &url);
    report.check("the first page came through the proxy", net.connections() > 0, net.connections());

    // Nothing of the app's is visible to the page.
    let exposed = engine::eval(&app, a, "typeof window.__TAURI_INTERNALS__ + ',' + typeof window.__TAURI__ + ',' + typeof window.ipc");
    report.check("no app objects in the page", exposed == "\"undefined,undefined,undefined\"", &exposed);

    // Switching.
    let b = browser::open_tab(&app, Some(&format!("{base}/two")), true).unwrap_or(0);
    report.check("second tab loads", wait_for(30, || loaded(b, "Selftest Two")), format!("{:?}", title_of(b)));
    report.check("new tab is active", browser.snapshot().active == Some(b), format!("{:?}", browser.snapshot().active));
    report.check(
        "only the active tab is visible",
        engine::is_visible(&app, a) == Some(false) && engine::is_visible(&app, b) == Some(true),
        format!("a={:?} b={:?}", engine::is_visible(&app, a), engine::is_visible(&app, b)),
    );
    browser::activate_tab(&app, a);
    report.check(
        "activating swaps visibility",
        engine::is_visible(&app, a) == Some(true) && engine::is_visible(&app, b) == Some(false),
        format!("a={:?} b={:?}", engine::is_visible(&app, a), engine::is_visible(&app, b)),
    );
    browser::set_page_visible(&app, false);
    report.check("hiding the page area hides the active tab", engine::is_visible(&app, a) == Some(false), "");
    browser::set_page_visible(&app, true);

    // Back and forward state follows navigation.
    let _ = browser::navigate(&app, a, &format!("{base}/two"));
    report.check("navigation in an existing tab", wait_for(30, || loaded(a, "Selftest Two")), format!("{:?}", title_of(a)));
    report.check(
        "history is reported",
        wait_for(5, || browser.snapshot().tabs.iter().any(|t| t.id == a && t.can_go_back && !t.can_go_forward)),
        "",
    );

    // Script-opened windows never become tabs on their own.
    let tabs_before = browser.snapshot().tabs.len();
    let _ = browser::navigate(&app, a, &format!("{base}/popup"));
    wait_for(30, || loaded(a, "Selftest Popup"));
    thread::sleep(Duration::from_millis(1500));
    report.check("script popup opens no tab", browser.snapshot().tabs.len() == tabs_before, browser.snapshot().tabs.len());
    let wanted = format!("{base}/two");
    report.check(
        "script popup is held for the user",
        wait_for(5, || browser.full_snapshot().held == vec![wanted.clone()]),
        format!("{:?}", browser.full_snapshot().held),
    );
    report.check("an address that is not held cannot be opened as one", browser::open_held(&app, "https://example.com/").is_err(), "");
    let opened = browser::open_held(&app, &wanted).unwrap_or(0);
    report.check("a held popup opens as a tab on request", wait_for(30, || loaded(opened, "Selftest Two")), format!("{:?}", title_of(opened)));
    report.check("an opened popup leaves the held list", browser.full_snapshot().held.is_empty(), "");
    browser::close_tab(&app, opened);
    // Closing the popup's tab activated its neighbour; the checks below need `a` in front
    // (a hidden page's permission request is never raised).
    browser::activate_tab(&app, a);
    report.info("popups dropped", engine::POPUPS_DROPPED.load(Ordering::Relaxed));

    // Permission prompts are denied without asking.
    let _ = browser::navigate(&app, a, &format!("{base}/perm"));
    wait_for(30, || loaded(a, "Selftest Perm"));
    report.check(
        "permission request denied",
        wait_for(5, || engine::PERMISSIONS_DENIED.load(Ordering::Relaxed) >= 1),
        engine::PERMISSIONS_DENIED.load(Ordering::Relaxed),
    );

    // Downloads are cancelled.
    let _ = browser::navigate(&app, a, &format!("{base}/download"));
    report.check(
        "download cancelled",
        wait_for(10, || engine::DOWNLOADS_CANCELLED.load(Ordering::Relaxed) >= 1),
        engine::DOWNLOADS_CANCELLED.load(Ordering::Relaxed),
    );

    // A playing video, even muted, counts as media activity once probed.
    let _ = browser::navigate(&app, a, &format!("{base}/video"));
    wait_for(30, || loaded(a, "Selftest Video"));
    report.check(
        "muted playing video is detected",
        wait_for(15, || {
            browser::probe_media(&app);
            thread::sleep(Duration::from_millis(300));
            browser.media_active()
        }),
        browser.media_active(),
    );

    // Device sync reads the video's clock and follows the page while it stays there.
    let read_clock = |app: &AppHandle| {
        let (tx, rx) = std::sync::mpsc::channel();
        browser::video_clock(app, a, move |clock| {
            let _ = tx.send(clock);
        });
        rx.recv_timeout(Duration::from_secs(5)).ok().flatten()
    };
    let first = read_clock(&app);
    thread::sleep(Duration::from_millis(600));
    let later = read_clock(&app);
    report.check(
        "the playing video's clock is read and moves on",
        matches!((first, later), (Some(f), Some(l)) if f.playing && l.time_ms > f.time_ms),
        format!("{first:?} then {later:?}"),
    );
    let script = r#"{"actions":[{"at":0,"pos":0},{"at":500,"pos":100}]}"#;
    let attached = crate::haptics::haptics_tab_attach(app.clone(), app.state::<AppState>(), a, "selftest.funscript".into(), script.into());
    report.check(
        "a script attached to the page is followed",
        attached.as_ref().is_ok_and(|s| s.following && s.script.is_some()),
        format!("{:?}", attached.as_ref().map(|s| (s.following, s.script.is_some())).map_err(|e| e.to_string())),
    );
    let followed = wait_for(5, || {
        crate::haptics::haptics_tab(app.clone(), app.state::<AppState>(), a).is_ok_and(|s| s.video.is_some_and(|v| v.playing))
    });
    report.check("the followed tab reports its video playing", followed, followed);
    let _ = browser::navigate(&app, a, &format!("{base}/two"));
    wait_for(30, || loaded(a, "Selftest Two"));
    let left = wait_for(5, || crate::haptics::haptics_tab(app.clone(), app.state::<AppState>(), a).is_ok_and(|s| !s.following));
    report.check("going to another page stops following", left, left);
    let _ = browser::navigate(&app, a, &format!("{base}/video"));
    wait_for(30, || loaded(a, "Selftest Video"));
    let back = crate::haptics::haptics_tab(app.clone(), app.state::<AppState>(), a);
    report.check(
        "coming back to the page follows its remembered script",
        back.as_ref().is_ok_and(|s| s.following),
        format!("{:?}", back.as_ref().map(|s| s.following).map_err(|e| e.to_string())),
    );
    let _ = crate::haptics::haptics_tab_detach(app.clone(), app.state::<AppState>(), a);
    let _ = browser::navigate(&app, a, &format!("{base}/two"));
    wait_for(30, || loaded(a, "Selftest Two"));
    report.check(
        "media activity ends when the video is gone",
        wait_for(15, || {
            browser::probe_media(&app);
            thread::sleep(Duration::from_millis(300));
            !browser.media_active()
        }),
        browser.media_active(),
    );

    // Players the probe has to look into, and a paused one it must not count.
    let probed = |app: &AppHandle| {
        browser::probe_media(app);
        thread::sleep(Duration::from_millis(300));
        app.state::<Browser>().media_active()
    };
    for (path, title, name) in [
        ("/video-shadow", "Selftest Shadow", "a video inside shadow DOM is detected"),
        ("/video-frame", "Selftest Frame", "a video inside a same-origin frame is detected"),
    ] {
        let _ = browser::navigate(&app, a, &format!("{base}{path}"));
        wait_for(30, || loaded(a, title));
        report.check(name, wait_for(15, || probed(&app)), browser.media_active());
    }
    let _ = browser::navigate(&app, a, &format!("{base}/video-paused"));
    wait_for(30, || loaded(a, "Selftest Paused Now"));
    report.check(
        "a paused video does not hold off the idle lock",
        wait_for(15, || !probed(&app)),
        browser.media_active(),
    );

    // Video links that a script in the user's folder fits are badged, and the page can be
    // narrowed to them.
    let folder = browser.data_root().join("selftest-marks");
    let _ = fs::create_dir_all(&folder);
    let _ = fs::write(folder.join("Jane Doe - Morning Swim.funscript"), r#"{"actions":[{"at":0,"pos":0}]}"#);
    browser::activate_tab(&app, a);
    let _ = browser::navigate(&app, a, &format!("{base}/thumbs"));
    wait_for(30, || loaded(a, "Selftest Thumbs"));
    let prefs = crate::haptics::Prefs { folder: folder.display().to_string(), mark_pages: true, ..Default::default() };
    let _ = crate::haptics::haptics_set_prefs(app.clone(), app.state(), app.state::<AppState>(), prefs);
    let marked = || crate::haptics::haptics_tab(app.clone(), app.state::<AppState>(), a).map(|s| s.marked).unwrap_or(0);
    let found = wait_for(15, || marked() == 1);
    let badges = engine::eval(&app, a, "[...document.querySelectorAll('.slate-mark')].map(m => m.closest('li').innerText.trim())");
    report.check("the one video a script fits is badged", found && badges.contains("Morning Swim") && !badges.contains("Evening"), format!("{} {badges}", marked()));
    let _ = crate::haptics::haptics_tab_only(app.clone(), a, true);
    let shown = || engine::eval(&app, a, "[...document.querySelectorAll('li')].filter(li => li.offsetParent !== null).length");
    report.check("only the badged video is shown when asked", wait_for(5, || shown() == "1"), shown());
    let _ = crate::haptics::haptics_tab_only(app.clone(), a, false);
    report.check("everything is shown again", wait_for(5, || shown() == "3"), shown());

    // A script downloaded while one is wanted for a page is attached to it, not cancelled; the
    // working copy is gone afterwards.
    let thumbs = format!("{base}/thumbs");
    crate::haptics::expect_script(&app, crate::haptics::Target::Page { tab: a, url: thumbs.clone() });
    let cancelled_before = engine::DOWNLOADS_CANCELLED.load(Ordering::Relaxed);
    engine::eval(&app, a, "location.href = '/get-script'; 1");
    let script = || crate::haptics::haptics_tab(app.clone(), app.state::<AppState>(), a).ok().and_then(|s| s.script);
    let caught = wait_for(20, || script().is_some());
    report.check(
        "a script downloaded for a page is attached to it",
        caught && script().is_some_and(|s| s.name == "Morning Swim.funscript" && s.actions == 3),
        format!("{:?}", script().map(|s| (s.name, s.actions))),
    );
    report.check("it was not cancelled", engine::DOWNLOADS_CANCELLED.load(Ordering::Relaxed) == cancelled_before, "");
    let leftovers = || {
        fs::read_dir(browser.work_root())
            .map(|d| d.filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().starts_with("caught-")).count())
            .unwrap_or(0)
    };
    report.check("the downloaded copy is removed", wait_for(5, || leftovers() == 0), leftovers());
    let _ = crate::haptics::haptics_tab_detach(app.clone(), app.state::<AppState>(), a);
    // A fresh page: Chromium holds back a second automatic download from the same one.
    let _ = browser::navigate(&app, a, &format!("{base}/"));
    wait_for(30, || loaded(a, "Selftest One"));
    engine::eval(&app, a, "location.href = '/get-script'; 1");
    report.check(
        "once caught, the next script download is cancelled again",
        wait_for(10, || engine::DOWNLOADS_CANCELLED.load(Ordering::Relaxed) > cancelled_before),
        "",
    );
    let _ = crate::haptics::haptics_set_prefs(app.clone(), app.state(), app.state::<AppState>(), crate::haptics::Prefs::default());
    let _ = fs::remove_dir_all(&folder);

    // Cycling and closing.
    browser::cycle(&app, true);
    report.check("cycle moves to another tab", browser.snapshot().active != Some(a), format!("{:?}", browser.snapshot().active));
    let before = browser.snapshot().tabs.len();
    browser::close_tab(&app, b);
    report.check("closing removes the tab", browser.snapshot().tabs.len() == before - 1, browser.snapshot().tabs.len());
    report.check("a closed tab has no page", engine::is_visible(&app, b).is_none(), "");

    // Requests to a listed host never leave the machine; other third-party requests do.
    let _ = browser::navigate(&app, a, &format!("{site_a}/blocktest"));
    report.check("page with an ad loads", wait_for(30, || loaded(a, "Selftest Block")), format!("{:?}", title_of(a)));
    report.check(
        "request to an unlisted third party is sent",
        wait_for(10, || !seen("site-b.localhost", "/ok.png").is_empty()),
        "",
    );
    thread::sleep(Duration::from_millis(500));
    report.check("request to a listed host is not sent", seen("ads.localhost", "/ad.js").is_empty(), "");
    let ran = engine::eval(&app, a, "String(window.adRan)");
    report.check("blocked script did not run", ran == "\"undefined\"", &ran);
    let blocked = || browser.snapshot().tabs.iter().find(|t| t.id == a).map(|t| t.blocked).unwrap_or(0);
    report.check("blocked requests are counted", wait_for(5, || blocked() == 1), blocked());
    let shown = |selector: &str| {
        engine::eval(&app, a, &format!("getComputedStyle(document.querySelector('{selector}')).display"))
    };
    report.check("a generic hiding rule hides its box", wait_for(10, || shown(".ad-banner") == "\"none\""), shown(".ad-banner"));
    report.check("a rule for this site hides its box", shown("#sponsor") == "\"none\"", shown("#sponsor"));
    report.check("the rest of the page is left alone", shown(".story") != "\"none\"", shown(".story"));

    // WebSockets never pass the request hook. The proxy refuses the connection of a listed host.
    socket(a, "ws-ok.localhost");
    report.check(
        "a WebSocket to an unlisted host is connected",
        wait_for(10, || !seen("ws-ok.localhost", "/socket").is_empty()),
        "",
    );
    let refused_before = net.gate().counts().1;
    socket(a, "ws-ads.localhost");
    socket(a, "slate-selftest.smartscreen.microsoft.com");
    thread::sleep(Duration::from_millis(1500));
    report.check("a WebSocket to a listed host is refused", seen("ws-ads.localhost", "/socket").is_empty(), "");
    report.check("the refusal is counted", net.gate().counts().1 > refused_before, format!("{:?}", net.gate().counts()));
    let service = net.gate().unvouched().contains(&("slate-selftest.smartscreen.microsoft.com".to_string(), Verdict::RefuseService));
    report.check("a WebSocket to a browser-engine service host is refused", service, "");

    // Names are looked up by the proxy. Windows could not have answered this one, and must not
    // have been asked.
    engine::eval(&app, a, &format!("fetch('http://dns.slate-selftest.test:{port}/ok.png', {{mode: 'no-cors'}}); 1"));
    report.check(
        "site names are looked up by the proxy, not by Windows",
        wait_for(10, || !seen("dns.slate-selftest.test", "/ok.png").is_empty()),
        "",
    );
    match std::process::Command::new("ipconfig").arg("/displaydns").output() {
        Ok(output) if output.status.success() => {
            let listed = String::from_utf8_lossy(&output.stdout).contains("slate-selftest.test");
            report.check("the name is not in Windows' list of recent lookups", !listed, "");
        }
        other => report.info("Windows' list of recent lookups could not be read", format!("{:?}", other.map(|o| o.status))),
    }

    // Another site sees only the origin of the page a request came from (Chromium's default);
    // the request hook cannot remove the header. The site itself still gets the full address.
    let cross = seen("site-b.localhost", "/ok.png");
    report.info("referrer sent to another site (cannot be removed at this layer)", format!("{cross:?}"));
    wait_for(5, || !seen("site-a.localhost", "/same.png").is_empty());
    let same = seen("site-a.localhost", "/same.png");
    report.check(
        "the referrer is still sent within a site",
        !same.is_empty() && same.iter().all(|r| r.starts_with(&site_a)),
        format!("{same:?}"),
    );
    let strict = engine::tracking_is_strict(&app, a);
    report.check("tracking prevention is strict", strict == Some(true), format!("{strict:?}"));

    // Blocking can be switched off for one site, and back on.
    report.check("blocking switched off for the site", browser::set_site_blocking(&app, a, false).is_ok(), "");
    report.check(
        "the site is listed as off",
        browser.full_snapshot().sites_off == vec!["site-a.localhost".to_string()],
        format!("{:?}", browser.full_snapshot().sites_off),
    );
    report.check(
        "with blocking off the listed host is requested",
        wait_for(15, || !seen("ads.localhost", "/ad.js").is_empty()),
        "",
    );
    wait_for(30, || loaded(a, "Selftest Block"));
    thread::sleep(Duration::from_millis(800));
    let ad_display = engine::eval(&app, a, "getComputedStyle(document.querySelector('.ad-banner')).display");
    report.check("with blocking off nothing is hidden", ad_display != "\"none\"", &ad_display);
    socket(a, "ws-ads.localhost");
    report.check(
        "with blocking off a WebSocket to a listed host is connected",
        wait_for(10, || !seen("ws-ads.localhost", "/socket").is_empty()),
        "",
    );
    report.check("blocking switched back on", browser::set_site_blocking(&app, a, true).is_ok(), "");
    report.check("no site is listed as off", browser.full_snapshot().sites_off.is_empty(), "");
    report.check(
        "blocking a tab with no site is refused",
        browser::set_site_blocking(&app, 9999, false).is_err(),
        "",
    );

    // A listed host is blocked as a sub-resource only: as the page itself it still loads.
    let _ = browser::navigate(&app, a, &format!("http://ads.localhost:{port}/two"));
    report.check("a listed host still loads as the page itself", wait_for(30, || loaded(a, "Selftest Two")), format!("{:?}", title_of(a)));

    // Plain HTTP to another machine is tried over HTTPS first; when that fails the user is asked.
    // The name cannot resolve, so both attempts fail without leaving this machine.
    let plain = "http://slate-selftest.invalid/";
    let warning = || browser.snapshot().tabs.iter().find(|t| t.id == a).and_then(|t| t.http_warning.clone());
    let _ = browser::navigate(&app, a, plain);
    report.check("failed secure load asks about plain HTTP", wait_for(30, || warning().as_deref() == Some(plain)), format!("{:?}", warning()));
    report.check("the host is still upgraded", browser.https_upgrade(plain).is_some(), "");
    report.check("continuing with HTTP is accepted", browser::allow_http(&app, a).is_ok(), "");
    report.check("the host is no longer upgraded", browser.https_upgrade(plain).is_none(), "");
    thread::sleep(Duration::from_secs(2));
    report.check("no second warning for an allowed host", warning().is_none(), format!("{:?}", warning()));
    report.check("local test hosts are never upgraded", browser.https_upgrade(&format!("{site_a}/")).is_none(), "");

    // Bad input.
    report.check("blank address is rejected", browser::navigate(&app, a, "  ").is_err(), "");
    report.check("unknown tab is rejected", browser::navigate(&app, 9999, "example.com").is_err(), "");

    // The working folder exists, is where it should be, and holds no page content.
    let work_dir = engine::work_dir();
    let inside = work_dir.as_ref().is_some_and(|d| d.starts_with(browser.work_root()) && d.is_dir());
    report.check("working folder is under the webview root", inside, format!("{work_dir:?}"));
    let (mut hits, mut unreadable) = (Vec::new(), Vec::new());
    if let Some(dir) = &work_dir {
        scan(dir, &mut hits, &mut unreadable);
    }
    report.check("no page text or cookie value on disk while open", hits.is_empty(), format!("{hits:?}"));
    // Files WebView2 holds open exclusively cannot be scanned; name them so the gap is visible.
    report.info("working-folder files that could not be read", unreadable.len());
    for path in &unreadable {
        let relative = work_dir.as_ref().and_then(|d| Path::new(path).strip_prefix(d).ok());
        report.info("  not read", relative.map(|p| p.display().to_string()).unwrap_or_else(|| path.clone()));
    }

    // Locking destroys everything.
    lockwatch::lock_app(&app, false);
    report.check("lock closes every tab", browser.snapshot().tabs.is_empty() && browser.snapshot().active.is_none(), "");
    report.check("lock closes the session", matches!(state.status(), Ok(None)), "");
    let gone = work_dir.as_ref().map(|d| wait_for(15, || !d.exists())).unwrap_or(false);
    report.check("working folder deleted after lock", gone, format!("{work_dir:?}"));

    // A second session gets a fresh, empty browser.
    report.check("second ephemeral session starts", state.start_ephemeral().is_ok(), "");
    report.check("allowed HTTP hosts are forgotten on lock", browser.https_upgrade("http://slate-selftest.invalid/").is_some(), "");
    let c = browser::open_tab(&app, Some(&format!("{base}/")), true).unwrap_or(0);
    report.check("page loads in the second session", wait_for(30, || loaded(c, "Selftest One")), format!("{:?}", title_of(c)));
    let second_dir = engine::work_dir();
    report.check("second session has a different working folder", second_dir.is_some() && second_dir != work_dir, format!("{second_dir:?}"));

    // While tabs are open WebView2 holds its cookie databases exclusively, so the scan above
    // could not read them. Close the tabs but keep the folder, then look inside everything.
    let kept = browser::on_main(&app, engine::close_all).flatten();
    report.check("tabs closed with the working folder kept", kept.is_some() && kept == second_dir, format!("{kept:?}"));
    if let Some(dir) = &kept {
        let mut dbs = Vec::new();
        cookie_dbs(dir, &mut dbs);
        let mut rows = Vec::new();
        for db in &dbs {
            wait_for(20, || fs::File::open(db).is_ok());
            let name = db.strip_prefix(dir).unwrap_or(db).display().to_string();
            rows.push((name, cookie_rows(db)));
        }
        report.check(
            "cookie databases on disk hold no cookies",
            !rows.is_empty() && rows.iter().all(|(_, count)| *count == Ok(0)),
            format!("{rows:?}"),
        );
        let (mut hits, mut unreadable) = (Vec::new(), Vec::new());
        wait_for(20, || {
            hits.clear();
            unreadable.clear();
            scan(dir, &mut hits, &mut unreadable);
            unreadable.is_empty()
        });
        report.check("every working-folder file readable after close", unreadable.is_empty(), format!("{unreadable:?}"));
        report.check("no page text or cookie value on disk after close", hits.is_empty(), format!("{hits:?}"));
        report.check("kept working folder deleted", wait_for(15, || fs::remove_dir_all(dir).is_ok() || !dir.exists()), "");
    }
    lockwatch::lock_app(&app, false);

    // A lock that lands while a tab is being opened must leave no page behind. The first
    // rounds race the lock against the open itself; the later ones land during creation.
    for delay_ms in [0u64, 0, 0, 5, 50, 300] {
        let started = state.start_ephemeral().is_ok();
        let racing = {
            let app = app.clone();
            let url = format!("{base}/");
            thread::spawn(move || {
                // What the `browser_open` command does.
                if app.state::<AppState>().with_session(|_| Ok(())).is_ok() {
                    let _ = browser::open_tab(&app, Some(&url), true);
                }
            })
        };
        thread::sleep(Duration::from_millis(delay_ms));
        lockwatch::lock_app(&app, false);
        let _ = racing.join();
        thread::sleep(Duration::from_millis(500));
        let live = engine::live_count();
        let listed = browser.snapshot().tabs.len();
        report.check(
            &format!("lock {delay_ms} ms into opening a tab leaves no page"),
            started && live == 0 && listed == 0 && matches!(state.status(), Ok(None)),
            format!("live pages={live} listed tabs={listed}"),
        );
        // Whatever survived a failed round must not leak into the next one.
        browser::shutdown(&app);
    }
    let emptied = wait_for(20, || fs::read_dir(browser.work_root()).map(|mut d| d.next().is_none()).unwrap_or(true));
    report.check("webview root is empty after the lock races", emptied, "");

    // A profile remembers logins across a lock; they are stored encrypted.
    let passcode = "selftest-passcode";
    report.check("session for creating a profile", state.start_ephemeral().is_ok(), "");
    report.check("profile created", state.create_profile(passcode).is_ok(), "");
    lockwatch::lock_app(&app, false);
    report.check("profile unlocks", state.unlock(passcode).is_ok(), "");
    // The launch screen's way in: pick a tile, then that profile's passcode; or the plus tile.
    lockwatch::lock_app(&app, false);
    let listed = state.profiles().unwrap_or_default();
    report.check("the launch screen lists the one profile", listed.len() == 1, format!("{}", listed.len()));
    let first = listed.first().cloned().unwrap_or_default();
    report.check("a picked profile refuses another passcode", state.unlock_profile(&first, "not-its-passcode").is_err(), "");
    let opened = state.unlock_profile(&first, passcode);
    report.check("a picked profile opens with its passcode", opened.as_ref().is_ok_and(|p| p.id == first && !p.ephemeral), "");
    lockwatch::lock_app(&app, false);
    report.check("the plus tile refuses a passcode already in use", state.create_and_open(passcode).is_err(), "");
    let made = state.create_and_open("selftest-second");
    report.check("the plus tile makes a profile and opens it", made.as_ref().is_ok_and(|p| p.id != first), "");
    let second = made.map(|p| p.id).unwrap_or_default();
    report.check("a new profile is listed after the older one", state.profiles().unwrap_or_default() == [first.clone(), second.clone()], "");
    let _ = state.delete_current_profile("selftest-second");
    report.check("the deleted profile leaves the list", state.profiles().unwrap_or_default() == [first], "");
    report.check("profile unlocks after the launch checks", state.unlock(passcode).is_ok(), "");
    // As the browser screen does on opening: until this has run, a save leaves the tab list alone.
    let _ = browser::restore_session(&app);
    let login =browser::open_tab(&app, Some(&format!("{base}/login")), true).unwrap_or(0);
    report.check("login page loads", wait_for(30, || loaded(login, "Selftest Login")), format!("{:?}", title_of(login)));
    let two = browser::open_tab(&app, Some(&format!("{base}/two")), false).unwrap_or(0);
    report.check("background tab loads", wait_for(30, || loaded(two, "Selftest Two")), format!("{:?}", title_of(two)));
    browser::save_session(&app, true);
    let stored = || state.with_session(|s| Ok(cookies::load(s.db(), 0)?)).unwrap_or_default();
    let names: Vec<String> = stored().into_iter().map(|c| c.name).collect();
    report.check(
        "a save stores every cookie of the profile",
        names.contains(&"sid".to_string()) && names.contains(&"keep".to_string()),
        format!("{names:?}"),
    );
    lockwatch::lock_app(&app, false);
    let (mut hits, mut unreadable) = (Vec::new(), Vec::new());
    wait_for(20, || {
        hits.clear();
        unreadable.clear();
        scan(browser.data_root(), &mut hits, &mut unreadable);
        unreadable.is_empty()
    });
    report.check("no cookie value readable on disk after lock", hits.is_empty(), format!("{hits:?}"));
    report.check("profile unlocks again", state.unlock(passcode).is_ok(), "");
    // The tabs come back: the active one loads, the other waits until it is shown.
    let restored = browser::restore_session(&app);
    let tabs = browser.snapshot().tabs;
    let listed: Vec<(String, String)> = tabs.iter().map(|t| (t.url.clone(), t.title.clone())).collect();
    report.check(
        "tabs are restored with their addresses and titles",
        restored.is_ok()
            && listed == vec![(format!("{base}/login"), "Selftest Login".to_string()), (format!("{base}/two"), "Selftest Two".to_string())],
        format!("{listed:?}"),
    );
    let (first, second) = (tabs.first().map(|t| t.id).unwrap_or(0), tabs.get(1).map(|t| t.id).unwrap_or(0));
    report.check("the tab that was active is active again", browser.snapshot().active == Some(first), format!("{:?}", browser.snapshot().active));
    report.check("only the active tab gets a page", wait_for(30, || engine::live_count() == 1), engine::live_count());
    // The restored tab reloads the login page. Its request was made before that page could set
    // anything, so a login cookie in it can only have come from the profile.
    wait_for(30, || loaded(first, "Selftest Login"));
    let sent = cookies_seen("127.0.0.1", "/login").last().cloned().unwrap_or_default();
    report.check("a restored tab's first request carries the saved login", sent.contains(&format!("sid={SID_CANARY}")), &sent);
    browser::activate_tab(&app, second);
    report.check("a restored tab loads when it is shown", wait_for(30, || engine::live_count() == 2 && loaded(second, "Selftest Two")), engine::live_count());
    // Pages are remembered once loaded, unless history is switched off.
    let visits = || state.with_session(|s| Ok(places::visit_count(s.db())?)).unwrap_or(0);
    let found = |text: &str| state.with_session(|s| Ok(places::suggest(s.db(), text, 5)?)).unwrap_or_default();
    report.check("loaded pages are in the history", wait_for(10, || visits() >= 2), visits());
    let two_url = format!("{base}/two");
    let titled = || found("Selftest Two");
    report.check(
        "a visit is stored with its title",
        wait_for(10, || titled().len() == 1 && titled()[0].url == two_url),
        format!("{:?}", titled()),
    );
    report.check("history switched off", browser::set_history_enabled(&app, false).is_ok(), "");
    let before = visits();
    let _ = browser::navigate(&app, second, &format!("{base}/perm"));
    wait_for(30, || loaded(second, "Selftest Perm"));
    thread::sleep(Duration::from_secs(1));
    report.check("nothing is recorded while history is off", visits() == before, visits());
    report.check("history switched on", browser::set_history_enabled(&app, true).is_ok(), "");
    report.check("history cleared", browser::clear_history(&app).is_ok() && visits() == 0, visits());
    let marks = browser::add_bookmark(&app, &format!("{base}/two"), "Two").map(|all| all.len());
    report.check("a bookmark is added", matches!(marks, Ok(1)), format!("{marks:?}"));
    report.check("only web pages can be bookmarked", browser::add_bookmark(&app, "about:blank", "x").is_err(), "");
    report.check("saved logins cleared", browser::clear_cookies(&app).is_ok(), "");
    let _ = browser::navigate(&app, second, &format!("{base}/whoami"));
    wait_for(30, || loaded(second, "Selftest Whoami"));
    let sent = cookies_seen("127.0.0.1", "/whoami").last().cloned().unwrap_or_default();
    report.check("after clearing, no login is sent", !sent.contains("sid="), &sent);
    let left = state.with_session(|s| Ok(cookies::load(s.db(), 0)?.len())).unwrap_or(99);
    report.check("after clearing, no login is stored", left == 0, left);
    let _ = browser::navigate(&app, second, &format!("{base}/login"));
    wait_for(30, || loaded(second, "Selftest Login"));
    let _ = browser::restore_session(&app);
    report.check("restoring twice adds nothing", browser.snapshot().tabs.len() == 2, browser.snapshot().tabs.len());
    let who = browser::open_tab(&app, Some(&format!("{base}/whoami")), true).unwrap_or(0);
    report.check("page loads after unlock", wait_for(30, || loaded(who, "Selftest Whoami")), format!("{:?}", title_of(who)));
    let sent = cookies_seen("127.0.0.1", "/whoami").last().cloned().unwrap_or_default();
    report.check(
        "the saved login is sent with the first request after unlock",
        sent.contains(&format!("sid={SID_CANARY}")) && sent.contains("keep=yes"),
        &sent,
    );
    let visible = engine::eval(&app, who, "document.cookie");
    report.check("a restored HttpOnly cookie is still hidden from scripts", !visible.contains(SID_CANARY), &visible);
    lockwatch::lock_app(&app, false);
    report.check("profile unlocks a third time", state.unlock(passcode).is_ok(), "");
    let kept = browser::bookmarks(&app).unwrap_or_default();
    report.check("bookmarks survive a lock", kept.len() == 1 && kept[0].title == "Two", format!("{kept:?}"));
    lockwatch::lock_app(&app, false);
    // That session never put its tabs back, so its lock must not have replaced the saved list.
    report.check("profile unlocks a fourth time", state.unlock(passcode).is_ok(), "");
    let _ = browser::restore_session(&app);
    let kept_tabs: Vec<String> = browser.snapshot().tabs.iter().map(|t| t.url.clone()).filter(|url| !url.is_empty()).collect();
    report.check("a save before the tabs are restored keeps the saved tabs", kept_tabs.len() == 3, format!("{kept_tabs:?}"));
    lockwatch::lock_app(&app, false);

    // An ephemeral session gets none of it.
    report.check("ephemeral session after the profile", state.start_ephemeral().is_ok(), "");
    let _ = browser::restore_session(&app);
    let fresh = browser.snapshot().tabs;
    report.check("an ephemeral session starts with one blank tab", fresh.len() == 1 && fresh[0].url.is_empty(), format!("{}", fresh.len()));
    let e = browser::open_tab(&app, Some(&format!("{base}/whoami")), true).unwrap_or(0);
    wait_for(30, || loaded(e, "Selftest Whoami"));
    let sent = cookies_seen("127.0.0.1", "/whoami").last().cloned().unwrap_or_default();
    report.check("an ephemeral session receives no saved login", !sent.contains("sid="), &sent);
    // Downloads, the library and phone access run in the profile: phones pair only with one.
    lockwatch::lock_app(&app, false);
    report.check("profile unlocks for the downloads", state.unlock(passcode).is_ok(), "");
    let _ = browser::restore_session(&app);
    capture_checks(&app, &mut report, port);
    report.check("ephemeral session after the downloads", state.start_ephemeral().is_ok(), "");
    let refused = crate::sync::sharing_start(app.clone(), app.state(), app.state());
    report.check("an ephemeral session cannot switch phone access on", matches!(refused, Err(crate::error::AppError::Ephemeral)), format!("{:?}", refused.map(|s| s.on)));
    let _ = browser::restore_session(&app);
    let again = browser::open_tab(&app, Some(&format!("{base}/whoami")), true).unwrap_or(0);
    wait_for(30, || loaded(again, "Selftest Whoami"));
    // Opt-in checks that need the internet. Last, because they replace the test rules.
    if std::env::var_os("SLATE_SELFTEST_ONLINE").is_some() {
        let real = net.resolver().resolve("example.com");
        report.check("a real lookup over HTTPS answers", real.is_ok(), format!("{real:?}"));
        let site = browser::open_tab(&app, Some("https://example.com/"), true).unwrap_or(0);
        report.check("a real site loads through the proxy", wait_for(30, || loaded(site, "Example Domain")), format!("{:?}", title_of(site)));
        // Every search engine on offer answers a search typed into the address bar.
        let before = state.settings();
        for (engine, prefix) in crate::browser::policy::SEARCH_ENGINES {
            let _ = state.update_settings(crate::settings::Settings { search: engine.to_string(), ..state.settings() });
            let tab = browser::open_tab(&app, None, true).unwrap_or(0);
            let went = browser::navigate(&app, tab, "slate selftest").is_ok();
            let done = wait_for(30, || {
                browser.snapshot().tabs.iter().any(|t| t.id == tab && !t.loading && !t.title.is_empty() && !t.title.to_lowercase().contains("captcha") && t.url.starts_with(prefix.split("?").next().unwrap_or(prefix)))
            });
            let shown = browser.snapshot().tabs.iter().find(|t| t.id == tab).map(|t| (t.url.clone(), t.title.clone()));
            report.check(&format!("a search with {engine} loads through the proxy"), went && done, format!("{shown:?}"));
            browser::close_tab(&app, tab);
        }
        let _ = state.update_settings(before);
        let updated = browser::update_lists(&app);
        report.check("the filter lists update through the proxy", updated.is_ok(), format!("{updated:?}"));
    }
    let mut unvouched: Vec<String> = net.gate().unvouched().into_iter().map(|(host, verdict)| format!("{host} {verdict:?}")).collect();
    unvouched.sort();
    unvouched.dedup();
    report.info("connections no page request asked for", format!("{unvouched:?}"));
    report.info("refused (engine services, listed hosts)", format!("{:?}", net.gate().counts()));
    report.info("lookups that could not reach the provider", net.resolver().failures());
    let vouched = net.gate().vouched();
    lockwatch::lock_app(&app, false);
    report.check(
        "locking forgets which hosts pages asked for",
        vouched > 0 && net.gate().vouched() == 0,
        format!("{vouched} -> {}", net.gate().vouched()),
    );

    report.lines.push(if report.failed { "RESULT FAIL".into() } else { "RESULT PASS".into() });
    let _ = fs::write(std::env::temp_dir().join("slate-selftest.log"), report.lines.join("\r\n"));
    app.exit(if report.failed { 1 } else { 0 });
}
