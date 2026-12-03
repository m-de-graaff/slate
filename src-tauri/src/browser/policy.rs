use std::collections::HashSet;

use url::{Host, Url};

pub const SEARCH_URL: &str = "https://duckduckgo.com/?q=";

/// The search engines on offer: none of them profiles the person searching.
pub const SEARCH_ENGINES: [(&str, &str); 4] = [
    ("duckduckgo", SEARCH_URL),
    ("startpage", "https://www.startpage.com/do/search?q="),
    ("brave", "https://search.brave.com/search?q="),
    ("mojeek", "https://www.mojeek.com/search?q="),
];

/// The address a search on `engine` starts with; DuckDuckGo for an unknown name.
pub fn search_url(engine: &str) -> &'static str {
    SEARCH_ENGINES.iter().find(|(name, _)| *name == engine).map_or(SEARCH_URL, |(_, url)| url)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shortcut {
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    FocusAddress,
}

fn has_http_scheme(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// True for input like `javascript:x` or `file:///x`: letters, then a colon that is not a port.
fn has_other_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    let looks_like_scheme = !scheme.is_empty()
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-');
    let looks_like_port = !rest.is_empty()
        && rest.split('/').next().is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    looks_like_scheme && !scheme.contains('.') && !looks_like_port && !scheme.eq_ignore_ascii_case("localhost")
}

/// True for names that always mean this machine.
pub fn is_local_name(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host.starts_with("127.")
}

fn is_local_host(text: &str) -> bool {
    is_local_name(text.split(['/', ':']).next().unwrap_or(""))
}

/// The host of a URL, in lower case.
pub fn host_of(url: &str) -> Option<String> {
    Url::parse(url).ok()?.host_str().map(str::to_ascii_lowercase)
}

/// The `https://` address to load instead of `url`, when `url` is plain HTTP to another
/// machine and the user has not allowed plain HTTP for its host.
pub fn https_upgrade(url: &str, allowed_hosts: &HashSet<String>) -> Option<String> {
    let mut parsed = Url::parse(url).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    let local = match parsed.host()? {
        Host::Domain(name) => is_local_name(name),
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    };
    if local || allowed_hosts.contains(&parsed.host_str()?.to_ascii_lowercase()) {
        return None;
    }
    parsed.set_scheme("https").ok()?;
    Some(parsed.to_string())
}

fn looks_like_host(text: &str) -> bool {
    if text.chars().any(char::is_whitespace) {
        return false;
    }
    let host = text.split(['/', ':', '?', '#']).next().unwrap_or("");
    is_local_host(text)
        || (host.contains('.')
            && !host.starts_with('.')
            && !host.ends_with('.')
            && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// What to load for text typed into the address bar. `None` for blank input.
pub fn resolve_input(input: &str) -> Option<String> {
    resolve_input_with(input, "duckduckgo")
}

/// `resolve_input`, searching with `engine`.
pub fn resolve_input_with(input: &str, engine: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    if has_http_scheme(text) {
        return Some(text.to_string());
    }
    if !has_other_scheme(text) && looks_like_host(text) {
        let scheme = if is_local_host(text) { "http" } else { "https" };
        return Some(format!("{scheme}://{text}"));
    }
    Some(format!("{}{}", search_url(engine), percent_encode(text)))
}

/// The only URLs a tab may load. Checked again on every navigation the page itself starts.
pub fn is_allowed_navigation(url: &str) -> bool {
    has_http_scheme(url) || url == "about:blank"
}

/// How many held popups are remembered. Older ones fall off.
pub const MAX_HELD: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PopupAction {
    /// Forget it.
    Drop,
    /// Open it as a tab without switching to it.
    OpenBackground,
    /// Keep its address for the user to open or clear.
    Hold,
}

/// What to do when a page asks for a new window.
pub fn popup_action(target: &str, same_site: bool, user_initiated: bool, filter_blocked: bool) -> PopupAction {
    if !is_allowed_navigation(target) || target == "about:blank" || filter_blocked {
        PopupAction::Drop
    } else if same_site && user_initiated {
        PopupAction::OpenBackground
    } else {
        PopupAction::Hold
    }
}

/// Adds `url` as the newest held popup.
pub fn push_held(held: &mut Vec<String>, url: &str) {
    held.retain(|existing| existing != url);
    held.push(url.to_string());
    if held.len() > MAX_HELD {
        let excess = held.len() - MAX_HELD;
        held.drain(..excess);
    }
}

/// Maps a key pressed inside a page to a browser action. Virtual-key codes are Windows VK_*.
pub fn shortcut(virtual_key: u32, ctrl: bool, shift: bool) -> Option<Shortcut> {
    const VK_TAB: u32 = 0x09;
    const VK_L: u32 = 0x4C;
    const VK_T: u32 = 0x54;
    const VK_W: u32 = 0x57;
    if !ctrl {
        return None;
    }
    match (virtual_key, shift) {
        (VK_TAB, false) => Some(Shortcut::NextTab),
        (VK_TAB, true) => Some(Shortcut::PrevTab),
        (VK_T, false) => Some(Shortcut::NewTab),
        (VK_W, false) => Some(Shortcut::CloseTab),
        (VK_L, false) => Some(Shortcut::FocusAddress),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_input_resolves_to_nothing() {
        assert_eq!(resolve_input_with("two words", "brave").unwrap(), "https://search.brave.com/search?q=two%20words");
        assert_eq!(resolve_input_with("x", "startpage").unwrap(), "https://www.startpage.com/do/search?q=x");
        assert_eq!(resolve_input_with("x", "nope").unwrap(), "https://duckduckgo.com/?q=x");
        assert_eq!(resolve_input_with("example.com", "brave").unwrap(), "https://example.com");
        assert_eq!(resolve_input(""), None);
        assert_eq!(resolve_input("   "), None);
    }

    #[test]
    fn full_http_urls_pass_through_trimmed() {
        assert_eq!(resolve_input(" https://example.com/a?b=1 ").unwrap(), "https://example.com/a?b=1");
        assert_eq!(resolve_input("http://example.com").unwrap(), "http://example.com");
        assert_eq!(resolve_input("HTTPS://Example.com").unwrap(), "HTTPS://Example.com");
    }

    #[test]
    fn bare_hosts_get_https() {
        assert_eq!(resolve_input("example.com").unwrap(), "https://example.com");
        assert_eq!(resolve_input("example.com/path?x=1").unwrap(), "https://example.com/path?x=1");
        assert_eq!(resolve_input("sub.example.co.uk:8443").unwrap(), "https://sub.example.co.uk:8443");
    }

    #[test]
    fn local_hosts_get_http() {
        assert_eq!(resolve_input("localhost:3000").unwrap(), "http://localhost:3000");
        assert_eq!(resolve_input("localhost").unwrap(), "http://localhost");
        assert_eq!(resolve_input("127.0.0.1:8080/x").unwrap(), "http://127.0.0.1:8080/x");
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(resolve_input("cats").unwrap(), "https://duckduckgo.com/?q=cats");
        assert_eq!(
            resolve_input("two words & more").unwrap(),
            "https://duckduckgo.com/?q=two%20words%20%26%20more"
        );
        assert_eq!(resolve_input("what is 1.5").unwrap(), "https://duckduckgo.com/?q=what%20is%201.5");
        assert_eq!(resolve_input("caf\u{e9}").unwrap(), "https://duckduckgo.com/?q=caf%C3%A9");
    }

    #[test]
    fn other_schemes_are_never_navigated_only_searched() {
        for input in ["javascript:alert(1)", "file:///C:/Windows/win.ini", "data:text/html,x", "edge://settings", "about:blank"] {
            let url = resolve_input(input).unwrap();
            assert!(url.starts_with(SEARCH_URL), "{input} became {url}");
        }
    }

    #[test]
    fn only_http_https_and_about_blank_may_be_navigated() {
        assert!(is_allowed_navigation("https://example.com/"));
        assert!(is_allowed_navigation("http://127.0.0.1:1/"));
        assert!(is_allowed_navigation("HTTPS://EXAMPLE.COM"));
        assert!(is_allowed_navigation("about:blank"));
        for url in ["file:///C:/x", "edge://settings", "chrome://gpu", "javascript:1", "data:text/html,x", "ms-settings:", ""] {
            assert!(!is_allowed_navigation(url), "{url} was allowed");
        }
    }

    #[test]
    fn popups_never_open_by_themselves() {
        use PopupAction::*;
        let url = "https://example.com/next";
        // (target, same site, user clicked, on a filter list) -> action
        assert_eq!(popup_action(url, true, true, false), OpenBackground);
        assert_eq!(popup_action(url, false, true, false), Hold);
        assert_eq!(popup_action(url, true, false, false), Hold);
        assert_eq!(popup_action(url, false, false, false), Hold);
        assert_eq!(popup_action(url, true, true, true), Drop);
        assert_eq!(popup_action("about:blank", true, true, false), Drop);
        assert_eq!(popup_action("javascript:alert(1)", true, true, false), Drop);
        assert_eq!(popup_action("", true, true, false), Drop);
    }

    #[test]
    fn the_held_list_is_short_and_has_no_duplicates() {
        let mut held = Vec::new();
        push_held(&mut held, "https://a.example/");
        push_held(&mut held, "https://b.example/");
        push_held(&mut held, "https://a.example/");
        assert_eq!(held, ["https://b.example/", "https://a.example/"]);
        for n in 0..MAX_HELD + 5 {
            push_held(&mut held, &format!("https://n{n}.example/"));
        }
        assert_eq!(held.len(), MAX_HELD);
        assert_eq!(held.last().unwrap(), &format!("https://n{}.example/", MAX_HELD + 4));
        assert!(!held.contains(&"https://a.example/".to_string()));
    }

    #[test]
    fn plain_http_is_upgraded_except_on_this_machine_or_when_allowed() {
        use std::collections::HashSet;
        let none = HashSet::new();
        assert_eq!(https_upgrade("http://example.com/a?b=1#c", &none).unwrap(), "https://example.com/a?b=1#c");
        assert_eq!(https_upgrade("http://Example.com:8080/", &none).unwrap(), "https://example.com:8080/");
        for local in ["http://localhost:3000/", "http://app.localhost/", "http://127.0.0.1:8080/x", "http://[::1]:9/"] {
            assert_eq!(https_upgrade(local, &none), None, "{local}");
        }
        assert_eq!(https_upgrade("https://example.com/", &none), None);
        assert_eq!(https_upgrade("about:blank", &none), None);
        assert_eq!(https_upgrade("not a url", &none), None);
        let allowed = HashSet::from(["example.com".to_string()]);
        assert_eq!(https_upgrade("http://example.com/a", &allowed), None);
        assert!(https_upgrade("http://www.example.com/a", &allowed).is_some(), "allowing is per host");
    }

    #[test]
    fn hosts_are_read_in_lower_case() {
        assert_eq!(host_of("http://Example.COM:81/x").unwrap(), "example.com");
        assert_eq!(host_of("about:blank"), None);
    }

    #[test]
    fn names_under_localhost_are_local() {
        assert_eq!(resolve_input("app.localhost:3000/x").unwrap(), "http://app.localhost:3000/x");
        assert!(is_local_name("LOCALHOST") && is_local_name("a.b.localhost") && is_local_name("127.9.9.9"));
        assert!(!is_local_name("localhost.example.com") && !is_local_name("notlocalhost"));
    }

    #[test]
    fn shortcuts_need_ctrl() {
        const T: u32 = 0x54;
        const W: u32 = 0x57;
        const L: u32 = 0x4C;
        const TAB: u32 = 0x09;
        assert_eq!(shortcut(T, true, false), Some(Shortcut::NewTab));
        assert_eq!(shortcut(W, true, false), Some(Shortcut::CloseTab));
        assert_eq!(shortcut(L, true, false), Some(Shortcut::FocusAddress));
        assert_eq!(shortcut(TAB, true, false), Some(Shortcut::NextTab));
        assert_eq!(shortcut(TAB, true, true), Some(Shortcut::PrevTab));
        assert_eq!(shortcut(T, false, false), None);
        assert_eq!(shortcut(T, true, true), None);
        assert_eq!(shortcut(0x41, true, false), None);
    }
}
