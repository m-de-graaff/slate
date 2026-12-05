//! Extensions on the desktop: installing them, serving their pages, and answering what those
//! pages ask for. The packages, their permissions and their storage are `slate_core::extensions`.
//!
//! An extension's page cannot call the app. It messages the app's window, which passes the
//! request on as `extension_call` with the id of the frame it came from. Everything is checked
//! here against the permissions of that extension: the window is not the boundary.

pub mod bluetooth;
pub mod files;
pub mod serve;
pub mod socket;
pub mod stored;
pub mod video;

use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use slate_core::extensions::{self, Change, ExtError, Installed, Manifest, Permission};
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::AppError;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

/// The most redirects one fetch follows.
const MAX_HOPS: usize = 5;
const MAX_BODY_SENT: usize = 1024 * 1024;
const DEFAULT_ANSWER: u64 = 4 * 1024 * 1024;
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

#[tauri::command]
pub fn extensions_list(app: AppHandle) -> CmdResult<Vec<Installed>> {
    app.state::<AppState>().with_session(|session| Ok(extensions::list(session.db())?))
}

/// One extension in a file the user picked, and what installing it would change.
#[derive(Serialize)]
pub struct Offered {
    manifest: Manifest,
    sha256: String,
    change: Change,
}

fn packages(bytes: &[u8]) -> Result<Vec<extensions::Package>, ExtError> {
    if extensions::is_marketplace(bytes) {
        extensions::read_marketplace(bytes)
    } else {
        Ok(vec![extensions::read_package(bytes)?])
    }
}

fn raw<'a>(request: &'a Request<'_>) -> CmdResult<&'a [u8]> {
    match request.body() {
        InvokeBody::Raw(bytes) => Ok(bytes),
        InvokeBody::Json(_) => Err(AppError::BadExtension),
    }
}

/// Reads a `.slate` file (the request's body) without installing anything: what it holds and
/// what each extension asks for, for the user to approve.
#[tauri::command]
pub fn extension_inspect(app: AppHandle, request: Request<'_>) -> CmdResult<Vec<Offered>> {
    let packages = packages(raw(&request)?)?;
    app.state::<AppState>().with_session(|session| {
        let mut offered = Vec::new();
        for package in packages {
            let mut change = extensions::change(session.db(), &package.manifest)?;
            // What the same file brings along is not missing.
            change.missing.retain(|need| !offered.iter().any(|known: &Offered| known.manifest.id == *need));
            offered.push(Offered { change, sha256: package.sha256, manifest: package.manifest });
        }
        Ok(offered)
    })
}

/// Installs every extension in a `.slate` file (the request's body), which the user approved
/// as `extension_inspect` showed it.
#[tauri::command]
pub fn extension_install(app: AppHandle, request: Request<'_>) -> CmdResult<Vec<Installed>> {
    let packages = packages(raw(&request)?)?;
    let now = crate::browser::unix_now();
    // A new version starts with nothing the old one held.
    for package in &packages {
        stop(&app, &package.manifest.id);
    }
    app.state::<AppState>().with_session(|session| {
        for package in &packages {
            extensions::install(session.db(), package, "file", now)?;
        }
        Ok(extensions::list(session.db())?)
    })
}

#[tauri::command]
pub fn extension_remove(app: AppHandle, id: String) -> CmdResult<Vec<Installed>> {
    stop(&app, &id);
    app.state::<AppState>().with_session(|session| {
        extensions::remove(session.db(), &id)?;
        Ok(extensions::list(session.db())?)
    })
}

#[tauri::command]
pub fn extension_set_enabled(app: AppHandle, id: String, enabled: bool) -> CmdResult<Vec<Installed>> {
    if !enabled {
        stop(&app, &id);
    }
    app.state::<AppState>().with_session(|session| {
        extensions::set_enabled(session.db(), &id, enabled)?;
        Ok(extensions::list(session.db())?)
    })
}

/// What a page of extension `id` asked for. The app's window names the extension by the frame
/// the message came from; nothing the page says about itself is believed.
#[tauri::command]
pub async fn extension_call(app: AppHandle, id: String, method: String, args: Value) -> CmdResult<Value> {
    tauri::async_runtime::spawn_blocking(move || call(&app, &id, &method, &args))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, AppError> {
    args.get(name).and_then(Value::as_str).ok_or(AppError::NotAllowed)
}

/// The app's clock: milliseconds since it was first asked. What extensions time their work
/// against, because a page's own timers are not to be trusted.
pub fn host_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0
}

fn call(app: &AppHandle, id: &str, method: &str, args: &Value) -> CmdResult<Value> {
    let state = app.state::<AppState>();
    let ext = state.with_session(|session| Ok(extensions::running(session.db(), id)?))?;
    match method {
        "time.now" => Ok(json!((host_ms() * 10.0).round() / 10.0)),
        "storage.get" => state.with_session(|session| Ok(json!(extensions::data_get(session.db(), id, text(args, "key")?)?))),
        "storage.set" => state.with_session(|session| {
            extensions::data_set(session.db(), id, text(args, "key")?, text(args, "value")?)?;
            Ok(Value::Null)
        }),
        "storage.remove" => state.with_session(|session| {
            extensions::data_remove(session.db(), id, text(args, "key")?)?;
            Ok(Value::Null)
        }),
        "storage.keys" => state.with_session(|session| Ok(json!(extensions::data_keys(session.db(), id)?))),
        "net.fetch" => {
            let asked = Asked::read(args)?;
            let proxy_url = app.state::<crate::net::Net>().proxy_url();
            // Read once for the whole fetch, and only if the page asked to be the user.
            let cookies = if asked.as_user { crate::browser::session_cookies(app).unwrap_or_default() } else { Vec::new() };
            let agent = if asked.as_user { crate::capture::user_agent() } else { None };
            let now = crate::browser::unix_now();
            let reply = fetch(&ext.manifest, &asked, |url| crate::capture::detect::cookies_for(&cookies, url, now), |hop| send(&proxy_url, hop, agent.as_deref()))?;
            Ok(json!({ "status": reply.status, "body": reply.body }))
        }
        "cookies.names" => {
            let host = text(args, "host")?;
            if !ext.manifest.allows(&Permission::Cookies(host.to_string())) {
                return Err(AppError::NotAllowed);
            }
            let now = crate::browser::unix_now();
            let mut names: Vec<String> = crate::browser::session_cookies(app)
                .unwrap_or_default()
                .into_iter()
                .filter(|c| cookie_is_for(&c.domain, host) && c.expires.is_none_or(|at| at > now))
                .map(|c| c.name)
                .collect();
            names.sort();
            names.dedup();
            Ok(json!(names))
        }
        "tabs.open" => {
            let url = text(args, "url")?;
            extensions::net_host(&ext.manifest, url)?;
            crate::browser::open_tab(app, Some(url), true)?;
            Ok(Value::Null)
        }
        // The blocks: each checks its own permission first. See `extensions/api/slate.d.ts`.
        _ if method.starts_with("bluetooth.") => bluetooth::call(app, &ext, method, args),
        _ if method.starts_with("video.") => video::call(app, &ext, method, args),
        _ if method.starts_with("socket.") => socket::call(app, &ext, method, args),
        _ if method.starts_with("stored.") => stored::call(app, &ext, method, args),
        _ if method.starts_with("files.") => files::call(app, &ext, method, args),
        _ => Err(AppError::NotAllowed),
    }
}

/// Tells the pages of extension `id` that `name` happened. The app's window passes it on to
/// that extension's frames only (`host.ts`); a page hears it with `slate.on(name, …)`.
pub fn emit(app: &AppHandle, id: &str, name: &str, data: Value) {
    let _ = app.emit("extension-event", json!({ "id": id, "name": name, "data": data }));
}

/// Lets go of everything the blocks hold for extension `id` (devices, sockets, what it
/// follows): when it is switched off, removed or replaced by another version.
pub fn stop(app: &AppHandle, id: &str) {
    bluetooth::stop(app, Some(id));
    socket::stop(app, Some(id));
    video::stop(app, Some(id));
    files::stop(app, Some(id));
}

/// The same for every extension. On lock and panic, before the session closes.
pub fn shut(app: &AppHandle) {
    bluetooth::stop(app, None);
    socket::stop(app, None);
    video::stop(app, None);
    files::stop(app, None);
}

/// True if a cookie kept for `domain` (with a leading dot when it covers subdomains, as
/// WebView2 writes it) goes to `host`.
fn cookie_is_for(domain: &str, host: &str) -> bool {
    let domain = domain.to_ascii_lowercase();
    match domain.strip_prefix('.') {
        Some(parent) => host == parent || host.ends_with(&domain),
        None => host == domain,
    }
}

/// A fetch as a page asked for it, checked for shape. Whether it may go where it asks is
/// decided hop by hop, in `fetch`.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    url: String,
    post: bool,
    accept: Option<String>,
    content_type: Option<String>,
    body: Option<String>,
    as_user: bool,
    max_bytes: u64,
}

impl Asked {
    fn read(args: &Value) -> Result<Self, AppError> {
        let post = match args.get("method").and_then(Value::as_str).unwrap_or("GET") {
            "GET" => false,
            "POST" => true,
            _ => return Err(AppError::NotAllowed),
        };
        // Only these two headers are a page's to set, and never with a line break in them.
        let header = |name: &str| -> Result<Option<String>, AppError> {
            let Some(headers) = args.get("headers").and_then(Value::as_object) else { return Ok(None) };
            let Some((_, value)) = headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)) else { return Ok(None) };
            let value = value.as_str().ok_or(AppError::NotAllowed)?;
            if value.len() > 200 || value.chars().any(|c| c.is_control()) {
                return Err(AppError::NotAllowed);
            }
            Ok(Some(value.to_string()))
        };
        let body = args.get("body").and_then(Value::as_str).map(str::to_string);
        if body.as_ref().is_some_and(|b| b.len() > MAX_BODY_SENT) || (body.is_some() && !post) {
            return Err(AppError::NotAllowed);
        }
        Ok(Self {
            url: text(args, "url")?.to_string(),
            post,
            accept: header("accept")?,
            content_type: header("content-type")?,
            body,
            as_user: args.get("asUser").and_then(Value::as_bool).unwrap_or(false),
            max_bytes: args.get("maxBytes").and_then(Value::as_u64).unwrap_or(DEFAULT_ANSWER).clamp(1, MAX_ANSWER),
        })
    }
}

/// One request of a fetch, as it goes out.
#[derive(Clone, Debug, PartialEq)]
pub struct Hop {
    url: String,
    post: bool,
    accept: Option<String>,
    content_type: Option<String>,
    body: Option<String>,
    cookie: Option<String>,
    max_bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    status: u16,
    /// Where a redirect points, as the site wrote it.
    location: Option<String>,
    body: String,
}

/// Carries out `asked` for an extension with `manifest`, sending each request with `send`.
/// Redirects are followed here, not by the HTTP client, so that every hop is checked: a
/// permitted site cannot send the extension, or the user's cookies, on to one that is not.
fn fetch(manifest: &Manifest, asked: &Asked, cookies_for: impl Fn(&str) -> Option<String>, send: impl Fn(&Hop) -> Result<Reply, AppError>) -> Result<Reply, AppError> {
    let mut hop = Hop {
        url: asked.url.clone(),
        post: asked.post,
        accept: asked.accept.clone(),
        content_type: asked.content_type.clone(),
        body: asked.body.clone(),
        cookie: None,
        max_bytes: asked.max_bytes,
    };
    let mut first = true;
    for _ in 0..=MAX_HOPS {
        let host = extensions::net_host(manifest, &hop.url)?;
        hop.cookie = None;
        if asked.as_user {
            let may = manifest.allows(&Permission::Cookies(host));
            // The address the page asked for must be one it may be the user on. A redirect on
            // to a site it may reach but not be the user on (a file store) goes without cookies.
            if !may && first {
                return Err(AppError::NotAllowed);
            }
            if may {
                hop.cookie = cookies_for(&hop.url);
            }
        }
        first = false;
        let reply = send(&hop)?;
        let next = match (reply.status, &reply.location) {
            (301 | 302 | 303 | 307 | 308, Some(location)) => url::Url::parse(&hop.url).and_then(|base| base.join(location)).map_err(|_| AppError::UpdateFailed)?,
            _ => return Ok(reply),
        };
        hop.url = next.to_string();
        // As browsers do: these turn a POST into a GET.
        if matches!(reply.status, 301 | 302 | 303) {
            hop.post = false;
            hop.body = None;
            hop.content_type = None;
        }
    }
    Err(AppError::UpdateFailed)
}

/// Sends one request through the app's proxy, as every tab's requests go.
fn send(proxy_url: &str, hop: &Hop, user_agent: Option<&str>) -> Result<Reply, AppError> {
    let failed = |_| AppError::UpdateFailed;
    let proxy = ureq::Proxy::new(proxy_url).map_err(|e| AppError::Internal(e.to_string()))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .timeout_global(Some(Duration::from_secs(20)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .into();
    macro_rules! with_headers {
        ($request:expr) => {{
            let mut request = $request;
            if let Some(accept) = &hop.accept {
                request = request.header("Accept", accept);
            }
            if let Some(cookie) = &hop.cookie {
                request = request.header("Cookie", cookie);
            }
            if let Some(user_agent) = user_agent {
                request = request.header("User-Agent", user_agent);
            }
            request
        }};
    }
    let mut response = if hop.post {
        let mut request = with_headers!(agent.post(&hop.url));
        if let Some(kind) = &hop.content_type {
            request = request.header("Content-Type", kind);
        }
        request.send(hop.body.as_deref().unwrap_or("")).map_err(failed)?
    } else {
        with_headers!(agent.get(&hop.url)).call().map_err(failed)?
    };
    let status = response.status().as_u16();
    let location = response.headers().get("location").and_then(|value| value.to_str().ok()).map(str::to_string);
    let bytes = response.body_mut().with_config().limit(hop.max_bytes).read_to_vec().map_err(failed)?;
    Ok(Reply { status, location, body: String::from_utf8_lossy(&bytes).into_owned() })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn manifest(permissions: &[&str]) -> Manifest {
        extensions::parse_manifest(&json!({ "manifest": 1, "id": "probe", "name": "Probe", "version": "1", "permissions": permissions }).to_string()).unwrap()
    }

    fn asked(args: Value) -> Asked {
        Asked::read(&args).unwrap()
    }

    fn ok(body: &str) -> Reply {
        Reply { status: 200, location: None, body: body.into() }
    }

    fn to(status: u16, location: &str) -> Reply {
        Reply { status, location: Some(location.into()), body: String::new() }
    }

    #[test]
    fn a_fetch_goes_only_where_the_extension_may() {
        let sent = RefCell::new(Vec::new());
        let send = |hop: &Hop| {
            sent.borrow_mut().push(hop.url.clone());
            Ok(ok("fine"))
        };
        let m = manifest(&["net:example.com"]);
        assert_eq!(fetch(&m, &asked(json!({ "url": "https://example.com/a" })), |_| None, send).unwrap().body, "fine");
        assert!(matches!(fetch(&m, &asked(json!({ "url": "https://other.com/a" })), |_| None, send), Err(AppError::NotAllowed)));
        assert!(matches!(fetch(&m, &asked(json!({ "url": "http://example.com/a" })), |_| None, send), Err(AppError::NotAllowed)));
        assert_eq!(*sent.borrow(), ["https://example.com/a"], "nothing is sent for a refused address");
    }

    #[test]
    fn a_redirect_off_the_permitted_sites_is_not_followed() {
        let sent = RefCell::new(Vec::new());
        let send = |hop: &Hop| {
            sent.borrow_mut().push(hop.url.clone());
            Ok(match hop.url.as_str() {
                "https://example.com/start" => to(302, "/next"),
                "https://example.com/next" => to(302, "https://evil.com/take?secret=1"),
                _ => ok("reached"),
            })
        };
        let m = manifest(&["net:example.com"]);
        assert!(matches!(fetch(&m, &asked(json!({ "url": "https://example.com/start" })), |_| None, send), Err(AppError::NotAllowed)));
        assert_eq!(*sent.borrow(), ["https://example.com/start", "https://example.com/next"]);
    }

    #[test]
    fn redirects_between_permitted_sites_are_followed_and_end_somewhere() {
        let m = manifest(&["net:example.com", "net:cdn.example.net"]);
        let send = |hop: &Hop| Ok(if hop.url == "https://example.com/file" { to(307, "https://cdn.example.net/f") } else { ok("the file") });
        assert_eq!(fetch(&m, &asked(json!({ "url": "https://example.com/file" })), |_| None, send).unwrap().body, "the file");
        let forever = |_: &Hop| Ok(to(302, "https://example.com/again"));
        assert!(fetch(&m, &asked(json!({ "url": "https://example.com/again" })), |_| None, forever).is_err());
    }

    #[test]
    fn the_users_cookies_go_only_with_the_permission_and_only_to_that_site() {
        let cookies = |url: &str| Some(format!("session-for={url}"));
        let seen = RefCell::new(Vec::new());
        let send = |hop: &Hop| {
            seen.borrow_mut().push((hop.url.clone(), hop.cookie.clone()));
            Ok(if hop.url == "https://example.com/a" { to(302, "https://cdn.example.net/b") } else { ok("") })
        };
        // Without asking to be the user, no cookies, whatever the permissions.
        let both = manifest(&["net:example.com", "cookies:example.com", "net:cdn.example.net"]);
        fetch(&both, &asked(json!({ "url": "https://example.com/x" })), cookies, send).unwrap();
        assert_eq!(seen.borrow()[0].1, None);
        // Asking without the permission is refused before anything is sent.
        seen.borrow_mut().clear();
        let net_only = manifest(&["net:example.com"]);
        assert!(matches!(fetch(&net_only, &asked(json!({ "url": "https://example.com/x", "asUser": true })), cookies, send), Err(AppError::NotAllowed)));
        assert!(seen.borrow().is_empty());
        // As the user, a redirect to a site it may reach but not be the user on goes without cookies.
        fetch(&both, &asked(json!({ "url": "https://example.com/a", "asUser": true })), cookies, send).unwrap();
        assert_eq!(*seen.borrow(), [("https://example.com/a".to_string(), Some("session-for=https://example.com/a".to_string())), ("https://cdn.example.net/b".to_string(), None)]);
        // But the address asked for itself must be one it may be the user on.
        seen.borrow_mut().clear();
        assert!(matches!(fetch(&both, &asked(json!({ "url": "https://cdn.example.net/b", "asUser": true })), cookies, send), Err(AppError::NotAllowed)));
        assert!(seen.borrow().is_empty());
    }

    #[test]
    fn a_post_becomes_a_get_on_the_redirects_that_say_so() {
        let seen = RefCell::new(Vec::new());
        let send = |hop: &Hop| {
            seen.borrow_mut().push((hop.post, hop.body.clone()));
            Ok(if seen.borrow().len() == 1 { to(303, "/done") } else { ok("") })
        };
        let m = manifest(&["net:example.com"]);
        fetch(&m, &asked(json!({ "url": "https://example.com/form", "method": "POST", "body": "a=1" })), |_| None, send).unwrap();
        assert_eq!(*seen.borrow(), [(true, Some("a=1".to_string())), (false, None)]);
    }

    #[test]
    fn a_page_sets_only_harmless_headers() {
        let a = asked(json!({ "url": "https://example.com/", "headers": { "Accept": "application/json", "Cookie": "stolen=1", "Host": "evil.com", "X-Forwarded-For": "1.2.3.4" } }));
        assert_eq!(a.accept.as_deref(), Some("application/json"));
        assert_eq!(a.content_type, None);
        assert!(Asked::read(&json!({ "url": "https://example.com/", "headers": { "accept": "a\r\nCookie: x=1" } })).is_err());
        assert!(Asked::read(&json!({ "url": "https://example.com/", "method": "DELETE" })).is_err());
        assert!(Asked::read(&json!({ "url": "https://example.com/", "body": "x" })).is_err(), "a GET carries no body");
        assert_eq!(asked(json!({ "url": "https://example.com/", "maxBytes": 1u64 << 40 })).max_bytes, MAX_ANSWER);
    }

    #[test]
    fn cookie_names_are_told_only_for_the_site_itself() {
        assert!(cookie_is_for(".eroscripts.com", "discuss.eroscripts.com"));
        assert!(cookie_is_for(".discuss.eroscripts.com", "discuss.eroscripts.com"));
        assert!(cookie_is_for("discuss.eroscripts.com", "discuss.eroscripts.com"));
        assert!(!cookie_is_for("eroscripts.com", "discuss.eroscripts.com"), "a host-only cookie is not its subdomains'");
        assert!(!cookie_is_for(".scripts.com", "discuss.eroscripts.com"));
        assert!(!cookie_is_for(".evil.com", "discuss.eroscripts.com"));
    }
}
