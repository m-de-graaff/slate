//! Fetching a stream's playlist and pieces through the app's proxy, with the cookies, referrer
//! and user agent the site expects. ffmpeg fetches HLS pieces one after another, each a new
//! round trip through the proxy; fetching several at once is what makes saving fast.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::Duration;

use super::ffmpeg::Input;

/// Pieces fetched at the same time.
pub const WORKERS: usize = 6;
/// How far fetching may run ahead of writing, in pieces. Bounds what is held in memory.
const WINDOW: usize = 18;
const ATTEMPTS: u32 = 4;
/// A piece larger than this is not a piece.
const MAX_PIECE: u64 = 512 * 1024 * 1024;

pub fn agent(proxy_url: &str) -> Option<ureq::Agent> {
    let proxy = ureq::Proxy::new(proxy_url).ok()?;
    let config = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(120)))
        .build();
    Some(config.into())
}

/// Why a fetch failed, as a job's error code.
fn code_of(error: &ureq::Error) -> &'static str {
    match error {
        ureq::Error::StatusCode(401 | 403) => "refused",
        ureq::Error::StatusCode(404 | 410) => "not_found",
        _ => "network",
    }
}

fn worth_retrying(error: &ureq::Error) -> bool {
    !matches!(error, ureq::Error::StatusCode(400..=499))
}

fn get_once(agent: &ureq::Agent, url: &str, input: &Input) -> Result<Vec<u8>, ureq::Error> {
    let mut request = agent.get(url);
    if let Some(referer) = &input.referer {
        request = request.header("Referer", referer.as_str());
    }
    if let Some(agent_name) = &input.user_agent {
        request = request.header("User-Agent", agent_name.as_str());
    }
    if let Some(cookies) = &input.cookies {
        request = request.header("Cookie", cookies.as_str());
    }
    request.call()?.body_mut().with_config().limit(MAX_PIECE).read_to_vec()
}

/// Fetches `url`, trying again a few times when the network or the server stumbles.
pub fn get(agent: &ureq::Agent, url: &str, input: &Input, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<u8>, &'static str> {
    let mut wait = Duration::from_millis(400);
    for attempt in 1..=ATTEMPTS {
        match get_once(agent, url, input) {
            Ok(bytes) => return Ok(bytes),
            Err(error) if attempt == ATTEMPTS || !worth_retrying(&error) => return Err(code_of(&error)),
            Err(_) => {}
        }
        if stop() {
            return Err("failed");
        }
        thread::sleep(wait);
        wait *= 2;
    }
    Err("network")
}

pub fn text(agent: &ureq::Agent, url: &str, input: &Input, stop: &(dyn Fn() -> bool + Sync)) -> Result<String, &'static str> {
    get(agent, url, input, stop).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

struct State {
    next: usize,
    written: usize,
    ready: BTreeMap<usize, Vec<u8>>,
    failed: Option<&'static str>,
}

/// Fetches `urls` several at a time and writes them to `out` in order. Stops at the first
/// piece that cannot be had, when `out` stops taking them, or when `stop` says so.
pub fn pieces(
    agent: &ureq::Agent,
    urls: &[String],
    input: &Input,
    out: &mut dyn Write,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<(), &'static str> {
    let state = Mutex::new(State { next: 0, written: 0, ready: BTreeMap::new(), failed: None });
    let changed = Condvar::new();
    let lock = || state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let fail = |code: &'static str| {
        lock().failed.get_or_insert(code);
        changed.notify_all();
    };

    thread::scope(|scope| {
        for _ in 0..WORKERS.min(urls.len()) {
            scope.spawn(|| loop {
                let index = {
                    let mut now = lock();
                    loop {
                        if now.failed.is_some() || now.next >= urls.len() || stop() {
                            return;
                        }
                        if now.next < now.written + WINDOW {
                            now.next += 1;
                            break now.next - 1;
                        }
                        now = changed.wait_timeout(now, Duration::from_millis(200)).unwrap_or_else(|p| p.into_inner()).0;
                    }
                };
                match get(agent, &urls[index], input, stop) {
                    Ok(bytes) => {
                        lock().ready.insert(index, bytes);
                        changed.notify_all();
                    }
                    Err(code) => {
                        fail(code);
                        return;
                    }
                }
            });
        }

        for index in 0..urls.len() {
            let piece = {
                let mut now = lock();
                loop {
                    if let Some(piece) = now.ready.remove(&index) {
                        now.written = index + 1;
                        break piece;
                    }
                    if let Some(code) = now.failed {
                        return Err(code);
                    }
                    if stop() {
                        drop(now);
                        fail("failed");
                        return Err("failed");
                    }
                    now = changed.wait_timeout(now, Duration::from_millis(200)).unwrap_or_else(|p| p.into_inner()).0;
                }
            };
            changed.notify_all();
            if out.write_all(&piece).is_err() {
                // ffmpeg stopped reading: it failed, and says why on its own.
                fail("failed");
                return Err("failed");
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A tiny server: `/p/N` answers `N;` after a delay that makes later pieces come back
    /// first, `/missing` answers 404. Counts how many requests are open at once.
    fn serve() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (open, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let seen = most.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (open, most) = (open.clone(), most.clone());
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut first = String::new();
                    reader.read_line(&mut first).unwrap();
                    let mut line = String::new();
                    while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                        line.clear();
                    }
                    let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                    let now = open.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    let reply = if let Some(n) = path.strip_prefix("/p/") {
                        let n: u64 = n.parse().unwrap();
                        thread::sleep(Duration::from_millis(80 - (n % 4) * 20));
                        let body = format!("{n};");
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    };
                    open.fetch_sub(1, Ordering::SeqCst);
                    let mut stream = stream;
                    let _ = stream.write_all(reply.as_bytes());
                    let mut rest = Vec::new();
                    let _ = reader.read_to_end(&mut rest);
                });
            }
        });
        (base, seen)
    }

    fn plain_agent() -> ureq::Agent {
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).build().into()
    }

    #[test]
    fn pieces_arrive_in_order_though_fetched_at_once() {
        let (base, most) = serve();
        let urls: Vec<String> = (0..30).map(|n| format!("{base}/p/{n}")).collect();
        let mut out = Vec::new();
        pieces(&plain_agent(), &urls, &Input::default(), &mut out, &|| false).unwrap();
        let expected: String = (0..30).map(|n| format!("{n};")).collect();
        assert_eq!(String::from_utf8(out).unwrap(), expected);
        assert!(most.load(Ordering::SeqCst) > 1, "more than one piece was fetched at a time");
    }

    #[test]
    fn a_missing_piece_fails_the_whole() {
        let (base, _) = serve();
        let mut urls: Vec<String> = (0..10).map(|n| format!("{base}/p/{n}")).collect();
        urls[4] = format!("{base}/missing");
        let mut out = Vec::new();
        assert_eq!(pieces(&plain_agent(), &urls, &Input::default(), &mut out, &|| false), Err("not_found"));
        assert!(!String::from_utf8(out).unwrap().contains("4;"));
    }

    #[test]
    fn stopping_ends_it() {
        let (base, _) = serve();
        let urls: Vec<String> = (0..200).map(|n| format!("{base}/p/{n}")).collect();
        let mut out = Vec::new();
        assert_eq!(pieces(&plain_agent(), &urls, &Input::default(), &mut out, &|| true), Err("failed"));
    }
}
