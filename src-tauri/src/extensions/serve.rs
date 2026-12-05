//! The `ext` scheme of the app's own window: the files of installed extensions, read from the
//! open profile. Served on Windows as `http://ext.localhost/<id>/<path>`, plus Slate's own
//! `/_slate/sdk.js` and `/_slate/theme.css`.
//!
//! Every page goes out with a policy that sandboxes it wherever it is loaded: its own opaque
//! origin, scripts only from its own files and the SDK, and no connection to anywhere. The
//! frame the app puts it in is sandboxed too; neither depends on the other.

use slate_core::extensions;
use tauri::http::{header, Response, StatusCode};
use tauri::{AppHandle, Manager};

use crate::state::AppState;

const SDK: &str = include_str!("sdk.js");
const THEME: &str = include_str!("theme.css");
/// Where the scheme is served, as a page's policy must name it.
pub const ORIGIN: &str = "http://ext.localhost";

fn answer(status: StatusCode, kind: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff")
        // A sandboxed page has no origin of its own, so its own files are another origin's.
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(body)
        .unwrap_or_default()
}

fn plain(status: StatusCode) -> Response<Vec<u8>> {
    answer(status, "text/plain", Vec::new())
}

/// The policy a page of extension `id` is served with.
pub fn policy(id: &str) -> String {
    let own = format!("{ORIGIN}/{id}/");
    let shared = format!("{ORIGIN}/_slate/");
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src {shared} {own}; \
         style-src {shared} {own} 'unsafe-inline'; img-src {own} data: blob:; font-src {own}; \
         media-src blob:; connect-src 'none'; frame-src 'none'; worker-src 'none'; \
         form-action 'none'; base-uri 'none'"
    )
}

/// `/<id>/<path>` as its two parts, if both are well formed.
pub fn parse_path(path: &str) -> Option<(&str, &str)> {
    let (id, file) = path.strip_prefix('/')?.split_once('/')?;
    ((extensions::is_id(id) || id == "_slate") && extensions::is_path(file)).then_some((id, file))
}

pub fn respond(app: &AppHandle, method: &str, path: &str) -> Response<Vec<u8>> {
    if method != "GET" {
        return plain(StatusCode::METHOD_NOT_ALLOWED);
    }
    let Some((id, file)) = parse_path(path) else { return plain(StatusCode::NOT_FOUND) };
    if id == "_slate" {
        return match file {
            "sdk.js" => answer(StatusCode::OK, extensions::content_type(file), SDK.replace("__PLATFORM__", "desktop").into_bytes()),
            "theme.css" => answer(StatusCode::OK, extensions::content_type(file), THEME.as_bytes().to_vec()),
            _ => plain(StatusCode::NOT_FOUND),
        };
    }
    // Only while the profile is open, and only an extension that is switched on.
    let found = app.state::<AppState>().with_session(|session| {
        extensions::running(session.db(), id)?;
        Ok(extensions::file(session.db(), id, file)?)
    });
    let Ok(Some(body)) = found else { return plain(StatusCode::NOT_FOUND) };
    let kind = extensions::content_type(file);
    let mut response = answer(StatusCode::OK, kind, body);
    if kind.starts_with("text/html") {
        if let Ok(value) = policy(id).parse() {
            response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, value);
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_name_one_extension_and_a_file_inside_it() {
        assert_eq!(parse_path("/probe/view.html"), Some(("probe", "view.html")));
        assert_eq!(parse_path("/probe/lib/a.js"), Some(("probe", "lib/a.js")));
        assert_eq!(parse_path("/_slate/sdk.js"), Some(("_slate", "sdk.js")));
        for refused in ["/probe", "/probe/", "/probe/../other/a.js", "//a.js", "/Probe/a.js", "/probe/a.js?x", "probe/a.js", "/probe/%2e%2e/x"] {
            assert_eq!(parse_path(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_page_may_run_only_its_own_scripts_and_reach_nothing() {
        let policy = policy("probe");
        assert!(policy.starts_with("sandbox allow-scripts;"));
        assert!(policy.contains("script-src http://ext.localhost/_slate/ http://ext.localhost/probe/;"));
        assert!(policy.contains("connect-src 'none'"));
        assert!(policy.contains("default-src 'none'"));
        for never in ["allow-same-origin", "allow-top-navigation", "allow-popups", "allow-forms", "'unsafe-eval'", "script-src 'unsafe-inline'", "*;"] {
            assert!(!policy.contains(never), "{never}");
        }
    }
}
