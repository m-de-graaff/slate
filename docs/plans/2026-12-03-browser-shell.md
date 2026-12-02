# Slate Piece 2a: Browser Shell — Implementation Plan

> **To execute:** use the `executing-plans` skill. Steps use `- [ ]` for tracking.

**Goal:** After unlocking, Slate is a working browser: a left sidebar of tabs, a toolbar with an
address bar, and pages rendered in isolated in-memory WebView2 tabs that are destroyed, with
their working folder, the moment the app locks.

**Architecture:** Each tab is a raw WebView2 controller in its own child window laid over the
page area of the Tauri window, created without Tauri or wry so nothing is injected into remote
pages. Pure Rust modules hold the tab list (`browser::model`) and address handling
(`browser::policy`); `browser::engine` owns the COM objects on the main thread; `browser` (the
module root) is the thread-safe API the commands and the lock path call. The React UI draws the
sidebar and toolbar and tells Rust where the page area is.

**Tech stack:** as piece 1, plus `webview2-com` 0.39 and `windows` 0.62 (the versions the spike
compiled and ran against).

## Piece 2 is split into three plans

The approved browser design is too large to execute or review as one plan. Each of these ships
working software on its own:

| Plan | Contents | Status |
|---|---|---|
| **2a Browser shell** | Tabs, sidebar, toolbar, navigation, isolation, lock integration, idle-lock pause during video | This document |
| **2b Blocking and hardening** | Ad/tracker blocking, popup policy and counter, HTTPS-first, strict tracking prevention, referrer trimming, encrypted DNS | Outline at the end; written after 2a runs |
| **2c Persistence** | Saved logins, restored tabs, bookmarks and start page, history and address suggestions | Outline at the end; written after 2b |

## What the spike established (branch `spike/webview-risks`)

- `src-tauri/src/rawtab.rs` on that branch compiled and ran against `webview2-com` 0.39 and
  `windows` 0.62. **Where code in this plan disagrees with it on the shape of a COM call, the
  spike is right.** Read it with `git show spike/webview-risks:src-tauri/src/rawtab.rs`.
- Raw controllers expose no Tauri objects to pages; Tauri-made webviews do.
- InPrivate controllers with a profile name keep cookies in memory and separate per name.
- Show/hide switching of raw tabs was correct in 20 of 20 cycles.

## Global Constraints

All of piece 1's constraints still hold (`docs/plans/2026-12-02-vault-core.md`). In addition:

- Tabs are created only by `browser::engine`, as raw WebView2 controllers. Never use
  `tauri::WebviewBuilder`, `WebviewWindowBuilder` or Tauri's `unstable` feature for remote content.
- Every tab has web messages off, host objects off, DevTools off, password autosave off,
  autofill off and reputation checking (SmartScreen) off. No code may turn any of these on.
- Tabs may navigate only to `http:` and `https:` URLs (and `about:blank`).
- Every tab is InPrivate. Its working folder lives under `<app data>\webview\<random>` and is
  deleted on lock, on exit, and at next launch.
- COM objects are touched only on the main thread, through `browser::on_main`.
- Never hold the `ENGINE` mutex while calling `webview2_com::wait_with_pump`. Pumping delivers
  events, and an event handler that needs the mutex would deadlock.
- WebView2 event handlers may touch only the tab list (`Browser::with_list`), the counters and
  `emit`. Anything else (creating a tab, layout, fullscreen) goes through `engine::defer`.
- The UI renders tab titles and URLs as text only. Never `dangerouslySetInnerHTML`.
- `selftest.rs` and everything it needs exist only under `#[cfg(debug_assertions)]`.
- Git: never add a `Co-Authored-By:` trailer to any commit message.
- All commands are PowerShell, run from `D:\dev\vault`.

## File map

| File | Responsibility |
|---|---|
| `src-tauri/src/browser/policy.rs` | Pure: address-or-search parsing, allowed schemes, keyboard shortcut mapping. |
| `src-tauri/src/browser/model.rs` | Pure: the tab list, active tab, snapshots, CSS-to-physical rectangle maths. |
| `src-tauri/src/browser/engine.rs` | WebView2 environment, controllers, event handlers, layout. Main thread only. |
| `src-tauri/src/browser/mod.rs` | `Browser` state and the thread-safe API: open, navigate, close, bounds, shutdown. |
| `src-tauri/src/browser/commands.rs` | Tauri commands. Thin wrappers. |
| `src-tauri/src/browser/selftest.rs` | Debug-only scripted run against a local test site. |
| `src/browser/api.ts` | Typed wrappers for the browser commands and events. |
| `src/browser/Sidebar.tsx` | Vertical tab list, new tab, settings, lock, collapse. |
| `src/browser/Toolbar.tsx` | Back, forward, reload/stop, address bar. |
| `src/screens/Browser.tsx` | Composes the above, reports page-area bounds, hosts the settings view. |

Modified: `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`, `src-tauri/src/error.rs`,
`src-tauri/src/lockwatch.rs`, `src-tauri/src/commands.rs`, `src/api.ts`, `src/App.tsx`,
`src/App.test.tsx`, `src/styles.css`, `src/test-setup.ts`.

---

### Task 1: Dependencies and `browser::policy`

**Files:**
- Modify: `src-tauri/Cargo.toml`
- Create: `src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/policy.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod browser;` as the first module line)
- Test: inline in `src-tauri/src/browser/policy.rs`

**Interfaces:**
- Produces:
  - `policy::SEARCH_URL: &str = "https://duckduckgo.com/?q="`
  - `policy::resolve_input(input: &str) -> Option<String>` — the URL to load for what the user
    typed, or `None` for blank input
  - `policy::is_allowed_navigation(url: &str) -> bool`
  - `policy::Shortcut { NewTab, CloseTab, NextTab, PrevTab, FocusAddress }` deriving
    `Clone, Copy, Debug, PartialEq`
  - `policy::shortcut(virtual_key: u32, ctrl: bool, shift: bool) -> Option<Shortcut>`

- [ ] **Step 1: Bump and add dependencies**

In `src-tauri/Cargo.toml`, add under `[dependencies]`:

```toml
webview2-com = "0.39"
```

Replace the `[target.'cfg(windows)'.dependencies]` block with:

```toml
[target.'cfg(windows)'.dependencies]
windows = { version = "0.62", features = [
  "Win32_Foundation",
  "Win32_System_Com",
  "Win32_System_RemoteDesktop",
  "Win32_System_SystemInformation",
  "Win32_UI_Input_KeyboardAndMouse",
  "Win32_UI_WindowsAndMessaging",
] }
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: all 62 existing tests still pass. `lockwatch.rs` was written against `windows` 0.61; if
its `os` module no longer compiles, adjust only the call shape there and keep its two doc
comments true.

- [ ] **Step 2: Write the failing tests**

Create `src-tauri/src/browser/mod.rs`:

```rust
pub mod policy;
```

Add `pub mod browser;` as the first `pub mod` line in `src-tauri/src/lib.rs`.

Create `src-tauri/src/browser/policy.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_input_resolves_to_nothing() {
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
```

- [ ] **Step 3: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::policy`
Expect: compile errors, "cannot find function `resolve_input`".

- [ ] **Step 4: Implement**

Insert above the `tests` module in `src-tauri/src/browser/policy.rs`:

```rust
pub const SEARCH_URL: &str = "https://duckduckgo.com/?q=";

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

fn is_local_host(text: &str) -> bool {
    let host = text.split(['/', ':']).next().unwrap_or("");
    host.eq_ignore_ascii_case("localhost") || host.starts_with("127.")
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
    Some(format!("{SEARCH_URL}{}", percent_encode(text)))
}

/// The only URLs a tab may load. Checked again on every navigation the page itself starts.
pub fn is_allowed_navigation(url: &str) -> bool {
    has_http_scheme(url) || url == "about:blank"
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
```

- [ ] **Step 5: Run, confirm it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::policy`
Expect: 8 passed.

- [ ] **Step 6: Commit**

```powershell
git add -A; git commit -m "Add WebView2 dependencies and browser address policy"
```

---

### Task 2: `browser::model` — the tab list

**Files:**
- Create: `src-tauri/src/browser/model.rs`
- Modify: `src-tauri/src/browser/mod.rs` (add `pub mod model;`)
- Test: inline in `src-tauri/src/browser/model.rs`

**Interfaces:**
- Produces:
  - `model::MAX_TABS: usize = 50`, `model::NEW_TAB_TITLE: &str = "New tab"`
  - `model::TabInfo { pub id: u32, pub url: String, pub title: String, pub loading: bool, pub can_go_back: bool, pub can_go_forward: bool, pub audible: bool, pub playing: bool }`
    deriving `Clone, Debug, PartialEq, Serialize`; `playing` is `#[serde(skip)]`
  - `model::TabsSnapshot { pub tabs: Vec<TabInfo>, pub active: Option<u32> }` deriving
    `Clone, Debug, PartialEq, Serialize`
  - `model::Rect { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }` deriving
    `Clone, Copy, Debug, Default, PartialEq`
  - `model::to_physical(x: f64, y: f64, width: f64, height: f64, scale: f64) -> Rect`
  - `model::TabList` (`Default`) with:
    - `open(&mut self, activate: bool) -> Option<u32>` (`None` at `MAX_TABS`)
    - `close(&mut self, id: u32) -> bool`
    - `activate(&mut self, id: u32) -> bool`
    - `cycle(&mut self, forward: bool) -> Option<u32>`
    - `update(&mut self, id: u32, f: impl FnOnce(&mut TabInfo)) -> bool`
    - `get(&self, id: u32) -> Option<&TabInfo>`
    - `active(&self) -> Option<u32>`
    - `media_active(&self) -> bool`
    - `snapshot(&self) -> TabsSnapshot`
    - `clear(&mut self)`

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/src/browser/model.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_tab_becomes_active_even_if_not_asked() {
        let mut list = TabList::default();
        let a = list.open(false).unwrap();
        assert_eq!(list.active(), Some(a));
        let tab = list.get(a).unwrap();
        assert_eq!(tab.title, NEW_TAB_TITLE);
        assert_eq!(tab.url, "");
        assert!(!tab.loading);
    }

    #[test]
    fn background_tabs_do_not_steal_focus_and_ids_are_never_reused() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(false).unwrap();
        assert_eq!(list.active(), Some(a));
        assert!(list.close(b));
        let c = list.open(true).unwrap();
        assert_ne!(c, b);
        assert_eq!(list.active(), Some(c));
    }

    #[test]
    fn closing_the_active_tab_activates_the_next_then_the_previous() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(true).unwrap();
        let c = list.open(true).unwrap();
        list.activate(b);
        assert!(list.close(b));
        assert_eq!(list.active(), Some(c));
        assert!(list.close(c));
        assert_eq!(list.active(), Some(a));
        assert!(list.close(a));
        assert_eq!(list.active(), None);
        assert!(!list.close(a));
    }

    #[test]
    fn closing_a_background_tab_keeps_the_active_one() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(true).unwrap();
        assert!(list.close(a));
        assert_eq!(list.active(), Some(b));
    }

    #[test]
    fn activate_rejects_unknown_ids() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        assert!(!list.activate(a + 100));
        assert_eq!(list.active(), Some(a));
    }

    #[test]
    fn cycle_wraps_both_ways() {
        let mut list = TabList::default();
        assert_eq!(list.cycle(true), None);
        let a = list.open(true).unwrap();
        let b = list.open(false).unwrap();
        let c = list.open(false).unwrap();
        assert_eq!(list.cycle(true), Some(b));
        assert_eq!(list.cycle(true), Some(c));
        assert_eq!(list.cycle(true), Some(a));
        assert_eq!(list.cycle(false), Some(c));
    }

    #[test]
    fn the_tab_limit_is_enforced() {
        let mut list = TabList::default();
        for _ in 0..MAX_TABS {
            assert!(list.open(false).is_some());
        }
        assert_eq!(list.open(false), None);
    }

    #[test]
    fn update_changes_one_tab_and_reports_unknown_ids() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        assert!(list.update(a, |t| t.title = "Hello".into()));
        assert_eq!(list.get(a).unwrap().title, "Hello");
        assert!(!list.update(a + 1, |t| t.title = "x".into()));
    }

    #[test]
    fn media_is_active_when_any_tab_is_audible_or_playing() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(false).unwrap();
        assert!(!list.media_active());
        list.update(b, |t| t.playing = true);
        assert!(list.media_active());
        list.update(b, |t| t.playing = false);
        list.update(a, |t| t.audible = true);
        assert!(list.media_active());
        list.close(a);
        assert!(!list.media_active());
    }

    #[test]
    fn snapshot_serialises_without_the_playing_flag() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        list.update(a, |t| t.playing = true);
        let json = serde_json::to_value(list.snapshot()).unwrap();
        assert_eq!(json["active"], a);
        assert_eq!(json["tabs"][0]["title"], NEW_TAB_TITLE);
        assert!(json["tabs"][0].get("playing").is_none());
        assert_eq!(json["tabs"][0]["audible"], false);
    }

    #[test]
    fn clear_empties_the_list() {
        let mut list = TabList::default();
        list.open(true).unwrap();
        list.clear();
        assert_eq!(list.snapshot(), TabsSnapshot { tabs: vec![], active: None });
    }

    #[test]
    fn css_rectangles_scale_to_physical_pixels() {
        assert_eq!(to_physical(10.0, 20.0, 300.0, 200.0, 1.0), Rect { x: 10, y: 20, width: 300, height: 200 });
        assert_eq!(to_physical(10.0, 20.0, 300.0, 200.0, 1.5), Rect { x: 15, y: 30, width: 450, height: 300 });
        assert_eq!(to_physical(0.4, 0.6, 99.5, 0.0, 1.0), Rect { x: 0, y: 1, width: 100, height: 0 });
        assert_eq!(to_physical(-5.0, 0.0, -1.0, 10.0, 2.0), Rect { x: -10, y: 0, width: 0, height: 20 });
    }
}
```

Add `pub mod model;` to `src-tauri/src/browser/mod.rs`.

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::model`
Expect: compile errors, "cannot find type `TabList`".

- [ ] **Step 3: Implement**

Insert above the `tests` module in `src-tauri/src/browser/model.rs`:

```rust
use serde::Serialize;

pub const MAX_TABS: usize = 50;
pub const NEW_TAB_TITLE: &str = "New tab";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabInfo {
    pub id: u32,
    /// Empty until the tab has been told to load something (it then shows the start page).
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub audible: bool,
    /// A video is playing, possibly muted. Only used to pause the idle lock.
    #[serde(skip)]
    pub playing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabsSnapshot {
    pub tabs: Vec<TabInfo>,
    pub active: Option<u32>,
}

/// A rectangle in physical pixels, relative to the window's client area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn to_physical(x: f64, y: f64, width: f64, height: f64, scale: f64) -> Rect {
    Rect {
        x: (x * scale).round() as i32,
        y: (y * scale).round() as i32,
        width: (width * scale).round().max(0.0) as i32,
        height: (height * scale).round().max(0.0) as i32,
    }
}

#[derive(Default)]
pub struct TabList {
    tabs: Vec<TabInfo>,
    active: Option<u32>,
    last_id: u32,
}

impl TabList {
    pub fn open(&mut self, activate: bool) -> Option<u32> {
        if self.tabs.len() >= MAX_TABS {
            return None;
        }
        self.last_id += 1;
        let id = self.last_id;
        self.tabs.push(TabInfo {
            id,
            url: String::new(),
            title: NEW_TAB_TITLE.to_string(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            audible: false,
            playing: false,
        });
        if activate || self.active.is_none() {
            self.active = Some(id);
        }
        Some(id)
    }

    pub fn close(&mut self, id: u32) -> bool {
        let Some(position) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(position);
        if self.active == Some(id) {
            let next = self.tabs.get(position).map(|t| t.id);
            let previous = position.checked_sub(1).and_then(|p| self.tabs.get(p)).map(|t| t.id);
            self.active = next.or(previous);
        }
        true
    }

    pub fn activate(&mut self, id: u32) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    pub fn cycle(&mut self, forward: bool) -> Option<u32> {
        let count = self.tabs.len();
        if count == 0 {
            return None;
        }
        let current = self
            .active
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
            .unwrap_or(0);
        let next = if forward { (current + 1) % count } else { (current + count - 1) % count };
        self.active = Some(self.tabs[next].id);
        self.active
    }

    pub fn update(&mut self, id: u32, f: impl FnOnce(&mut TabInfo)) -> bool {
        match self.tabs.iter_mut().find(|t| t.id == id) {
            Some(tab) => {
                f(tab);
                true
            }
            None => false,
        }
    }

    pub fn get(&self, id: u32) -> Option<&TabInfo> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active(&self) -> Option<u32> {
        self.active
    }

    pub fn media_active(&self) -> bool {
        self.tabs.iter().any(|t| t.audible || t.playing)
    }

    pub fn snapshot(&self) -> TabsSnapshot {
        TabsSnapshot { tabs: self.tabs.clone(), active: self.active }
    }

    pub fn clear(&mut self) {
        self.tabs.clear();
        self.active = None;
    }
}
```

- [ ] **Step 4: Run, confirm it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::model`
Expect: 12 passed.

- [ ] **Step 5: Commit**

```powershell
git add -A; git commit -m "Add browser tab list model"
```

---

### Task 3: Engine, `Browser` state, lock integration, and the self-test harness

This is the task that proves real pages load in isolated tabs and vanish on lock. Its test is a
debug-only scripted run of the real app against a local test site.

**Files:**
- Create: `src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/selftest.rs`
- Modify: `src-tauri/src/browser/mod.rs` (replace whole file)
- Modify: `src-tauri/src/error.rs`, `src-tauri/src/lockwatch.rs`, `src-tauri/src/lib.rs`
- Test: `src-tauri/src/browser/selftest.rs` (run through the app), inline tests in `error.rs`

**Interfaces:**
- Consumes: `policy::{resolve_input, is_allowed_navigation}`; `model::{TabList, TabsSnapshot, Rect, to_physical}`;
  `state::AppState`; `error::AppError`.
- Produces in `error.rs`: new variants `AppError::TooManyTabs` (code `"too_many_tabs"`),
  `AppError::InvalidAddress` (`"invalid_address"`), `AppError::NoSuchTab` (`"no_such_tab"`).
- Produces in `browser` (module root):
  - `Browser::new(data_root: &Path) -> Browser` (clears `<data_root>/webview`)
  - `Browser::with_list<T>(&self, f: impl FnOnce(&mut TabList) -> T) -> T`
  - `Browser::snapshot(&self) -> TabsSnapshot`, `Browser::media_active(&self) -> bool`,
    `Browser::bounds(&self) -> Rect`, `Browser::page_visible(&self) -> bool`,
    `Browser::work_root(&self) -> &Path`
  - `browser::init_main_thread()` — call once from Tauri `setup`
  - `browser::on_main<T: Send + 'static>(app: &AppHandle, f: impl FnOnce() -> T + Send + 'static) -> Option<T>`
  - `browser::emit_tabs(app: &AppHandle)` — emits event `tabs-changed` with a `TabsSnapshot`
  - `browser::open_tab(app: &AppHandle, input: Option<&str>, activate: bool) -> Result<u32, AppError>`
  - `browser::navigate(app: &AppHandle, id: u32, input: &str) -> Result<(), AppError>`
  - `browser::close_tab(app: &AppHandle, id: u32)`
  - `browser::activate_tab(app: &AppHandle, id: u32)`
  - `browser::set_bounds(app: &AppHandle, x: f64, y: f64, width: f64, height: f64)` (CSS pixels)
  - `browser::set_page_visible(app: &AppHandle, visible: bool)`
  - `browser::shutdown(app: &AppHandle)` — closes every tab, deletes the working folder
- Produces in `engine` (all `pub(super)`, main thread only unless noted):
  - `engine::load(app: &AppHandle, id: u32, url: &str) -> Result<(), AppError>`
  - `engine::layout(app: &AppHandle)`, `engine::focus(id: u32)`, `engine::close(id: u32)`
  - `engine::close_all() -> Option<PathBuf>` (the working folder to delete)
  - `engine::defer(app: &AppHandle, f: impl FnOnce(&AppHandle) + Send + 'static)` (any thread)
  - `engine::work_dir() -> Option<PathBuf>`
  - Counters (any thread): `engine::POPUPS_DROPPED`, `engine::PERMISSIONS_DENIED`,
    `engine::DOWNLOADS_CANCELLED`, each `AtomicU32`
  - Debug only, off the main thread: `engine::eval(app: &AppHandle, id: u32, js: &str) -> String`,
    `engine::is_visible(app: &AppHandle, id: u32) -> Option<bool>`
- `lockwatch::lock_app` now closes the browser before closing the session.

- [ ] **Step 1: Add the new error codes (test first)**

In `src-tauri/src/error.rs`, add to the test `vault_and_session_errors_map_to_codes`:

```rust
        assert_eq!(AppError::TooManyTabs.code(), "too_many_tabs");
        assert_eq!(AppError::InvalidAddress.code(), "invalid_address");
        assert_eq!(AppError::NoSuchTab.code(), "no_such_tab");
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml error::`
Expect: compile error, "no variant named `TooManyTabs`".

Add the variants to `enum AppError`, before `Internal`:

```rust
    #[error("too many tabs")]
    TooManyTabs,
    #[error("invalid address")]
    InvalidAddress,
    #[error("no such tab")]
    NoSuchTab,
```

and to `code()`:

```rust
            AppError::TooManyTabs => "too_many_tabs",
            AppError::InvalidAddress => "invalid_address",
            AppError::NoSuchTab => "no_such_tab",
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml error::`
Expect: 2 passed.

- [ ] **Step 2: Write the self-test (the failing test for this task)**

Create `src-tauri/src/browser/selftest.rs`:

```rust
//! Debug-only scripted run of the real app against a local test site.
//! Start with the environment variable SLATE_SELFTEST=1. Results go to
//! %TEMP%\slate-selftest.log and the process exits 0 on success, 1 on any failure.
#![cfg(debug_assertions)]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::browser::{self, engine, Browser};
use crate::lockwatch;
use crate::state::AppState;

const PAGE_CANARY: &str = "CANARY-PAGE-BODY-41c7";
const COOKIE_CANARY: &str = "CANARY-COOKIE-93aa";

fn page(path: &str) -> (&'static str, String) {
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
        "/download" => ("application/octet-stream", "binary".into()),
        _ => ("text/plain", "not found".into()),
    }
}

/// Serves the test pages on a random loopback port and returns the port.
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
                let (content_type, body) = page(&path);
                let extra = if path == "/download" {
                    "Content-Disposition: attachment; filename=\"selftest.bin\"\r\n"
                } else {
                    ""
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

/// Returns (files that contain a canary, files that could not be read).
fn scan(dir: &Path, hits: &mut Vec<String>, unreadable: &mut u32) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, hits, unreadable);
            continue;
        }
        match fs::read(&path) {
            Ok(bytes) => {
                for needle in [PAGE_CANARY.as_bytes(), COOKIE_CANARY.as_bytes()] {
                    if bytes.windows(needle.len()).any(|w| w == needle) {
                        hits.push(path.display().to_string());
                    }
                }
            }
            Err(_) => *unreadable += 1,
        }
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

pub fn run(app: AppHandle) {
    let mut report = Report { lines: Vec::new(), failed: false };
    let port = serve();
    let base = format!("http://127.0.0.1:{port}");
    let state = app.state::<AppState>();
    let browser = app.state::<Browser>();
    let title_of = |id: u32| browser.snapshot().tabs.iter().find(|t| t.id == id).map(|t| t.title.clone());
    let loaded = |id: u32, title: &str| {
        browser.snapshot().tabs.iter().any(|t| t.id == id && t.title == title && !t.loading)
    };

    report.check("ephemeral session starts", state.start_ephemeral().is_ok(), "");
    browser::set_bounds(&app, 0.0, 0.0, 800.0, 600.0);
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

    // Bad input.
    report.check("blank address is rejected", browser::navigate(&app, a, "  ").is_err(), "");
    report.check("unknown tab is rejected", browser::navigate(&app, 9999, "example.com").is_err(), "");

    // The working folder exists, is where it should be, and holds no page content.
    let work_dir = engine::work_dir();
    let inside = work_dir.as_ref().is_some_and(|d| d.starts_with(browser.work_root()) && d.is_dir());
    report.check("working folder is under the webview root", inside, format!("{work_dir:?}"));
    let (mut hits, mut unreadable) = (Vec::new(), 0u32);
    if let Some(dir) = &work_dir {
        scan(dir, &mut hits, &mut unreadable);
    }
    report.check("no page text or cookie value on disk while open", hits.is_empty(), format!("{hits:?}"));
    report.info("working-folder files that could not be read", unreadable);

    // Locking destroys everything.
    lockwatch::lock_app(&app, false);
    report.check("lock closes every tab", browser.snapshot().tabs.is_empty() && browser.snapshot().active.is_none(), "");
    report.check("lock closes the session", matches!(state.status(), Ok(None)), "");
    let gone = work_dir.as_ref().map(|d| wait_for(15, || !d.exists())).unwrap_or(false);
    report.check("working folder deleted after lock", gone, format!("{work_dir:?}"));

    // A second session gets a fresh, empty browser.
    report.check("second ephemeral session starts", state.start_ephemeral().is_ok(), "");
    let c = browser::open_tab(&app, Some(&format!("{base}/")), true).unwrap_or(0);
    report.check("page loads in the second session", wait_for(30, || loaded(c, "Selftest One")), format!("{:?}", title_of(c)));
    let second_dir = engine::work_dir();
    report.check("second session has a different working folder", second_dir.is_some() && second_dir != work_dir, format!("{second_dir:?}"));
    lockwatch::lock_app(&app, false);

    report.lines.push(if report.failed { "RESULT FAIL".into() } else { "RESULT PASS".into() });
    let _ = fs::write(std::env::temp_dir().join("slate-selftest.log"), report.lines.join("\r\n"));
    app.exit(if report.failed { 1 } else { 0 });
}
```

- [ ] **Step 3: Run, confirm it fails**

Replace `src-tauri/src/browser/mod.rs` with a version that only declares the modules, so the
build fails on the missing engine:

```rust
pub mod model;
pub mod policy;
#[cfg(debug_assertions)]
pub mod selftest;
```

Run: `cargo build --manifest-path src-tauri/Cargo.toml`
Expect: compile errors, "unresolved import `crate::browser::engine`" and "`Browser`".

- [ ] **Step 4: Implement the engine**

Create `src-tauri/src/browser/engine.rs`:

```rust
//! WebView2 tab engine. Tabs are raw controllers in child windows of the Tauri window, created
//! without Tauri or wry so that nothing is injected into remote pages.
//!
//! Rules (see the plan's Global Constraints):
//! - Everything that touches COM runs on the main thread.
//! - The ENGINE mutex is never held across `wait_with_pump`.
//! - Event handlers touch only the tab list, the counters and `emit`; the rest goes via `defer`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::thread;

use tauri::{AppHandle, Emitter, Manager};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler, HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, SourceChangedEventHandler,
};
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_POINTER, E_UNEXPECTED, HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, SetWindowPos, ShowWindow, HWND_TOP,
    SWP_SHOWWINDOW, SW_HIDE, WINDOW_EX_STYLE, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
};

use crate::browser::model::Rect;
use crate::browser::policy::{self, Shortcut};
use crate::browser::{self, Browser};
use crate::crypto;
use crate::error::AppError;

pub(super) static POPUPS_DROPPED: AtomicU32 = AtomicU32::new(0);
pub(super) static PERMISSIONS_DENIED: AtomicU32 = AtomicU32::new(0);
pub(super) static DOWNLOADS_CANCELLED: AtomicU32 = AtomicU32::new(0);

/// Edge features that contact Microsoft are switched off, and WebRTC may not reveal local
/// addresses. Blocking and further hardening arrive in plan 2b.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --force-webrtc-ip-handling-policy=disable_non_proxied_udp";

/// All tabs of one session share one in-memory profile.
const PROFILE_NAME: &str = "session";

/// True if any video in the page's main document is playing.
const MEDIA_PROBE: &str =
    "[...document.querySelectorAll('video')].some(v => !v.paused && !v.ended && v.readyState > 2)";

struct LiveTab {
    container: HWND,
    controller: ICoreWebView2Controller,
    core: ICoreWebView2,
}

#[derive(Default)]
struct Engine {
    parent: Option<HWND>,
    env: Option<ICoreWebView2Environment>,
    work_dir: Option<PathBuf>,
    tabs: HashMap<u32, LiveTab>,
    fullscreen: Option<u32>,
}

/// COM pointers are only touched on the main thread; the wrapper lets them sit in a static.
struct MainOnly<T>(T);
unsafe impl<T> Send for MainOnly<T> {}

static ENGINE: Mutex<Option<MainOnly<Engine>>> = Mutex::new(None);

fn guard() -> MutexGuard<'static, Option<MainOnly<Engine>>> {
    ENGINE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `f` with the engine state. Keep `f` short and never pump messages inside it.
fn engine<T>(f: impl FnOnce(&mut Engine) -> T) -> T {
    let mut guard = guard();
    f(&mut guard.get_or_insert_with(|| MainOnly(Engine::default())).0)
}

fn internal(e: impl std::fmt::Display) -> AppError {
    AppError::Internal(e.to_string())
}

/// Runs `f` on the main thread soon, from any thread, including from inside an event handler.
pub(super) fn defer(app: &AppHandle, f: impl FnOnce(&AppHandle) + Send + 'static) {
    let app = app.clone();
    thread::spawn(move || {
        let inner = app.clone();
        browser::on_main(&app, move || f(&inner));
    });
}

pub(super) fn work_dir() -> Option<PathBuf> {
    engine(|e| e.work_dir.clone())
}

unsafe fn make_env(dir: &Path) -> windows::core::Result<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();
    let options = CoreWebView2EnvironmentOptions::default();
    options.set_additional_browser_arguments(BROWSER_ARGS.to_string());
    CreateCoreWebView2EnvironmentWithOptions(
        PCWSTR::null(),
        &HSTRING::from(dir.as_os_str()),
        &ICoreWebView2EnvironmentOptions::from(options),
        &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |err, env| {
            let result = err.and_then(|_| env.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            tx.send(result).map_err(|_| windows::core::Error::from(E_UNEXPECTED))
        })),
    )?;
    webview2_com::wait_with_pump(rx).map_err(|_| windows::core::Error::from(E_UNEXPECTED))?
}

/// A plain child window: it keeps the tab above the app's own webview in z-order and gives one
/// handle to move, show and hide. Created hidden; `layout` shows it.
unsafe fn make_container(parent: HWND) -> windows::core::Result<HWND> {
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        None,
        WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        0,
        0,
        1,
        1,
        Some(parent),
        None,
        None,
        None,
    )
}

unsafe fn make_controller(
    env: &ICoreWebView2Environment,
    container: HWND,
) -> windows::core::Result<ICoreWebView2Controller> {
    let (tx, rx) = mpsc::channel();
    let env10 = env.cast::<ICoreWebView2Environment10>()?;
    let options = env10.CreateCoreWebView2ControllerOptions()?;
    options.SetIsInPrivateModeEnabled(true)?;
    options.SetProfileName(&HSTRING::from(PROFILE_NAME))?;
    env10.CreateCoreWebView2ControllerWithOptions(
        container,
        &options,
        &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |err, controller| {
            let result =
                err.and_then(|_| controller.ok_or_else(|| windows::core::Error::from(E_POINTER)));
            tx.send(result).map_err(|_| windows::core::Error::from(E_UNEXPECTED))
        })),
    )?;
    webview2_com::wait_with_pump(rx).map_err(|_| windows::core::Error::from(E_UNEXPECTED))?
}

/// No channel from page to app, and nothing that reports browsing to Microsoft.
unsafe fn harden(core: &ICoreWebView2) -> windows::core::Result<()> {
    let settings = core.Settings()?;
    settings.SetIsWebMessageEnabled(false)?;
    settings.SetAreHostObjectsAllowed(false)?;
    settings.SetAreDevToolsEnabled(false)?;
    let settings4 = settings.cast::<ICoreWebView2Settings4>()?;
    settings4.SetIsPasswordAutosaveEnabled(false)?;
    settings4.SetIsGeneralAutofillEnabled(false)?;
    settings.cast::<ICoreWebView2Settings8>()?.SetIsReputationCheckingRequired(false)?;
    Ok(())
}

unsafe fn read_text(read: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut text = PWSTR::null();
    if read(&mut text).is_ok() {
        take_pwstr(text)
    } else {
        String::new()
    }
}

/// Copies url, title and history state from the page into the tab list and tells the UI.
unsafe fn sync(app: &AppHandle, id: u32, core: &ICoreWebView2) {
    let url = read_text(|p| core.Source(p));
    let title = read_text(|p| core.DocumentTitle(p));
    let (mut back, mut forward) = (BOOL(0), BOOL(0));
    let _ = core.CanGoBack(&mut back);
    let _ = core.CanGoForward(&mut forward);
    app.state::<Browser>().with_list(|list| {
        list.update(id, |tab| {
            if !url.is_empty() && url != "about:blank" {
                tab.url = url;
            }
            tab.title = if title.is_empty() { tab.url.clone() } else { title };
            tab.can_go_back = back.as_bool();
            tab.can_go_forward = forward.as_bool();
        })
    });
    browser::emit_tabs(app);
}

fn run_shortcut(app: &AppHandle, shortcut: Shortcut) {
    let active = app.state::<Browser>().snapshot().active;
    match shortcut {
        Shortcut::NewTab => {
            let _ = browser::open_tab(app, None, true);
        }
        Shortcut::CloseTab => {
            if let Some(id) = active {
                browser::close_tab(app, id);
            }
        }
        Shortcut::NextTab => browser::cycle(app, true),
        Shortcut::PrevTab => browser::cycle(app, false),
        Shortcut::FocusAddress => {}
    }
    if matches!(shortcut, Shortcut::NewTab | Shortcut::FocusAddress) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_focus();
        }
        let _ = app.emit("focus-address", ());
    }
}

/// Registers every event handler for one tab.
unsafe fn wire(
    app: &AppHandle,
    id: u32,
    controller: &ICoreWebView2Controller,
    core: &ICoreWebView2,
) -> windows::core::Result<()> {
    let mut token = 0i64;

    let handle = app.clone();
    core.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let url = read_text(|p| args.Uri(p));
            if !policy::is_allowed_navigation(&url) {
                return args.SetCancel(true);
            }
            handle.state::<Browser>().with_list(|list| list.update(id, |tab| tab.loading = true));
            browser::emit_tabs(&handle);
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(move |sender, _args| {
            handle.state::<Browser>().with_list(|list| list.update(id, |tab| tab.loading = false));
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_SourceChanged(
        &SourceChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_DocumentTitleChanged(
        &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_HistoryChanged(
        &HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;

    // New windows never open by themselves. A user-initiated one to an allowed URL becomes a
    // background tab; everything else is dropped. Plan 2b replaces this with the popup policy.
    let handle = app.clone();
    core.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            args.SetHandled(true)?;
            let url = read_text(|p| args.Uri(p));
            let mut user_initiated = BOOL(0);
            let _ = args.IsUserInitiated(&mut user_initiated);
            if user_initiated.as_bool() && policy::is_allowed_navigation(&url) && url != "about:blank" {
                defer(&handle, move |app| {
                    let _ = browser::open_tab(app, Some(&url), false);
                });
            } else {
                POPUPS_DROPPED.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        })),
        &mut token,
    )?;

    core.add_PermissionRequested(
        &PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            PERMISSIONS_DENIED.fetch_add(1, Ordering::Relaxed);
            args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
        })),
        &mut token,
    )?;

    core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
        &DownloadStartingEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            DOWNLOADS_CANCELLED.fetch_add(1, Ordering::Relaxed);
            args.SetCancel(true)
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.cast::<ICoreWebView2_8>()?.add_IsDocumentPlayingAudioChanged(
        &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(core) = sender else { return Ok(()) };
            let mut audible = BOOL(0);
            core.cast::<ICoreWebView2_8>()?.IsDocumentPlayingAudio(&mut audible)?;
            handle
                .state::<Browser>()
                .with_list(|list| list.update(id, |tab| tab.audible = audible.as_bool()));
            browser::emit_tabs(&handle);
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    core.add_ContainsFullScreenElementChanged(
        &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _args| {
            let Some(core) = sender else { return Ok(()) };
            let mut fullscreen = BOOL(0);
            core.ContainsFullScreenElement(&mut fullscreen)?;
            let on = fullscreen.as_bool();
            defer(&handle, move |app| set_fullscreen(app, id, on));
            Ok(())
        })),
        &mut token,
    )?;

    let handle = app.clone();
    controller.add_AcceleratorKeyPressed(
        &AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND(0);
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                return Ok(());
            }
            let mut key = 0u32;
            args.VirtualKey(&mut key)?;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            if let Some(shortcut) = policy::shortcut(key, ctrl, shift) {
                args.SetHandled(true)?;
                defer(&handle, move |app| run_shortcut(app, shortcut));
            }
            Ok(())
        })),
        &mut token,
    )?;

    Ok(())
}

/// Makes sure tab `id` has a live page, then loads `url` in it.
pub(super) fn load(app: &AppHandle, id: u32, url: &str) -> Result<(), AppError> {
    let existing = engine(|e| e.tabs.get(&id).map(|t| t.core.clone()));
    let core = match existing {
        Some(core) => core,
        None => unsafe { create(app, id)? },
    };
    unsafe { core.Navigate(&HSTRING::from(url)).map_err(internal) }
}

unsafe fn create(app: &AppHandle, id: u32) -> Result<ICoreWebView2, AppError> {
    let parent = match engine(|e| e.parent) {
        Some(parent) => parent,
        None => {
            let window = app.get_webview_window("main").ok_or_else(|| internal("no main window"))?;
            let parent = HWND(window.hwnd().map_err(internal)?.0 as _);
            engine(|e| e.parent = Some(parent));
            parent
        }
    };
    let env = match engine(|e| e.env.clone()) {
        Some(env) => env,
        None => {
            let dir = app
                .state::<Browser>()
                .work_root()
                .join(hex::encode(crypto::random_bytes::<16>()));
            fs::create_dir_all(&dir)?;
            // Pumps messages: the ENGINE mutex is not held here.
            let env = make_env(&dir).map_err(internal)?;
            engine(|e| {
                e.env = Some(env.clone());
                e.work_dir = Some(dir);
            });
            env
        }
    };
    let container = make_container(parent).map_err(internal)?;
    // Pumps messages: the ENGINE mutex is not held here.
    let controller = match make_controller(&env, container) {
        Ok(controller) => controller,
        Err(e) => {
            let _ = DestroyWindow(container);
            return Err(internal(e));
        }
    };
    let core = controller.CoreWebView2().map_err(internal)?;
    harden(&core).map_err(internal)?;
    wire(app, id, &controller, &core).map_err(internal)?;
    engine(|e| e.tabs.insert(id, LiveTab { container, controller, core: core.clone() }));
    layout(app);
    Ok(core)
}

unsafe fn client_rect(parent: HWND) -> Rect {
    let mut rect = RECT::default();
    let _ = GetClientRect(parent, &mut rect);
    Rect { x: 0, y: 0, width: rect.right - rect.left, height: rect.bottom - rect.top }
}

/// Shows the active tab over the page area (or the whole window when it is fullscreen) and
/// hides every other tab.
pub(super) fn layout(app: &AppHandle) {
    let browser = app.state::<Browser>();
    let active = browser.snapshot().active;
    let page_visible = browser.page_visible();
    let bounds = browser.bounds();
    let (parent, fullscreen, tabs) = engine(|e| {
        let tabs: Vec<_> = e.tabs.iter().map(|(id, t)| (*id, t.container, t.controller.clone())).collect();
        (e.parent, e.fullscreen, tabs)
    });
    for (id, container, controller) in tabs {
        let rect = match (fullscreen == Some(id), parent) {
            (true, Some(parent)) => unsafe { client_rect(parent) },
            _ => bounds,
        };
        let show = page_visible && active == Some(id) && rect.width > 0 && rect.height > 0;
        unsafe {
            if show {
                let _ = SetWindowPos(container, Some(HWND_TOP), rect.x, rect.y, rect.width, rect.height, SWP_SHOWWINDOW);
                let _ = controller.SetBounds(RECT { left: 0, top: 0, right: rect.width, bottom: rect.height });
                let _ = controller.SetIsVisible(true);
            } else {
                let _ = controller.SetIsVisible(false);
                let _ = ShowWindow(container, SW_HIDE);
            }
        }
    }
}

fn set_fullscreen(app: &AppHandle, id: u32, on: bool) {
    let changed = engine(|e| {
        let next = if on { Some(id) } else if e.fullscreen == Some(id) { None } else { e.fullscreen };
        let changed = next != e.fullscreen;
        e.fullscreen = next;
        changed
    });
    if !changed {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_fullscreen(on);
    }
    layout(app);
}

/// Gives keyboard focus to the page in tab `id`.
pub(super) fn focus(id: u32) {
    if let Some(controller) = engine(|e| e.tabs.get(&id).map(|t| t.controller.clone())) {
        unsafe {
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
}

pub(super) fn close(id: u32) {
    let tab = engine(|e| {
        if e.fullscreen == Some(id) {
            e.fullscreen = None;
        }
        e.tabs.remove(&id)
    });
    if let Some(tab) = tab {
        unsafe {
            let _ = tab.controller.Close();
            let _ = DestroyWindow(tab.container);
        }
    }
}

/// Destroys every tab and the environment. Returns the working folder, which the caller deletes.
pub(super) fn close_all() -> Option<PathBuf> {
    let state = guard().take()?.0;
    for tab in state.tabs.into_values() {
        unsafe {
            let _ = ShowWindow(tab.container, SW_HIDE);
            let _ = tab.controller.Close();
            let _ = DestroyWindow(tab.container);
        }
    }
    drop(state.env);
    state.work_dir
}

pub(super) fn was_fullscreen() -> bool {
    engine(|e| e.fullscreen.is_some())
}

/// History and reload controls. `action` is one of "back", "forward", "reload", "stop".
pub(super) fn history(id: u32, action: &str) {
    let Some(core) = engine(|e| e.tabs.get(&id).map(|t| t.core.clone())) else {
        return;
    };
    unsafe {
        let _ = match action {
            "back" => core.GoBack(),
            "forward" => core.GoForward(),
            "reload" => core.Reload(),
            "stop" => core.Stop(),
            _ => Ok(()),
        };
    }
}

/// Asks every live tab whether a video is playing; answers arrive later and update the list.
pub(super) fn probe_media(app: &AppHandle) {
    let cores: Vec<_> = engine(|e| e.tabs.iter().map(|(id, t)| (*id, t.core.clone())).collect());
    for (id, core) in cores {
        let handle = app.clone();
        unsafe {
            let _ = core.ExecuteScript(
                &HSTRING::from(MEDIA_PROBE),
                &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                    let playing = err.is_ok() && result == "true";
                    handle.state::<Browser>().with_list(|list| list.update(id, |tab| tab.playing = playing));
                    Ok(())
                })),
            );
        }
    }
}

/// Debug only. Evaluates a script in tab `id` and returns its JSON result. Not for the main thread.
#[cfg(debug_assertions)]
pub(super) fn eval(app: &AppHandle, id: u32, js: &str) -> String {
    let (tx, rx) = mpsc::channel();
    let js = js.to_string();
    browser::on_main(app, move || {
        let Some(core) = engine(|e| e.tabs.get(&id).map(|t| t.core.clone())) else {
            let _ = tx.send("ERR no such tab".to_string());
            return;
        };
        let done = tx.clone();
        let started = unsafe {
            core.ExecuteScript(
                &HSTRING::from(js),
                &ExecuteScriptCompletedHandler::create(Box::new(move |err, result| {
                    let _ = done.send(match err {
                        Ok(()) => result,
                        Err(e) => format!("ERR {e}"),
                    });
                    Ok(())
                })),
            )
        };
        if let Err(e) = started {
            let _ = tx.send(format!("ERR {e}"));
        }
    });
    rx.recv_timeout(std::time::Duration::from_secs(15)).unwrap_or_else(|_| "TIMEOUT".into())
}

/// Debug only. Whether the tab's controller is currently visible.
#[cfg(debug_assertions)]
pub(super) fn is_visible(app: &AppHandle, id: u32) -> Option<bool> {
    browser::on_main(app, move || {
        let controller = engine(|e| e.tabs.get(&id).map(|t| t.controller.clone()))?;
        let mut visible = BOOL(0);
        unsafe { controller.IsVisible(&mut visible).ok()? };
        Some(visible.as_bool())
    })
    .flatten()
}
```

- [ ] **Step 5: Implement the `browser` module root**

Replace `src-tauri/src/browser/mod.rs` with:

```rust
//! The browser: a list of tabs (`model`), the rules for addresses (`policy`), and the WebView2
//! engine that renders them (`engine`). Functions here are safe to call from any thread.

mod engine;
pub mod model;
pub mod policy;
#[cfg(debug_assertions)]
pub mod selftest;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::{self, ThreadId};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use crate::error::AppError;
use model::{Rect, TabList, TabsSnapshot};

static MAIN_THREAD: OnceLock<ThreadId> = OnceLock::new();

/// Records the calling thread as the main thread. Call once from Tauri's `setup`.
pub fn init_main_thread() {
    let _ = MAIN_THREAD.set(thread::current().id());
}

/// Runs `f` on the main thread and returns its result. Runs it directly when already there.
pub fn on_main<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if MAIN_THREAD.get() == Some(&thread::current().id()) {
        return Some(f());
    }
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .ok()?;
    rx.recv_timeout(Duration::from_secs(60)).ok()
}

pub struct Browser {
    list: Mutex<TabList>,
    bounds: Mutex<Rect>,
    page_visible: AtomicBool,
    work_root: PathBuf,
}

impl Browser {
    /// `data_root` is the app's local data folder. Anything a previous run left in its
    /// `webview` folder is removed.
    pub fn new(data_root: &Path) -> Self {
        let work_root = data_root.join("webview");
        let _ = fs::remove_dir_all(&work_root);
        Self {
            list: Mutex::new(TabList::default()),
            bounds: Mutex::new(Rect::default()),
            page_visible: AtomicBool::new(true),
            work_root,
        }
    }

    pub fn with_list<T>(&self, f: impl FnOnce(&mut TabList) -> T) -> T {
        f(&mut self.list.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    pub fn snapshot(&self) -> TabsSnapshot {
        self.with_list(|list| list.snapshot())
    }

    pub fn media_active(&self) -> bool {
        self.with_list(|list| list.media_active())
    }

    pub fn bounds(&self) -> Rect {
        *self.bounds.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn page_visible(&self) -> bool {
        self.page_visible.load(Ordering::Relaxed)
    }

    pub fn work_root(&self) -> &Path {
        &self.work_root
    }
}

pub fn emit_tabs(app: &AppHandle) {
    let _ = app.emit("tabs-changed", app.state::<Browser>().snapshot());
}

/// Re-applies visibility and position of every tab, then tells the UI.
fn refresh(app: &AppHandle) {
    let handle = app.clone();
    on_main(app, move || engine::layout(&handle));
    emit_tabs(app);
}

pub fn open_tab(app: &AppHandle, input: Option<&str>, activate: bool) -> Result<u32, AppError> {
    let id = app
        .state::<Browser>()
        .with_list(|list| list.open(activate))
        .ok_or(AppError::TooManyTabs)?;
    match input {
        Some(input) => {
            if let Err(e) = navigate(app, id, input) {
                close_tab(app, id);
                return Err(e);
            }
        }
        None => refresh(app),
    }
    Ok(id)
}

pub fn navigate(app: &AppHandle, id: u32, input: &str) -> Result<(), AppError> {
    let url = policy::resolve_input(input).ok_or(AppError::InvalidAddress)?;
    let known = app.state::<Browser>().with_list(|list| {
        list.update(id, |tab| {
            tab.url = url.clone();
            tab.loading = true;
        })
    });
    if !known {
        return Err(AppError::NoSuchTab);
    }
    let handle = app.clone();
    let loaded = on_main(app, move || {
        let result = engine::load(&handle, id, &url);
        if result.is_ok() && handle.state::<Browser>().snapshot().active == Some(id) {
            engine::focus(id);
        }
        result
    })
    .unwrap_or_else(|| Err(AppError::Internal("main thread did not respond".into())));
    if loaded.is_err() {
        app.state::<Browser>().with_list(|list| list.update(id, |tab| tab.loading = false));
    }
    refresh(app);
    loaded
}

pub fn close_tab(app: &AppHandle, id: u32) {
    app.state::<Browser>().with_list(|list| list.close(id));
    on_main(app, move || engine::close(id));
    refresh(app);
}

pub fn activate_tab(app: &AppHandle, id: u32) {
    if app.state::<Browser>().with_list(|list| list.activate(id)) {
        refresh(app);
        on_main(app, move || engine::focus(id));
    }
}

pub fn cycle(app: &AppHandle, forward: bool) {
    if let Some(id) = app.state::<Browser>().with_list(|list| list.cycle(forward)) {
        refresh(app);
        on_main(app, move || engine::focus(id));
    }
}

/// `action` is one of "back", "forward", "reload", "stop".
pub fn history(app: &AppHandle, id: u32, action: &'static str) {
    on_main(app, move || engine::history(id, action));
}

/// Where the page area is, in CSS pixels relative to the window's top-left corner.
pub fn set_bounds(app: &AppHandle, x: f64, y: f64, width: f64, height: f64) {
    let scale = app
        .get_webview_window("main")
        .and_then(|window| window.scale_factor().ok())
        .unwrap_or(1.0);
    let browser = app.state::<Browser>();
    *browser.bounds.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
        model::to_physical(x, y, width, height, scale);
    let handle = app.clone();
    on_main(app, move || engine::layout(&handle));
}

/// False while the app's own UI needs the page area (settings, for example).
pub fn set_page_visible(app: &AppHandle, visible: bool) {
    app.state::<Browser>().page_visible.store(visible, Ordering::Relaxed);
    let handle = app.clone();
    on_main(app, move || engine::layout(&handle));
}

/// Asks every tab whether a video is playing. Called by the lock watcher.
pub fn probe_media(app: &AppHandle) {
    let handle = app.clone();
    on_main(app, move || engine::probe_media(&handle));
}

fn remove_dir_retrying(dir: PathBuf) {
    // WebView2's processes release their files a moment after the controllers close.
    thread::spawn(move || {
        for _ in 0..75 {
            match fs::remove_dir_all(&dir) {
                Ok(()) => return,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return,
                Err(_) => thread::sleep(Duration::from_millis(200)),
            }
        }
    });
}

/// Destroys every tab, forgets the tab list and deletes the working folder. Called on every
/// lock, before a different session opens, and at exit.
pub fn shutdown(app: &AppHandle) {
    let was_fullscreen = on_main(app, engine::was_fullscreen).unwrap_or(false);
    let work_dir = on_main(app, engine::close_all).flatten();
    app.state::<Browser>().with_list(|list| list.clear());
    emit_tabs(app);
    if was_fullscreen {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_fullscreen(false);
        }
    }
    if let Some(dir) = work_dir {
        remove_dir_retrying(dir);
    }
}
```

- [ ] **Step 6: Close the browser on every lock path**

In `src-tauri/src/lockwatch.rs`, replace `lock_app` with:

```rust
/// The single path by which the app locks: hide (for the panic key), destroy every tab and its
/// working folder, then close the session.
pub fn lock_app(app: &AppHandle, hide: bool) {
    if hide {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
    }
    crate::browser::shutdown(app);
    if app.state::<AppState>().lock() {
        let _ = app.emit("session-locked", ());
    }
}
```

In `src-tauri/src/lib.rs`:

Add to the imports: `use crate::browser::Browser;`

Replace the body of `.setup(|app| { ... })` with:

```rust
            browser::init_main_thread();
            let data_root = app.path().app_local_data_dir()?;
            let state = AppState::new(data_root.clone(), KdfParams::PRODUCTION)?;
            let hotkey = state.settings().panic_hotkey;
            app.manage(state);
            app.manage(Browser::new(&data_root));
            // A hotkey already taken by another program must not stop the app starting.
            let _ = app.global_shortcut().register(hotkey.as_str());
            lockwatch::spawn(app.handle().clone());
            #[cfg(debug_assertions)]
            if std::env::var_os("SLATE_SELFTEST").is_some() {
                let handle = app.handle().clone();
                std::thread::spawn(move || browser::selftest::run(handle));
            }
            Ok(())
```

Replace the `RunEvent::Exit` handler body with:

```rust
        if let RunEvent::Exit = event {
            // Destroys tabs and their working folder, removes an ephemeral session's folder,
            // and wipes keys before the process ends.
            browser::shutdown(app);
            app.state::<AppState>().lock();
        }
```

- [ ] **Step 7: Build and run the self-test**

Run: `cargo build --manifest-path src-tauri/Cargo.toml`
Expect: builds. COM call shapes that do not compile are fixed by matching the spike's
`rawtab.rs` or the `webview2-com` 0.39 docs; the behaviour each handler implements must not change.

Run:

```powershell
$env:SLATE_SELFTEST = "1"; cargo run --manifest-path src-tauri/Cargo.toml; $code = $LASTEXITCODE; Remove-Item Env:SLATE_SELFTEST; Get-Content "$env:TEMP\slate-selftest.log"; "exit code $code"
```

Expect: every line starts with `PASS` or `INFO`, the last line is `RESULT PASS`, exit code 0.
The app window may show a connection error for its own UI because the Vite server is not
running; that does not affect the test.

**If "no page text or cookie value on disk while open" fails, stop and report the file paths.**
That would mean InPrivate mode writes page content to disk, which the design assumes it does not.

- [ ] **Step 8: Prove the self-test can fail**

In `engine.rs`, temporarily change `args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)` to
`Ok(())` and remove the `PERMISSIONS_DENIED.fetch_add` line above it. Run the self-test command
again. Expect: `FAIL permission request denied`, `RESULT FAIL`, exit code 1. Restore both lines,
run again, expect `RESULT PASS`.

- [ ] **Step 9: Run the unit tests and commit**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: all pass.

```powershell
git add -A; git commit -m "Add WebView2 tab engine, lock integration, and browser self-test"
```

---

### Task 4: Commands, session switching, and pausing the idle lock during video

**Files:**
- Create: `src-tauri/src/browser/commands.rs`
- Modify: `src-tauri/src/browser/mod.rs` (add `pub mod commands;`)
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lockwatch.rs`, `src-tauri/src/lib.rs`
- Modify: `src-tauri/src/browser/selftest.rs`
- Test: inline in `lockwatch.rs`; self-test additions

**Interfaces:**
- Consumes: everything `browser` produced in Task 3; `state::AppState::with_session`.
- Produces:
  - `lockwatch::Probe` gains `pub media_active: bool`; `decide` never returns
    `LockReason::Idle` while it is true.
  - Tauri commands (JS names and arguments):
    `browser_tabs()` → `TabsSnapshot`; `browser_open({ input })` → tab id (`input` is a string
    or `null`); `browser_navigate({ id, input })`; `browser_close({ id })`;
    `browser_activate({ id })`; `browser_cycle({ forward })`; `browser_back({ id })`;
    `browser_forward({ id })`; `browser_reload({ id })`; `browser_stop({ id })`;
    `browser_set_bounds({ x, y, width, height })`; `browser_set_page_visible({ visible })`
  - Events to the UI: `tabs-changed` (payload `TabsSnapshot`), `focus-address` (no payload),
    `session-locked` (unchanged).

- [ ] **Step 1: Write the failing lock-decision tests**

In `src-tauri/src/lockwatch.rs` tests, change `quiet()` to:

```rust
    fn quiet() -> Probe {
        Probe { idle_secs: 0, tick_gap_secs: POLL_SECS, os_locked: false, media_active: false }
    }
```

and add:

```rust
    #[test]
    fn idle_lock_is_paused_while_media_plays() {
        let s = Settings::default();
        let watching = Probe { idle_secs: 99_999, media_active: true, ..quiet() };
        assert_eq!(decide(&watching, &s), None);
        assert_eq!(decide(&Probe { media_active: false, ..watching }, &s), Some(LockReason::Idle));
    }

    #[test]
    fn media_does_not_stop_windows_lock_or_resume_from_locking() {
        let s = Settings::default();
        assert_eq!(
            decide(&Probe { os_locked: true, media_active: true, ..quiet() }, &s),
            Some(LockReason::OsLocked)
        );
        assert_eq!(
            decide(&Probe { tick_gap_secs: RESUME_GAP_SECS, media_active: true, ..quiet() }, &s),
            Some(LockReason::Resumed)
        );
    }
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml lockwatch::`
Expect: compile error, "struct `Probe` has no field named `media_active`".

- [ ] **Step 2: Implement the idle-lock pause**

In `src-tauri/src/lockwatch.rs`:

Add the field to `Probe`:

```rust
pub struct Probe {
    pub idle_secs: u64,
    pub tick_gap_secs: u64,
    pub os_locked: bool,
    /// A tab is playing audio or video. Watching counts as activity.
    pub media_active: bool,
}
```

Change the idle branch of `decide` to:

```rust
    if settings.idle_lock_secs > 0 && !probe.media_active && probe.idle_secs >= settings.idle_lock_secs {
        return Some(LockReason::Idle);
    }
```

In `spawn`, replace the construction of `probe` with:

```rust
            // Answers to this probe arrive before the next tick and are read then.
            crate::browser::probe_media(&app);
            let probe = Probe {
                idle_secs: os::idle_secs(),
                tick_gap_secs,
                os_locked: os::os_locked(),
                media_active: app.state::<crate::browser::Browser>().media_active(),
            };
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml lockwatch::`
Expect: 7 passed.

- [ ] **Step 3: Add the browser commands**

Create `src-tauri/src/browser/commands.rs`:

```rust
use tauri::{AppHandle, State};

use crate::browser::model::TabsSnapshot;
use crate::browser::{self, Browser};
use crate::error::AppError;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

fn require_session(state: &AppState) -> CmdResult<()> {
    state.with_session(|_| Ok(()))
}

#[tauri::command]
pub fn browser_tabs(browser: State<'_, Browser>) -> TabsSnapshot {
    browser.snapshot()
}

#[tauri::command]
pub fn browser_open(
    app: AppHandle,
    state: State<'_, AppState>,
    input: Option<String>,
) -> CmdResult<u32> {
    require_session(&state)?;
    browser::open_tab(&app, input.as_deref(), true)
}

#[tauri::command]
pub fn browser_navigate(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u32,
    input: String,
) -> CmdResult<()> {
    require_session(&state)?;
    browser::navigate(&app, id, &input)
}

#[tauri::command]
pub fn browser_close(app: AppHandle, id: u32) {
    browser::close_tab(&app, id);
}

#[tauri::command]
pub fn browser_activate(app: AppHandle, id: u32) {
    browser::activate_tab(&app, id);
}

#[tauri::command]
pub fn browser_cycle(app: AppHandle, forward: bool) {
    browser::cycle(&app, forward);
}

#[tauri::command]
pub fn browser_back(app: AppHandle, id: u32) {
    browser::history(&app, id, "back");
}

#[tauri::command]
pub fn browser_forward(app: AppHandle, id: u32) {
    browser::history(&app, id, "forward");
}

#[tauri::command]
pub fn browser_reload(app: AppHandle, id: u32) {
    browser::history(&app, id, "reload");
}

#[tauri::command]
pub fn browser_stop(app: AppHandle, id: u32) {
    browser::history(&app, id, "stop");
}

#[tauri::command]
pub fn browser_set_bounds(app: AppHandle, x: f64, y: f64, width: f64, height: f64) {
    browser::set_bounds(&app, x, y, width, height);
}

#[tauri::command]
pub fn browser_set_page_visible(app: AppHandle, visible: bool) {
    browser::set_page_visible(&app, visible);
}
```

Add `pub mod commands;` to `src-tauri/src/browser/mod.rs`, above `mod engine;`.

In `src-tauri/src/lib.rs`, add to `generate_handler!` after `commands::set_settings,`:

```rust
            browser::commands::browser_tabs,
            browser::commands::browser_open,
            browser::commands::browser_navigate,
            browser::commands::browser_close,
            browser::commands::browser_activate,
            browser::commands::browser_cycle,
            browser::commands::browser_back,
            browser::commands::browser_forward,
            browser::commands::browser_reload,
            browser::commands::browser_stop,
            browser::commands::browser_set_bounds,
            browser::commands::browser_set_page_visible,
```

- [ ] **Step 4: Close the browser before any command replaces or removes the session**

`AppState::unlock`, `start_ephemeral`, `delete_current_profile` and `reset_everything` each close
the current session internally. The browser must be closed first so no tab outlives its session.

In `src-tauri/src/commands.rs`, replace those four commands with:

```rust
// `async` attribute: key derivation takes ~0.1 s per profile and must not block the UI thread.
#[tauri::command(async)]
pub fn unlock(app: AppHandle, state: State<'_, AppState>, passcode: String) -> CmdResult<ProfileInfo> {
    crate::browser::shutdown(&app);
    let result = state.unlock(&passcode);
    if matches!(result, Err(AppError::WrongPasscode)) {
        let delay = u64::from(state.failed_unlocks()).min(MAX_BACKOFF_SECS);
        thread::sleep(Duration::from_secs(delay));
    }
    result
}

#[tauri::command(async)]
pub fn start_ephemeral(app: AppHandle, state: State<'_, AppState>) -> CmdResult<ProfileInfo> {
    crate::browser::shutdown(&app);
    state.start_ephemeral()
}

#[tauri::command(async)]
pub fn delete_current_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    passcode: String,
) -> CmdResult<()> {
    state.with_session(|_| Ok(()))?;
    crate::browser::shutdown(&app);
    state.delete_current_profile(&passcode)
}

#[tauri::command(async)]
pub fn reset_everything(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    crate::browser::shutdown(&app);
    state.reset_everything()
}
```

Note: `delete_current_profile` closes the tabs even when the passcode then turns out wrong.
That is deliberate: a tab must never survive a session, and the order cannot be reversed
without splitting `AppState::delete_current_profile`.

- [ ] **Step 5: Extend the self-test**

In `src-tauri/src/browser/selftest.rs`, add a page to `page()`:

```rust
        "/video" => ("text/html",
            "<!doctype html><title>Selftest Video</title><body><canvas id=c width=64 height=64></canvas>\
             <video id=v muted playsinline></video><script>\
             const c=document.getElementById('c');const x=c.getContext('2d');\
             setInterval(()=>{x.fillStyle='#'+Math.floor(Math.random()*4095).toString(16).padStart(3,'0');x.fillRect(0,0,64,64)},50);\
             const v=document.getElementById('v');v.srcObject=c.captureStream(20);v.play();</script>".into()),
```

and insert these checks immediately before the comment `// Bad input.`:

```rust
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

    // Cycling and closing.
    browser::cycle(&app, true);
    report.check("cycle moves to another tab", browser.snapshot().active != Some(a), format!("{:?}", browser.snapshot().active));
    let before = browser.snapshot().tabs.len();
    browser::close_tab(&app, b);
    report.check("closing removes the tab", browser.snapshot().tabs.len() == before - 1, browser.snapshot().tabs.len());
    report.check("a closed tab has no page", engine::is_visible(&app, b).is_none(), "");
```

- [ ] **Step 6: Run everything**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: all pass.

Run the self-test command from Task 3 Step 7.
Expect: `RESULT PASS`, exit code 0, with the five new `PASS` lines present.

- [ ] **Step 7: Commit**

```powershell
git add -A; git commit -m "Add browser commands and pause idle lock while video plays"
```

---

### Task 5: Frontend — sidebar, toolbar and the browser screen

**Files:**
- Create: `src/browser/api.ts`, `src/browser/Sidebar.tsx`, `src/browser/Toolbar.tsx`
- Create: `src/browser/Sidebar.test.tsx`, `src/browser/Toolbar.test.tsx`
- Create: `src/screens/Browser.tsx`, `src/screens/Browser.test.tsx`
- Modify: `src/api.ts`, `src/App.tsx`, `src/App.test.tsx`, `src/styles.css`, `src/test-setup.ts`

**Interfaces:**
- Consumes: the commands, argument names and events listed in Task 4; the existing `Home`
  component and its props `{ profile, onProfileChange, onLocked }`; `api.lock`.
- Produces:
  - `browser/api.ts`: `type TabInfo = { id: number; url: string; title: string; loading: boolean; can_go_back: boolean; can_go_forward: boolean; audible: boolean }`,
    `type TabsSnapshot = { tabs: TabInfo[]; active: number | null }`,
    `type Bounds = { x: number; y: number; width: number; height: number }`,
    `const browserApi` with `tabs`, `open`, `navigate`, `close`, `activate`, `cycle`, `back`,
    `forward`, `reload`, `stop`, `setBounds`, `setPageVisible`, `onTabsChanged`, `onFocusAddress`
  - `Sidebar` props: `{ tabs: TabInfo[]; active: number | null; collapsed: boolean; onToggleCollapsed: () => void; onSettings: () => void; onLock: () => void }`
  - `Toolbar` props: `{ tab: TabInfo | null; addressRef: RefObject<HTMLInputElement | null> }`
  - `Browser` props: `{ profile: ProfileInfo; onProfileChange: (info: ProfileInfo) => void; onLocked: () => void }`

- [ ] **Step 1: API layer and test setup**

Create `src/browser/api.ts`:

```ts
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type TabInfo = {
  id: number;
  url: string;
  title: string;
  loading: boolean;
  can_go_back: boolean;
  can_go_forward: boolean;
  audible: boolean;
};

export type TabsSnapshot = { tabs: TabInfo[]; active: number | null };

export type Bounds = { x: number; y: number; width: number; height: number };

export const browserApi = {
  tabs: () => invoke<TabsSnapshot>("browser_tabs"),
  open: (input?: string) => invoke<number>("browser_open", { input: input ?? null }),
  navigate: (id: number, input: string) => invoke<void>("browser_navigate", { id, input }),
  close: (id: number) => invoke<void>("browser_close", { id }),
  activate: (id: number) => invoke<void>("browser_activate", { id }),
  cycle: (forward: boolean) => invoke<void>("browser_cycle", { forward }),
  back: (id: number) => invoke<void>("browser_back", { id }),
  forward: (id: number) => invoke<void>("browser_forward", { id }),
  reload: (id: number) => invoke<void>("browser_reload", { id }),
  stop: (id: number) => invoke<void>("browser_stop", { id }),
  setBounds: (bounds: Bounds) => invoke<void>("browser_set_bounds", bounds),
  setPageVisible: (visible: boolean) => invoke<void>("browser_set_page_visible", { visible }),
  onTabsChanged: (handler: (snapshot: TabsSnapshot) => void): Promise<UnlistenFn> =>
    listen<TabsSnapshot>("tabs-changed", (event) => handler(event.payload)),
  onFocusAddress: (handler: () => void): Promise<UnlistenFn> =>
    listen("focus-address", () => handler()),
};
```

In `src/api.ts`, add to `MESSAGES`:

```ts
  too_many_tabs: "Too many tabs are open.",
  invalid_address: "Enter an address or a search.",
  no_such_tab: "That tab is no longer open.",
```

Replace `src/test-setup.ts` with:

```ts
import "@testing-library/jest-dom/vitest";

// jsdom has no ResizeObserver; the browser screen only needs it to exist.
class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}

globalThis.ResizeObserver ??= ResizeObserverStub as unknown as typeof ResizeObserver;
```

- [ ] **Step 2: Write the failing Sidebar tests**

Create `src/browser/Sidebar.test.tsx`:

```tsx
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Sidebar from "./Sidebar";
import { browserApi, type TabInfo } from "./api";

vi.mock("./api", () => ({
  browserApi: { open: vi.fn(), close: vi.fn(), activate: vi.fn() },
}));

const mocked = vi.mocked(browserApi);

function tab(id: number, title: string, extra: Partial<TabInfo> = {}): TabInfo {
  return {
    id,
    url: `https://example.com/${id}`,
    title,
    loading: false,
    can_go_back: false,
    can_go_forward: false,
    audible: false,
    ...extra,
  };
}

function renderSidebar(collapsed = false) {
  const handlers = { onToggleCollapsed: vi.fn(), onSettings: vi.fn(), onLock: vi.fn() };
  render(
    <Sidebar
      tabs={[tab(1, "First"), tab(2, "Second", { audible: true })]}
      active={2}
      collapsed={collapsed}
      {...handlers}
    />,
  );
  return handlers;
}

beforeEach(() => {
  vi.clearAllMocks();
});

test("lists tabs and marks the active one", () => {
  renderSidebar();
  const tabs = within(screen.getByRole("navigation", { name: "Tabs" }));
  expect(tabs.getByRole("button", { name: "First" })).not.toHaveAttribute("aria-current");
  expect(tabs.getByRole("button", { name: "Second, playing audio" })).toHaveAttribute("aria-current", "page");
});

test("clicking a tab activates it", async () => {
  renderSidebar();
  await userEvent.click(screen.getByRole("button", { name: "First" }));
  expect(mocked.activate).toHaveBeenCalledWith(1);
});

test("each tab has its own close button", async () => {
  renderSidebar();
  await userEvent.click(screen.getByRole("button", { name: "Close First" }));
  expect(mocked.close).toHaveBeenCalledWith(1);
  expect(mocked.activate).not.toHaveBeenCalled();
});

test("new tab, settings and lock", async () => {
  const handlers = renderSidebar();
  await userEvent.click(screen.getByRole("button", { name: "New tab" }));
  expect(mocked.open).toHaveBeenCalledWith();
  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(handlers.onSettings).toHaveBeenCalledTimes(1);
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(handlers.onLock).toHaveBeenCalledTimes(1);
});

test("the collapse button says what it will do", async () => {
  const handlers = renderSidebar(false);
  await userEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
  expect(handlers.onToggleCollapsed).toHaveBeenCalledTimes(1);
});

test("a collapsed sidebar still names every control", () => {
  renderSidebar(true);
  expect(screen.getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "First" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Lock" })).toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: FAIL, "Failed to resolve import ./Sidebar".

- [ ] **Step 3: Implement Sidebar**

Create `src/browser/Sidebar.tsx`:

```tsx
import { browserApi, type TabInfo } from "./api";

type Props = {
  tabs: TabInfo[];
  active: number | null;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  onSettings: () => void;
  onLock: () => void;
};

function tabLabel(tab: TabInfo): string {
  const title = tab.title || tab.url || "New tab";
  return tab.audible ? `${title}, playing audio` : title;
}

export default function Sidebar({
  tabs,
  active,
  collapsed,
  onToggleCollapsed,
  onSettings,
  onLock,
}: Props) {
  return (
    <aside className="sidebar">
      <button
        type="button"
        className="sidebar-action"
        aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
        onClick={onToggleCollapsed}
      >
        <span aria-hidden="true">{collapsed ? "»" : "«"}</span>
      </button>
      <nav aria-label="Tabs" className="tab-list">
        {tabs.map((tab) => (
          <div key={tab.id} className={tab.id === active ? "tab active" : "tab"}>
            <button
              type="button"
              className="tab-title"
              aria-label={tabLabel(tab)}
              aria-current={tab.id === active ? "page" : undefined}
              title={tab.title}
              onClick={() => void browserApi.activate(tab.id)}
            >
              <span aria-hidden="true">
                {tab.audible ? "♪ " : ""}
                {collapsed ? (tab.title || "•").slice(0, 1).toUpperCase() : tab.title || tab.url}
              </span>
            </button>
            {!collapsed && (
              <button
                type="button"
                className="tab-close"
                aria-label={`Close ${tab.title || "tab"}`}
                onClick={() => void browserApi.close(tab.id)}
              >
                <span aria-hidden="true">×</span>
              </button>
            )}
          </div>
        ))}
      </nav>
      <button
        type="button"
        className="sidebar-action"
        aria-label="New tab"
        onClick={() => void browserApi.open()}
      >
        <span aria-hidden="true">{collapsed ? "+" : "+ New tab"}</span>
      </button>
      <div className="sidebar-spacer" />
      <button type="button" className="sidebar-action" aria-label="Settings" onClick={onSettings}>
        <span aria-hidden="true">{collapsed ? "⚙" : "Settings"}</span>
      </button>
      <button type="button" className="sidebar-action" aria-label="Lock" onClick={onLock}>
        <span aria-hidden="true">{collapsed ? "🔒" : "Lock"}</span>
      </button>
    </aside>
  );
}
```

Run: `pnpm test`
Expect: the 6 Sidebar tests pass.

- [ ] **Step 4: Write the failing Toolbar tests**

Create `src/browser/Toolbar.test.tsx`:

```tsx
import { createRef } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Toolbar from "./Toolbar";
import { browserApi, type TabInfo } from "./api";

vi.mock("./api", () => ({
  browserApi: {
    navigate: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    reload: vi.fn(),
    stop: vi.fn(),
  },
}));

const mocked = vi.mocked(browserApi);

const base: TabInfo = {
  id: 7,
  url: "https://example.com/page",
  title: "Example",
  loading: false,
  can_go_back: true,
  can_go_forward: false,
  audible: false,
};

function renderToolbar(tab: TabInfo | null = base) {
  const addressRef = createRef<HTMLInputElement>();
  const view = render(<Toolbar tab={tab} addressRef={addressRef} />);
  return { addressRef, ...view };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.navigate.mockResolvedValue();
});

test("shows the tab's address and exposes the input through the ref", () => {
  const { addressRef } = renderToolbar();
  const address = screen.getByLabelText("Address or search");
  expect(address).toHaveValue("https://example.com/page");
  expect(addressRef.current).toBe(address);
});

test("typing and pressing Enter navigates the tab", async () => {
  renderToolbar();
  const address = screen.getByLabelText("Address or search");
  await userEvent.clear(address);
  await userEvent.type(address, "cats{Enter}");
  expect(mocked.navigate).toHaveBeenCalledWith(7, "cats");
});

test("Escape abandons the edit and shows the tab's address again", async () => {
  renderToolbar();
  const address = screen.getByLabelText("Address or search");
  await userEvent.clear(address);
  await userEvent.type(address, "half typed{Escape}");
  expect(address).toHaveValue("https://example.com/page");
  expect(mocked.navigate).not.toHaveBeenCalled();
});

test("the address follows the tab when it is not being edited", () => {
  const { rerender, addressRef } = renderToolbar();
  rerender(<Toolbar tab={{ ...base, url: "https://example.com/next" }} addressRef={addressRef} />);
  expect(screen.getByLabelText("Address or search")).toHaveValue("https://example.com/next");
});

test("back and forward follow the tab's history", async () => {
  renderToolbar();
  expect(screen.getByRole("button", { name: "Forward" })).toBeDisabled();
  await userEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(mocked.back).toHaveBeenCalledWith(7);
});

test("reload becomes stop while loading", async () => {
  const { rerender, addressRef } = renderToolbar();
  await userEvent.click(screen.getByRole("button", { name: "Reload" }));
  expect(mocked.reload).toHaveBeenCalledWith(7);
  rerender(<Toolbar tab={{ ...base, loading: true }} addressRef={addressRef} />);
  await userEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(mocked.stop).toHaveBeenCalledWith(7);
});

test("a failed navigation shows why", async () => {
  mocked.navigate.mockRejectedValue("invalid_address");
  renderToolbar();
  const address = screen.getByLabelText("Address or search");
  await userEvent.clear(address);
  await userEvent.type(address, " {Enter}");
  expect(await screen.findByRole("alert")).toHaveTextContent("Enter an address or a search.");
});

test("with no tab everything is disabled", () => {
  renderToolbar(null);
  expect(screen.getByLabelText("Address or search")).toBeDisabled();
  expect(screen.getByRole("button", { name: "Back" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Reload" })).toBeDisabled();
});
```

Run: `pnpm test`
Expect: FAIL, "Failed to resolve import ./Toolbar".

- [ ] **Step 5: Implement Toolbar**

Create `src/browser/Toolbar.tsx`:

```tsx
import { useState, type FormEvent, type KeyboardEvent, type RefObject } from "react";
import { errorMessage } from "../api";
import { browserApi, type TabInfo } from "./api";

type Props = {
  tab: TabInfo | null;
  addressRef: RefObject<HTMLInputElement | null>;
};

export default function Toolbar({ tab, addressRef }: Props) {
  // While the field has focus it shows what the user is typing; otherwise the tab's address.
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState("");
  const value = draft ?? tab?.url ?? "";

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!tab) return;
    setError("");
    try {
      await browserApi.navigate(tab.id, value);
      setDraft(null);
      addressRef.current?.blur();
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Escape") {
      setDraft(null);
      setError("");
      event.currentTarget.blur();
    }
  }

  return (
    <form className="toolbar" onSubmit={submit}>
      <button
        type="button"
        aria-label="Back"
        disabled={!tab?.can_go_back}
        onClick={() => tab && void browserApi.back(tab.id)}
      >
        <span aria-hidden="true">←</span>
      </button>
      <button
        type="button"
        aria-label="Forward"
        disabled={!tab?.can_go_forward}
        onClick={() => tab && void browserApi.forward(tab.id)}
      >
        <span aria-hidden="true">→</span>
      </button>
      {tab?.loading ? (
        <button type="button" aria-label="Stop" onClick={() => void browserApi.stop(tab.id)}>
          <span aria-hidden="true">✕</span>
        </button>
      ) : (
        <button
          type="button"
          aria-label="Reload"
          disabled={!tab || tab.url === ""}
          onClick={() => tab && void browserApi.reload(tab.id)}
        >
          <span aria-hidden="true">⟳</span>
        </button>
      )}
      <input
        ref={addressRef}
        type="text"
        className="address"
        aria-label="Address or search"
        placeholder="Search or enter address"
        autoComplete="off"
        spellCheck={false}
        disabled={!tab}
        value={value}
        onFocus={(e) => {
          setDraft(tab?.url ?? "");
          e.currentTarget.select();
        }}
        onBlur={() => setDraft(null)}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={onKeyDown}
      />
      {error && (
        <span className="toolbar-error" role="alert">
          {error}
        </span>
      )}
    </form>
  );
}
```

Run: `pnpm test`
Expect: the 8 Toolbar tests pass. If "Escape abandons the edit" fails because `blur` fires
before the state update, keep the behaviour (field shows the tab's address, nothing navigates)
and adjust the handler order, not the test.

- [ ] **Step 6: Write the failing Browser screen tests**

Create `src/screens/Browser.test.tsx`:

```tsx
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Browser from "./Browser";
import { api } from "../api";
import { browserApi, type TabsSnapshot } from "../browser/api";

let tabsHandler: ((snapshot: TabsSnapshot) => void) | undefined;
let focusHandler: (() => void) | undefined;

vi.mock("../browser/api", () => ({
  browserApi: {
    tabs: vi.fn(),
    open: vi.fn(),
    navigate: vi.fn(),
    close: vi.fn(),
    activate: vi.fn(),
    cycle: vi.fn(),
    back: vi.fn(),
    forward: vi.fn(),
    reload: vi.fn(),
    stop: vi.fn(),
    setBounds: vi.fn(),
    setPageVisible: vi.fn(),
    onTabsChanged: vi.fn(async (handler: (snapshot: TabsSnapshot) => void) => {
      tabsHandler = handler;
      return () => {};
    }),
    onFocusAddress: vi.fn(async (handler: () => void) => {
      focusHandler = handler;
      return () => {};
    }),
  },
}));

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return { ...actual, api: { lock: vi.fn(), getSettings: vi.fn() } };
});

const mockedBrowser = vi.mocked(browserApi);
const mockedApi = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

const oneTab: TabsSnapshot = {
  tabs: [
    {
      id: 1,
      url: "https://example.com/",
      title: "Example",
      loading: false,
      can_go_back: false,
      can_go_forward: false,
      audible: false,
    },
  ],
  active: 1,
};

const blankTab: TabsSnapshot = {
  tabs: [{ ...oneTab.tabs[0], url: "", title: "New tab" }],
  active: 1,
};

function renderBrowser() {
  const onLocked = vi.fn();
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={onLocked} />);
  return { onLocked };
}

beforeEach(() => {
  vi.clearAllMocks();
  tabsHandler = undefined;
  focusHandler = undefined;
  mockedBrowser.open.mockResolvedValue(1);
  mockedBrowser.setBounds.mockResolvedValue();
  mockedBrowser.setPageVisible.mockResolvedValue();
  mockedApi.lock.mockResolvedValue();
  mockedApi.getSettings.mockResolvedValue({
    panic_hotkey: "Ctrl+Shift+F12",
    idle_lock_secs: 300,
    lock_on_minimize: true,
    lock_on_os_lock: true,
  });
});

test("opens a first tab when there are none", async () => {
  mockedBrowser.tabs.mockResolvedValue({ tabs: [], active: null });
  renderBrowser();
  await vi.waitFor(() => expect(mockedBrowser.open).toHaveBeenCalledTimes(1));
});

test("shows existing tabs without opening another", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  expect(await screen.findByRole("button", { name: "Example" })).toBeInTheDocument();
  expect(screen.getByLabelText("Address or search")).toHaveValue("https://example.com/");
  expect(mockedBrowser.open).not.toHaveBeenCalled();
});

test("reports the page area and shows it", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  expect(mockedBrowser.setBounds).toHaveBeenCalledWith(
    expect.objectContaining({ x: expect.any(Number), y: expect.any(Number), width: expect.any(Number), height: expect.any(Number) }),
  );
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
});

test("follows tab changes from the backend", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  act(() => tabsHandler?.({ tabs: [{ ...oneTab.tabs[0], title: "Renamed" }], active: 1 }));
  expect(screen.getByRole("button", { name: "Renamed" })).toBeInTheDocument();
});

test("a blank tab shows the start page hint", async () => {
  mockedBrowser.tabs.mockResolvedValue(blankTab);
  renderBrowser();
  expect(await screen.findByText("Type an address or a search above.")).toBeInTheDocument();
});

test("settings hides the page and shows profile management; back restores it", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Settings" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  expect(screen.getByRole("heading", { name: "Notes" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Back to browsing" }));
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
  expect(screen.queryByRole("heading", { name: "Notes" })).not.toBeInTheDocument();
});

test("lock asks the backend, then reports locked", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  const { onLocked } = renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(mockedApi.lock).toHaveBeenCalledTimes(1);
  expect(onLocked).toHaveBeenCalledTimes(1);
});

test("keyboard shortcuts in the app's own UI", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.keyboard("{Control>}t{/Control}");
  expect(mockedBrowser.open).toHaveBeenCalledTimes(1);
  await userEvent.keyboard("{Control>}w{/Control}");
  expect(mockedBrowser.close).toHaveBeenCalledWith(1);
  await userEvent.keyboard("{Control>}{Tab}{/Control}");
  expect(mockedBrowser.cycle).toHaveBeenCalledWith(true);
  await userEvent.keyboard("{Control>}l{/Control}");
  expect(screen.getByLabelText("Address or search")).toHaveFocus();
});

test("a focus-address event from a page focuses the address bar", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  act(() => focusHandler?.());
  expect(screen.getByLabelText("Address or search")).toHaveFocus();
});

test("the sidebar collapses and expands", async () => {
  mockedBrowser.tabs.mockResolvedValue(oneTab);
  renderBrowser();
  await screen.findByRole("button", { name: "Example" });
  await userEvent.click(screen.getByRole("button", { name: "Collapse sidebar" }));
  expect(screen.getByRole("button", { name: "Expand sidebar" })).toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: FAIL, "Failed to resolve import ./Browser".

- [ ] **Step 7: Implement the Browser screen**

Create `src/screens/Browser.tsx`:

```tsx
import { useEffect, useRef, useState } from "react";
import { api, type ProfileInfo } from "../api";
import { browserApi, type TabsSnapshot } from "../browser/api";
import Sidebar from "../browser/Sidebar";
import Toolbar from "../browser/Toolbar";
import Home from "./Home";

type Props = {
  profile: ProfileInfo;
  onProfileChange: (info: ProfileInfo) => void;
  onLocked: () => void;
};

type View = "page" | "settings";

export default function Browser({ profile, onProfileChange, onLocked }: Props) {
  const [snapshot, setSnapshot] = useState<TabsSnapshot>({ tabs: [], active: null });
  const [view, setView] = useState<View>("page");
  const [collapsed, setCollapsed] = useState(false);
  const pageRef = useRef<HTMLDivElement>(null);
  const addressRef = useRef<HTMLInputElement>(null);
  const activeRef = useRef<number | null>(null);
  activeRef.current = snapshot.active;

  const activeTab = snapshot.tabs.find((tab) => tab.id === snapshot.active) ?? null;

  function focusAddress() {
    setView("page");
    addressRef.current?.focus();
    addressRef.current?.select();
  }

  // Load the tab list, open a first tab if there is none, and follow backend events.
  useEffect(() => {
    let cancelled = false;
    void browserApi.tabs().then((current) => {
      if (cancelled) return;
      setSnapshot(current);
      if (current.tabs.length === 0) void browserApi.open();
    });
    const stopTabs = browserApi.onTabsChanged((next) => {
      if (!cancelled) setSnapshot(next);
    });
    const stopFocus = browserApi.onFocusAddress(() => {
      if (!cancelled) focusAddress();
    });
    return () => {
      cancelled = true;
      void stopTabs.then((stop) => stop());
      void stopFocus.then((stop) => stop());
    };
  }, []);

  // Tell the backend where the page area is; the native tab is laid exactly over it.
  useEffect(() => {
    const element = pageRef.current;
    if (!element) return;
    const report = () => {
      const rect = element.getBoundingClientRect();
      void browserApi.setBounds({ x: rect.left, y: rect.top, width: rect.width, height: rect.height });
    };
    report();
    const observer = new ResizeObserver(report);
    observer.observe(element);
    window.addEventListener("resize", report);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", report);
    };
  }, []);

  // The native tab covers the page area, so it must be hidden while the app's UI needs it.
  useEffect(() => {
    void browserApi.setPageVisible(view === "page");
  }, [view]);

  // The same shortcuts a page handles (see policy::shortcut), for when focus is in the app UI.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.ctrlKey || event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === "t" && !event.shiftKey) {
        event.preventDefault();
        void browserApi.open();
        focusAddress();
      } else if (key === "w" && !event.shiftKey) {
        event.preventDefault();
        if (activeRef.current !== null) void browserApi.close(activeRef.current);
      } else if (key === "l" && !event.shiftKey) {
        event.preventDefault();
        focusAddress();
      } else if (key === "tab") {
        event.preventDefault();
        void browserApi.cycle(!event.shiftKey);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  async function lock() {
    await api.lock();
    onLocked();
  }

  return (
    <div className={collapsed ? "browser collapsed" : "browser"}>
      <Sidebar
        tabs={snapshot.tabs}
        active={snapshot.active}
        collapsed={collapsed}
        onToggleCollapsed={() => setCollapsed((value) => !value)}
        onSettings={() => setView("settings")}
        onLock={() => void lock()}
      />
      <div className="browser-main">
        <Toolbar key={activeTab?.id ?? "none"} tab={activeTab} addressRef={addressRef} />
        <div className="page-area" ref={pageRef}>
          {view === "settings" && (
            <div className="settings-view">
              <button type="button" onClick={() => setView("page")}>
                Back to browsing
              </button>
              <Home profile={profile} onProfileChange={onProfileChange} onLocked={onLocked} />
            </div>
          )}
          {view === "page" && activeTab?.url === "" && (
            <p className="start-page">Type an address or a search above.</p>
          )}
        </div>
      </div>
    </div>
  );
}
```

Append to `src/styles.css`:

```css
.browser { display: flex; height: 100vh; overflow: hidden; }
.sidebar {
  width: 220px; flex: none; display: flex; flex-direction: column; gap: 4px;
  padding: 8px; box-sizing: border-box; background: #1b1e24; border-right: 1px solid #2a2e37;
}
.browser.collapsed .sidebar { width: 52px; }
.sidebar button, .toolbar button { margin-top: 0; }
.sidebar-action { text-align: left; white-space: nowrap; overflow: hidden; }
.browser.collapsed .sidebar-action { text-align: center; padding-left: 0; padding-right: 0; }
.sidebar-spacer { flex: 1; }
.tab-list { display: flex; flex-direction: column; gap: 2px; overflow-y: auto; min-height: 0; }
.tab { display: flex; border-radius: 6px; }
.tab.active { background: #2f3542; }
.tab-title {
  flex: 1; min-width: 0; text-align: left; border: none; background: transparent;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.browser.collapsed .tab-title { text-align: center; padding-left: 0; padding-right: 0; }
.tab-close { flex: none; border: none; background: transparent; padding: 9px 10px; color: #a8aebb; }
.tab-close:hover, .tab-title:hover { background: #363c4a; }
.browser-main { flex: 1; min-width: 0; display: flex; flex-direction: column; }
.toolbar { display: flex; align-items: center; gap: 6px; padding: 8px; border-bottom: 1px solid #2a2e37; }
.toolbar .address { flex: 1; min-width: 0; }
.toolbar-error { color: #ff8787; white-space: nowrap; }
.page-area { flex: 1; min-height: 0; position: relative; overflow: auto; }
.start-page { color: #a8aebb; text-align: center; margin-top: 20vh; }
.settings-view { padding: 16px 24px; }
.settings-view main { padding-top: 16px; }
```

Run: `pnpm test`
Expect: the 10 Browser tests pass.

- [ ] **Step 8: Switch App to the browser screen**

Replace `src/App.test.tsx`:

```tsx
import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./api";
import { browserApi } from "./browser/api";

let lockedHandler: (() => void) | undefined;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_event: string, handler: () => void) => {
    lockedHandler = handler;
    return () => {};
  }),
}));

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return { ...actual, api: { sessionStatus: vi.fn(), getSettings: vi.fn() } };
});

vi.mock("./browser/api", () => ({
  browserApi: {
    tabs: vi.fn(),
    open: vi.fn(),
    setBounds: vi.fn(),
    setPageVisible: vi.fn(),
    onTabsChanged: vi.fn(async () => () => {}),
    onFocusAddress: vi.fn(async () => () => {}),
  },
}));

const mocked = vi.mocked(api);
const mockedBrowser = vi.mocked(browserApi);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
  lockedHandler = undefined;
  mockedBrowser.tabs.mockResolvedValue({ tabs: [], active: null });
  mockedBrowser.open.mockResolvedValue(1);
  mockedBrowser.setBounds.mockResolvedValue();
  mockedBrowser.setPageVisible.mockResolvedValue();
});

test("shows the launch screen when no session is open", async () => {
  mocked.sessionStatus.mockResolvedValue(null);
  render(<App />);
  expect(await screen.findByLabelText("Passcode")).toBeInTheDocument();
  expect(screen.queryByRole("navigation", { name: "Tabs" })).not.toBeInTheDocument();
});

test("an open session shows the browser, and a backend lock returns to launch", async () => {
  mocked.sessionStatus.mockResolvedValue(profile);
  render(<App />);
  expect(await screen.findByRole("navigation", { name: "Tabs" })).toBeInTheDocument();
  expect(screen.getByLabelText("Address or search")).toBeInTheDocument();
  act(() => lockedHandler?.());
  expect(await screen.findByLabelText("Passcode")).toBeInTheDocument();
  expect(screen.queryByRole("navigation", { name: "Tabs" })).not.toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: the second App test FAILS (App still renders `Home`).

In `src/App.tsx`, replace the `Home` import with `import Browser from "./screens/Browser";`
and replace the final `return` with:

```tsx
  return (
    <Browser
      key={profile.id}
      profile={profile}
      onProfileChange={setProfile}
      onLocked={() => setProfile(null)}
    />
  );
```

- [ ] **Step 9: Run all frontend checks**

Run: `pnpm test`
Expect: 39 passed (Launch 6, Home 7, App 2, Sidebar 6, Toolbar 8, Browser 10).

Run: `pnpm build`
Expect: no TypeScript errors.

- [ ] **Step 10: See it work**

Run: `pnpm tauri dev`
Start an ephemeral session, type `example.com`, press Enter.
Expect: the page appears to the right of the sidebar and below the toolbar, exactly filling the
area; resizing the window and collapsing the sidebar keep it aligned; Settings hides the page
and shows profile management; Lock returns to the launch screen with no page left behind.

- [ ] **Step 11: Commit**

```powershell
git add -A; git commit -m "Add browser screen with sidebar tabs and address bar"
```

---

### Task 6: End-to-end verification on the release build

**Files:**
- Create: `docs/verification/2026-12-03-browser-shell.md`

- [ ] **Step 1: Run every automated check**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Run: `pnpm test`
Run the self-test command from Task 3 Step 7.
Expect: all pass; `RESULT PASS`. Record the counts and paste the self-test log into the
verification file.

- [ ] **Step 2: Confirm the release build has no self-test**

Run: `pnpm tauri build`

Run:

```powershell
$env:SLATE_SELFTEST = "1"; Start-Process -FilePath "src-tauri\target\release\slate.exe"; Start-Sleep 8; Remove-Item Env:SLATE_SELFTEST; Test-Path "$env:TEMP\slate-selftest.log"
```

Delete `%TEMP%\slate-selftest.log` before running. Expect: `False`, and the app is sitting on
its launch screen. Close it.

- [ ] **Step 3: Walk the checklist on `slate.exe`, recording pass/fail and evidence**

1. Ephemeral session, load a video site, play a video: it plays with sound; the tab shows the
   audio mark in the sidebar.
2. Fullscreen the video: it fills the whole screen with no sidebar or toolbar. Escape restores
   the normal layout with the page correctly aligned.
3. Set idle lock to 1 minute. Play a video muted and leave the machine untouched for 3
   minutes: the app does not lock. Pause the video and wait 70 seconds: it locks.
4. Open 5 tabs on different sites. Switch with the sidebar, `Ctrl+Tab` and `Ctrl+Shift+Tab`,
   with focus in a page and with focus in the address bar.
5. `Ctrl+T` opens a tab and focuses the address bar; `Ctrl+L` focuses it; `Ctrl+W` closes the
   active tab; all three work from inside a page.
6. Middle-click a link: it opens as a background tab. A site that opens popups by itself does
   not get new tabs.
7. Click a download link (any file): nothing is saved to the Downloads folder.
8. A site asking for location or notifications gets no prompt and no access.
9. Resize the window, maximise, restore, collapse and expand the sidebar: the page always
   exactly fills the page area, at 100% and at one other display scale if available.
10. Panic key while a video plays: the window and sound are gone at once. Press again: launch
    screen. `%LOCALAPPDATA%\app.slate.desktop\webview` is empty within 15 seconds.
11. Lock from the sidebar, minimise, and `Win+L`: each returns to the launch screen with no
    sound continuing and the `webview` folder emptied.
12. Unlock a profile after an ephemeral session: no tabs, cookies or logins carry over (sign in
    to any site in one session; it is signed out in the next).
13. Close the app with the window X while tabs are open: no `slate.exe` or its
    `msedgewebview2.exe` children remain in Task Manager after 10 seconds; `webview` is empty
    at next launch.
14. Snipping Tool capture with a page showing: the page area is black, like the rest of the window.
15. Memory in Task Manager (`slate.exe` plus its `msedgewebview2.exe` children): on the launch
    screen, with 1 tab on a video page, and with 5 tabs. Record all three.

- [ ] **Step 4: Fix anything that failed**

For each failure use the `systematic-debugging` skill, add a self-test or unit check where one
is possible, fix, and re-run that item. Do not mark the task done with a failed item; report it.

Item 14 is the one most likely to need work: the tab is a separate native child window and may
not inherit the main window's capture exclusion. If the page is visible in the capture, report
it rather than shipping; the fix (setting display affinity on each tab's container) is small
but must be verified.

- [ ] **Step 5: Commit**

```powershell
git add -A; git commit -m "Record browser shell verification results"
```

---

## Not in this plan

### Plan 2b: Blocking and hardening (to be written after 2a runs)

- Brave `adblock` engine with bundled EasyList and EasyPrivacy, applied in
  `WebResourceRequested` for every source kind. The spike saw page, iframe and service-worker
  requests there, and blocked 12 of 12 tile requests inside a cross-origin iframe.
- Per-site "blocking off" switch in the toolbar; manual list update button.
- Popup policy replacing Task 3's interim rule: same-site becomes a background tab, cross-site
  goes to a sidebar counter.
- HTTPS-first with a warning before HTTP; strict tracking prevention on the profile;
  cross-site referrer trimming.
- Encrypted DNS: test whether WebView2 accepts the Chromium setting; fall back to Windows 11's.
- Known gaps to decide there: WebSockets are invisible to `WebResourceRequested` and to the
  DevTools block list (spike result); only a local proxy refused them. The spike's proxy log
  also showed WebView2 itself contacting `config.edge.skype.com`, which a proxy could refuse.

### Plan 2c: Persistence (to be written after 2b)

- Cookie snapshots into the encrypted database every 30 seconds and on normal lock, restored
  before the first tab loads. The spike restored cookies identically, including expiry and flags.
- Open tabs restored lazily after unlock (the tab list already supports tabs with no live page).
- Bookmarks with a start-page grid; history with an off switch and clear; address suggestions
  that push the page down instead of overlapping it.

## Open questions for the user

1. **Search engine** is DuckDuckGo, fixed in code for now. A setting arrives with 2c unless you
   want a different default today.
2. **Deleting a profile closes all tabs first**, even if the passcode you then type is wrong.
   Say if that is a problem.
