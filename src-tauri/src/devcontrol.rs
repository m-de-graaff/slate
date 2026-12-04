//! Temporary, for development only: a control channel so a developer's tools can drive the
//! app while it runs: list and open tabs, run a script in a page, and see what looking for
//! scripts online finds and says. Never in release builds; in a dev build only when started
//! with `SLATE_DEVCONTROL=1`. It listens on 127.0.0.1 only, and every request must carry the
//! random token written with the port to `%TEMP%\slate-devcontrol.txt`.
//!
//! It never hands out cookies or the vault's contents; lookups run inside the app, with the
//! sign-in the app's browser holds.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rand::RngCore;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::browser::{self, Browser};
use crate::state::AppState;

pub fn start(app: AppHandle) {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else { return };
    let Ok(port) = listener.local_addr().map(|a| a.port()) else { return };
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    let token = hex::encode(bytes);
    let file = std::env::temp_dir().join("slate-devcontrol.txt");
    if std::fs::write(&file, format!("{port}\n{token}\n")).is_err() {
        return;
    }
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (app, token) = (app.clone(), token.clone());
            thread::spawn(move || {
                let _ = serve(&app, &token, stream);
            });
        }
    });
}

fn serve(app: &AppHandle, token: &str, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let (mut length, mut given) = (0usize, String::new());
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0).min(1 << 20),
                "x-token" => given = value.trim().to_string(),
                _ => {}
            }
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let body = String::from_utf8_lossy(&body).into_owned();
    let (status, answer) = if given != token {
        ("403 Forbidden", json!({ "error": "token" }))
    } else {
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        match handle(app, &method, path, query, &body) {
            Ok(value) => ("200 OK", value),
            Err(e) => ("400 Bad Request", json!({ "error": e })),
        }
    };
    let text = answer.to_string();
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len())?;
    stream.flush()
}

fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| pair.strip_prefix(name).and_then(|rest| rest.strip_prefix('=')))
}

fn tab_of(app: &AppHandle, query: &str) -> Result<u32, String> {
    match param(query, "tab") {
        Some(tab) => tab.parse().map_err(|_| "tab must be a number".to_string()),
        None => browser::active_tab(app).ok_or_else(|| "no tab is open".to_string()),
    }
}

fn handle(app: &AppHandle, method: &str, path: &str, query: &str, body: &str) -> Result<Value, String> {
    let unlocked = app.state::<AppState>().with_session(|_| Ok(())).is_ok();
    match (method, path) {
        ("GET", "/status") => Ok(json!({ "unlocked": unlocked, "active": browser::active_tab(app) })),
        // As the window's close button: lock, save, exit.
        ("POST", "/close") => {
            let window = app.get_webview_window("main").ok_or_else(|| "no window".to_string())?;
            window.close().map_err(|e| e.to_string())?;
            Ok(json!({ "closing": true }))
        }
        _ if !unlocked => Err("the app is locked".to_string()),
        ("GET", "/tabs") => Ok(json!(app.state::<Browser>().snapshot())),
        ("POST", "/open") => browser::open_tab(app, Some(body.trim()), true).map(|id| json!({ "tab": id })).map_err(|e| e.to_string()),
        ("POST", "/navigate") => {
            let tab = tab_of(app, query)?;
            browser::navigate(app, tab, body.trim()).map(|_| json!({ "tab": tab })).map_err(|e| e.to_string())
        }
        ("POST", "/eval") => {
            let tab = tab_of(app, query)?;
            let (tx, rx) = mpsc::channel();
            browser::run_script(app, tab, body.to_string(), move |result| {
                let _ = tx.send(result);
            });
            let result = rx.recv_timeout(Duration::from_secs(20)).map_err(|_| "no answer from the page".to_string())?;
            Ok(json!({ "result": result.and_then(|r| serde_json::from_str::<Value>(&r).ok()) }))
        }
        ("GET", "/report") => Ok(crate::haptics::dev_report(app, tab_of(app, query)?)),
        // The body: the title, and on a second line the video's page if there is one.
        ("POST", "/lookup") => {
            let mut lines = body.lines();
            let title = lines.next().unwrap_or("").trim();
            let page = lines.next().map(str::trim).filter(|p| !p.is_empty());
            Ok(crate::haptics::dev_lookup(app, title, page, param(query, "thorough") != Some("0")))
        }
        ("POST", "/clear") => {
            crate::haptics::dev_forget(app);
            Ok(json!({ "cleared": true }))
        }
        _ => Err(format!("unknown: {method} {path}")),
    }
}
