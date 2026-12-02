# Slate Piece 2b: Blocking and Hardening — Implementation Plan

> **To execute:** use the `executing-plans` skill. Steps use `- [ ]` for tracking.

**Goal:** Pages in Slate load without ads and trackers, cannot open windows on their own, are
loaded over HTTPS unless the user says otherwise, and tell other sites nothing about where the
user came from.

**Architecture:** A pure module (`browser::blocker`) wraps Brave's `adblock` engine and defines
"same site". The engine cannot move between threads, so it is built and serialised on a worker
thread and lives in a main-thread slot inside `browser::engine`, where one `WebResourceRequested`
handler per tab asks it about every request. Popup rules, the HTTPS-first rules and their
per-tab state machine are pure functions in `browser::policy` and `browser::model`; the engine
only feeds them events. The React UI gains a blocking switch in the toolbar, a held-popups list
in the sidebar, an HTTP warning in the page area and an "update lists" control in settings.

**Tech stack:** as plan 2a, plus `adblock` 0.13 (MPL-2.0), `psl` 2, `url` 2 and `ureq` 3.

## Scope

In this plan: network-level ad and tracker blocking with EasyList and EasyPrivacy, a per-site
off switch, the popup policy, HTTPS-first with a warning, strict tracking prevention, cross-site
referrer removal, and a manual list update.

**Deliberately not in this plan** (see "Open questions for the user"):

- Encrypted DNS, WebSocket blocking, and WebView2's own contact with Microsoft
  (`config.edge.skype.com`). The spike showed none of these can be controlled from the request
  hook; one loopback proxy solves all three, so they move together to a later plan ("2d").
- Cosmetic filtering and scriptlets (hiding empty ad boxes, YouTube-style in-stream ads). They
  need script injected into pages, which plan 2a forbade without a design.

## What is already known

- Spike (`git show spike/webview-risks:src-tauri/src/rawtab.rs`): `WebResourceRequested`,
  registered with `AddWebResourceRequestedFilterWithRequestSourceKinds("*", ALL, ALL)`, sees
  page, iframe and service-worker requests, and `SetResponse` with a 403 blocks them. **Where
  this plan disagrees with the spike on the shape of a COM call, the spike is right.**
- WebView2 names used here were checked against the installed `webview2-com-sys` 0.39.1
  bindings: `ICoreWebView2_13::Profile`, `ICoreWebView2Profile3::SetPreferredTrackingPreventionLevel`,
  `ICoreWebView2HttpRequestHeaders::{GetHeader, RemoveHeader}`,
  `ICoreWebView2NavigationStartingEventArgs::{NavigationId, IsRedirected}`,
  `ICoreWebView2NavigationCompletedEventArgs::{NavigationId, IsSuccess, WebErrorStatus}` and the
  `COREWEBVIEW2_WEB_RESOURCE_CONTEXT_*` constants.
- `adblock` 0.13.6, `psl` 2.1 and `ureq` 3.5 signatures were read from docs.rs on 2026-12-03 but
  **never compiled in this repository**. If the compiler disagrees with a call in Task 1 or
  Task 9, docs.rs for the version in `Cargo.lock` is right; change the call, not the behaviour,
  and keep every test.
- `adblock::Engine` is neither `Send` nor `Sync`. It must never be put in a `static`, a `Mutex`
  shared between threads, or Tauri state.
- Two things in this plan are **not known to work** and are decided by the self-test:
  removing the `Referer` header in the request hook (Task 8), and `*.localhost` names reaching
  the loopback test server (Task 4). Each task says what to do if it fails.

## Global Constraints

All constraints of plan 1 (`docs/plans/2026-12-02-vault-core.md`) and plan 2a
(`docs/plans/2026-12-03-browser-shell.md`) still hold. In addition:

- The filter engine is created, used and dropped on the main thread only (through
  `engine::install_blocker` and `engine::with_blocker`). Parsing lists happens on a worker
  thread, and only bytes cross threads.
- WebView2 event handlers may touch only `Browser` state behind its own mutexes (the tab list,
  the held popups, the site and host sets), the main-thread blocker, the counters and `emit`.
  They still never call into the engine's COM objects of other tabs, create tabs, or lay out:
  that goes through `engine::defer`.
- Lock order: never take the tab-list lock while holding the `sites_off`, `held` or
  `http_allowed` lock. Read what is needed from one, release it, then take the other.
- A top-level document is never answered with a blocked response. Only sub-resources and frames
  are blocked.
- The list of sites with blocking switched off is user data: it is stored only in the profile's
  encrypted database (`meta` key `blocking_off_sites`). The HTTP allow-list and the held popups
  live in memory only and are cleared on every `browser::shutdown`.
- The app itself contacts the network only when the user presses "Update lists", and only
  `https://easylist.to`. Nothing else in the Rust code may make a request.
- Still no script is injected into remote pages, and none of the settings `harden` switched off
  may be switched on.
- The UI renders URLs and site names as text only.
- `selftest.rs` and everything it needs stay under `#[cfg(debug_assertions)]`.
- Git: never add a `Co-Authored-By:` trailer to any commit message.
- All commands are PowerShell, run from `D:\dev\vault`. Work on a branch:
  `git switch -c blocking-hardening`.

## File map

| File | Responsibility |
|---|---|
| `src-tauri/src/browser/blocker.rs` | New. Pure: filter engine wrapper, request kinds, site identity. |
| `src-tauri/src/browser/filters.rs` | New. Bundled lists, the on-disk updated copies, download. |
| `src-tauri/filters/*.txt` | New. EasyList and EasyPrivacy as shipped with the app. |
| `src-tauri/src/browser/policy.rs` | Adds popup rules, held-list handling, HTTPS-first rules. |
| `src-tauri/src/browser/model.rs` | Adds per-tab fields and the HTTPS-first state machine. |
| `src-tauri/src/browser/engine.rs` | Adds the request hook, the blocker slot, tracking prevention. |
| `src-tauri/src/browser/mod.rs` | Adds site switch, held popups, HTTP allow-list, list rebuild. |
| `src-tauri/src/browser/commands.rs` | Adds seven commands. |
| `src-tauri/src/browser/selftest.rs` | Multi-host test server and new checks. |
| `src/browser/api.ts`, `Toolbar.tsx`, `Sidebar.tsx`, `src/screens/Browser.tsx` | New fields and controls. |
| `src/browser/BlockingSettings.tsx` | New. List status and the update button. |

---

## Task 1: Blocker module

**Files:** create `src-tauri/src/browser/blocker.rs`; modify `src-tauri/Cargo.toml`,
`src-tauri/src/browser/mod.rs`.

**Interfaces**
- Consumes: nothing.
- Produces: `blocker::Kind`, `Kind::as_str`, `blocker::site_of(url) -> Option<String>`,
  `blocker::same_site(a, b) -> bool`, `blocker::strip_fragment(url) -> &str`,
  `Blocker::{from_lists, from_serialized, serialize, should_block}`.

- [ ] **Step 1: Add the dependencies.** In `src-tauri/Cargo.toml` under `[dependencies]`:

```toml
adblock = "0.13"
psl = "2"
url = "2"
```

- [ ] **Step 2: Declare the module.** In `src-tauri/src/browser/mod.rs`, add `pub mod blocker;`
  above `pub mod commands;`.

- [ ] **Step 3: Write the module with its tests and a stub body.** Create
  `src-tauri/src/browser/blocker.rs`:

```rust
//! Pure: which requests are blocked, and what counts as the same site. No WebView2 here.

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use url::{Host, Url};

/// What a request is for. Filter rules can be limited to some of these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Subdocument,
    Script,
    Stylesheet,
    Image,
    Media,
    Font,
    Xhr,
    Ping,
    Websocket,
    Other,
}

impl Kind {
    /// The name the filter engine knows this kind by.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Subdocument => "sub_frame",
            Kind::Script => "script",
            Kind::Stylesheet => "stylesheet",
            Kind::Image => "image",
            Kind::Media => "media",
            Kind::Font => "font",
            Kind::Xhr => "xhr",
            Kind::Ping => "ping",
            Kind::Websocket => "websocket",
            Kind::Other => "other",
        }
    }
}

/// The registrable domain of a URL ("example.co.uk" for "https://a.b.example.co.uk/x"), or the
/// host itself for IP addresses and names without a public suffix. `None` for anything that is
/// not a URL with a host.
pub fn site_of(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    match parsed.host()? {
        Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            Some(psl::domain_str(&domain).unwrap_or(&domain).to_string())
        }
        Host::Ipv4(ip) => Some(ip.to_string()),
        Host::Ipv6(ip) => Some(ip.to_string()),
    }
}

/// True only when both are URLs of the same site.
pub fn same_site(a: &str, b: &str) -> bool {
    match (site_of(a), site_of(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

pub fn strip_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

pub struct Blocker {
    engine: Engine,
}

impl Blocker {
    /// Parses filter lists in Adblock Plus syntax. Slow for real lists: call off the main thread.
    pub fn from_lists(lists: &[&str]) -> Self {
        let mut set = FilterSet::new(false);
        for list in lists {
            set.add_filter_list(list.to_string(), ParseOptions::default());
        }
        Self { engine: Engine::new_with_filter_set(set) }
    }

    /// The engine as bytes, to hand to another thread.
    pub fn serialize(&self) -> Vec<u8> {
        self.engine.serialize()
    }

    pub fn from_serialized(bytes: &[u8]) -> Option<Self> {
        let mut engine = Engine::default();
        engine.deserialize(bytes).ok()?;
        Some(Self { engine })
    }

    /// Whether a request for `url`, made by the page at `page_url`, is blocked.
    pub fn should_block(&self, url: &str, page_url: &str, kind: Kind) -> bool {
        let _ = (url, page_url, kind);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://news.example.org/story";

    #[test]
    fn sites_are_registrable_domains() {
        assert_eq!(site_of("https://a.b.example.co.uk/x?y#z").unwrap(), "example.co.uk");
        assert_eq!(site_of("http://Example.COM").unwrap(), "example.com");
        assert_eq!(site_of("https://example.com.:8443/").unwrap(), "example.com");
        assert_eq!(site_of("http://127.0.0.1:8080/").unwrap(), "127.0.0.1");
        assert_eq!(site_of("http://localhost:3000/").unwrap(), "localhost");
        assert_eq!(site_of("http://ads.localhost:3000/").unwrap(), "ads.localhost");
        assert_eq!(site_of("about:blank"), None);
        assert_eq!(site_of("not a url"), None);
        assert_eq!(site_of(""), None);
    }

    #[test]
    fn same_site_ignores_subdomains_scheme_and_port() {
        assert!(same_site("https://www.example.com/a", "http://cdn.example.com:81/b"));
        assert!(!same_site("https://example.com/", "https://example.org/"));
        assert!(!same_site("http://site-a.localhost:1/", "http://site-b.localhost:1/"));
        assert!(!same_site("http://127.0.0.1:1/", "http://localhost:1/"));
        assert!(!same_site("about:blank", "about:blank"));
    }

    #[test]
    fn fragments_are_stripped() {
        assert_eq!(strip_fragment("https://example.com/a#b"), "https://example.com/a");
        assert_eq!(strip_fragment("https://example.com/a"), "https://example.com/a");
    }

    #[test]
    fn a_listed_host_is_blocked_for_every_kind_and_others_are_not() {
        let blocker = Blocker::from_lists(&["||ads.example.com^"]);
        for kind in [Kind::Script, Kind::Image, Kind::Subdocument, Kind::Xhr, Kind::Other] {
            assert!(blocker.should_block("https://ads.example.com/x.js", PAGE, kind), "{kind:?}");
        }
        assert!(!blocker.should_block("https://cdn.example.com/x.js", PAGE, Kind::Script));
    }

    #[test]
    fn exceptions_win() {
        let blocker = Blocker::from_lists(&["||ads.example.com^\n@@||ads.example.com/ok.js"]);
        assert!(blocker.should_block("https://ads.example.com/bad.js", PAGE, Kind::Script));
        assert!(!blocker.should_block("https://ads.example.com/ok.js", PAGE, Kind::Script));
    }

    #[test]
    fn third_party_rules_spare_the_site_itself() {
        let blocker = Blocker::from_lists(&["||tracker.example^$third-party"]);
        assert!(blocker.should_block("https://tracker.example/p.gif", PAGE, Kind::Image));
        assert!(!blocker.should_block("https://tracker.example/p.gif", "https://tracker.example/", Kind::Image));
    }

    /// Pins the names in `Kind::as_str` to what the engine understands: a rule limited to one
    /// kind must block that kind and must not block another.
    #[test]
    fn every_kind_name_is_understood_by_the_engine() {
        let cases = [
            ("subdocument", Kind::Subdocument, Kind::Script),
            ("script", Kind::Script, Kind::Image),
            ("stylesheet", Kind::Stylesheet, Kind::Script),
            ("image", Kind::Image, Kind::Script),
            ("media", Kind::Media, Kind::Script),
            ("font", Kind::Font, Kind::Script),
            ("xmlhttprequest", Kind::Xhr, Kind::Script),
            ("ping", Kind::Ping, Kind::Script),
            ("websocket", Kind::Websocket, Kind::Script),
            ("other", Kind::Other, Kind::Script),
        ];
        for (option, kind, different) in cases {
            let rule = format!("||t.example^${option}");
            let blocker = Blocker::from_lists(&[rule.as_str()]);
            assert!(blocker.should_block("https://t.example/x", PAGE, kind), "${option} should block {kind:?}");
            assert!(!blocker.should_block("https://t.example/x", PAGE, different), "${option} blocked {different:?}");
        }
    }

    #[test]
    fn a_serialised_engine_decides_the_same() {
        let bytes = Blocker::from_lists(&["||ads.example.com^"]).serialize();
        let blocker = Blocker::from_serialized(&bytes).expect("deserialises");
        assert!(blocker.should_block("https://ads.example.com/x.js", PAGE, Kind::Script));
        assert!(!blocker.should_block("https://example.com/x.js", PAGE, Kind::Script));
        assert!(Blocker::from_serialized(b"not an engine").is_none());
    }

    #[test]
    fn unparseable_requests_are_not_blocked() {
        let blocker = Blocker::from_lists(&["||ads.example.com^"]);
        assert!(!blocker.should_block("", PAGE, Kind::Script));
        assert!(!blocker.should_block("data:text/plain,x", PAGE, Kind::Script));
    }
}
```

- [ ] **Step 4: Run the tests and see the blocking ones fail.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::blocker`
Expected: the three `site`/`fragment` tests pass; `a_listed_host_is_blocked…`, `exceptions_win`,
`third_party_rules…`, `every_kind_name…` and `a_serialised_engine…` fail on their first `assert!`.
(The first build compiles `adblock` and takes a few minutes.)

- [ ] **Step 5: Implement `should_block`.** Replace its body:

```rust
    pub fn should_block(&self, url: &str, page_url: &str, kind: Kind) -> bool {
        match Request::new(url, page_url, kind.as_str(), "GET") {
            Ok(request) => self.engine.check_network_request(&request).should_block(),
            Err(_) => false,
        }
    }
```

- [ ] **Step 6: Run the tests.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::blocker`
Expected: 9 passed. If `every_kind_name_is_understood_by_the_engine` fails for one option, the
string in `Kind::as_str` for that kind is wrong: read `impl From<&str> for RequestType` in the
`adblock` source under `~/.cargo/registry/src` and use the string it lists. Do not change the test.

- [ ] **Step 7: Commit.**

```powershell
git add -A; git commit -m "Add request blocker and site identity"
```

---

## Task 2: Filter lists, built off the main thread

**Files:** create `src-tauri/filters/easylist.txt`, `src-tauri/filters/easyprivacy.txt`,
`src-tauri/filters/README.md`, `src-tauri/src/browser/filters.rs`; modify
`src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/engine.rs`, `src-tauri/src/lib.rs`.

**Interfaces**
- Consumes: `Blocker` (Task 1), `browser::on_main`.
- Produces: `filters::{BUNDLED, dir, looks_like_list, load}`, `engine::install_blocker(bytes) -> bool`,
  `engine::with_blocker(f) -> Option<T>` (private to `engine`), `engine::would_block` (debug),
  `Browser::{data_root, blocker_ready}`, `browser::rebuild_blocker(app, lists) -> bool`,
  `browser::start_blocker(app)`.

- [ ] **Step 1: Fetch the lists.**

```powershell
New-Item -ItemType Directory -Force src-tauri\filters | Out-Null; Invoke-WebRequest https://easylist.to/easylist/easylist.txt -OutFile src-tauri\filters\easylist.txt; Invoke-WebRequest https://easylist.to/easylist/easyprivacy.txt -OutFile src-tauri\filters\easyprivacy.txt; Get-Item src-tauri\filters\*.txt | Select-Object Name, Length
```

Expected: two files, each larger than 500 KB, each starting with `[Adblock Plus`.

Create `src-tauri/filters/README.md`:

```markdown
# Filter lists

`easylist.txt` and `easyprivacy.txt` are unmodified copies from https://easylist.to, fetched on
2026-12-03. They are the lists the app starts with; "Update lists" in settings fetches newer
copies into the app's data folder.

Both lists are by the EasyList authors and are dual licensed under the GNU General Public
License version 3 and the Creative Commons Attribution-ShareAlike 3.0 Unported licence.
```

- [ ] **Step 2: Write `filters.rs` with tests.** Create `src-tauri/src/browser/filters.rs`:

```rust
//! The filter lists: the copies shipped inside the app, and newer copies the user fetched.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// (file name, text) of each list shipped with the app.
pub const BUNDLED: [(&str, &str); 2] = [
    ("easylist.txt", include_str!("../../filters/easylist.txt")),
    ("easyprivacy.txt", include_str!("../../filters/easyprivacy.txt")),
];

/// Where fetched lists are kept. They are public files, not user data.
pub fn dir(data_root: &Path) -> PathBuf {
    data_root.join("filters")
}

/// A cheap check that a download is a filter list and not an error page.
pub fn looks_like_list(text: &str) -> bool {
    text.trim_start().starts_with("[Adblock Plus") && text.len() > 100_000
}

/// The lists to use, and when they were fetched (seconds since 1970) if they are not the
/// bundled ones. Fetched copies are used only when every one of them is present and sane.
pub fn load(data_root: &Path) -> (Vec<String>, Option<u64>) {
    let folder = dir(data_root);
    let mut texts = Vec::new();
    let mut fetched_at = None;
    for (name, _) in BUNDLED {
        let path = folder.join(name);
        match fs::read_to_string(&path) {
            Ok(text) if looks_like_list(&text) => {
                let modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
                let seconds = modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
                fetched_at = fetched_at.max(seconds);
                texts.push(text);
            }
            _ => return (BUNDLED.iter().map(|(_, text)| text.to_string()).collect(), None),
        }
    }
    (texts, fetched_at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::blocker::{Blocker, Kind};

    fn fake_list(marker: &str) -> String {
        format!("[Adblock Plus 2.0]\n||{marker}^\n{}", "! padding\n".repeat(12_000))
    }

    #[test]
    fn the_bundled_lists_look_like_lists() {
        for (name, text) in BUNDLED {
            assert!(looks_like_list(text), "{name}");
        }
        assert!(!looks_like_list("<html>503</html>"));
        assert!(!looks_like_list("[Adblock Plus 2.0]\n||x^"));
    }

    #[test]
    fn bundled_lists_are_used_when_nothing_was_fetched() {
        let root = tempfile::tempdir().unwrap();
        let (texts, fetched_at) = load(root.path());
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0], BUNDLED[0].1);
        assert_eq!(fetched_at, None);
    }

    #[test]
    fn fetched_lists_are_used_only_when_complete_and_sane() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir(root.path())).unwrap();
        fs::write(dir(root.path()).join("easylist.txt"), fake_list("one.example")).unwrap();
        // Only one of two present: bundled.
        assert_eq!(load(root.path()).1, None);
        // The second is an error page: bundled.
        fs::write(dir(root.path()).join("easyprivacy.txt"), "<html>oops</html>").unwrap();
        assert_eq!(load(root.path()).1, None);
        // Both sane: fetched.
        fs::write(dir(root.path()).join("easyprivacy.txt"), fake_list("two.example")).unwrap();
        let (texts, fetched_at) = load(root.path());
        assert!(texts[0].contains("one.example") && texts[1].contains("two.example"));
        assert!(fetched_at.is_some());
    }

    #[test]
    fn the_bundled_lists_block_a_known_ad_host_and_spare_ordinary_files() {
        let lists: Vec<&str> = BUNDLED.iter().map(|(_, text)| *text).collect();
        let blocker = Blocker::from_lists(&lists);
        let page = "https://news.example.org/story";
        assert!(blocker.should_block("https://googleads.g.doubleclick.net/pagead/id", page, Kind::Script));
        assert!(blocker.should_block("https://www.google-analytics.com/analytics.js", page, Kind::Script));
        assert!(!blocker.should_block("https://news.example.org/style.css", page, Kind::Stylesheet));
    }
}
```

In `src-tauri/src/browser/mod.rs` add `pub mod filters;` below `mod engine;`.

- [ ] **Step 3: Run the tests.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::filters`
Expected: 4 passed. The last one parses both real lists and may take several seconds.

- [ ] **Step 4: Give the engine a main-thread slot.** In `src-tauri/src/browser/engine.rs`:

Add to the imports: `use std::cell::RefCell;` and
`use crate::browser::blocker::{self, Blocker, Kind};`.

Add below the `ENGINE` static:

```rust
thread_local! {
    /// The filter engine cannot move between threads, so it lives on the main thread only.
    /// Every WebView2 event handler runs there too.
    static BLOCKER: RefCell<Option<Blocker>> = const { RefCell::new(None) };
}

/// Main thread only. Replaces the filter engine with one rebuilt from `bytes`.
pub(super) fn install_blocker(bytes: &[u8]) -> bool {
    match Blocker::from_serialized(bytes) {
        Some(blocker) => {
            BLOCKER.with(|slot| *slot.borrow_mut() = Some(blocker));
            true
        }
        None => false,
    }
}

/// Main thread only. `None` until a filter engine has been installed.
fn with_blocker<T>(f: impl FnOnce(&Blocker) -> T) -> Option<T> {
    BLOCKER.with(|slot| slot.borrow().as_ref().map(f))
}

/// Debug only, main thread only. What the installed engine says about a script request.
#[cfg(debug_assertions)]
pub(super) fn would_block(url: &str, page_url: &str) -> Option<bool> {
    with_blocker(|blocker| blocker.should_block(url, page_url, Kind::Script))
}
```

(`blocker` and `with_blocker` are unused until Task 4; the warnings are expected.)

- [ ] **Step 5: Build and install from `mod.rs`.** In `src-tauri/src/browser/mod.rs`:

Add `data_root: PathBuf,` and `blocker_ready: AtomicBool,` to `struct Browser`; in
`Browser::new` add `data_root: data_root.to_path_buf(),` and
`blocker_ready: AtomicBool::new(false),`; add to `impl Browser`:

```rust
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// True once a filter engine is installed. Until then nothing is blocked.
    pub fn blocker_ready(&self) -> bool {
        self.blocker_ready.load(Ordering::Relaxed)
    }
```

Add below `emit_tabs`:

```rust
/// Builds a filter engine from `lists` and installs it. Parsing is slow (about a second for
/// the real lists): never call this on the main thread.
pub fn rebuild_blocker(app: &AppHandle, lists: Vec<String>) -> bool {
    let texts: Vec<&str> = lists.iter().map(String::as_str).collect();
    let bytes = blocker::Blocker::from_lists(&texts).serialize();
    let installed = on_main(app, move || engine::install_blocker(&bytes)).unwrap_or(false);
    if installed {
        app.state::<Browser>().blocker_ready.store(true, Ordering::Relaxed);
    }
    installed
}

/// Loads the filter lists in the background. Call once at startup.
pub fn start_blocker(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        let (lists, _) = filters::load(app.state::<Browser>().data_root());
        rebuild_blocker(&app, lists);
    });
}
```

In `src-tauri/src/lib.rs`, in `setup`, add after `app.manage(Browser::new(&data_root));`:

```rust
            browser::start_blocker(app.handle());
```

- [ ] **Step 6: Build.**

Run: `cargo build --manifest-path src-tauri/Cargo.toml`
Expected: builds; warnings only for the not-yet-used `blocker`, `with_blocker`.

- [ ] **Step 7: Commit.**

```powershell
git add -A; git commit -m "Bundle EasyList and EasyPrivacy and build the filter engine at startup"
```

---

## Task 3: Tab and snapshot fields

Every later task shows something new per tab or per session. The fields are added once, here,
so the Rust and TypeScript shapes change together a single time.

**Files:** modify `src-tauri/src/browser/model.rs`, `src-tauri/src/browser/mod.rs`,
`src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/commands.rs`, `src/browser/api.ts`,
and the fixtures in `src/browser/Toolbar.test.tsx`, `src/browser/Sidebar.test.tsx`,
`src/screens/Browser.test.tsx`.

**Interfaces**
- Produces (Rust): `TabInfo { site, blocked, http_warning, main_nav }`,
  `BrowserSnapshot { tabs, active, sites_off, held }`, `Browser::full_snapshot()`,
  `browser::emit_tabs_soon(app)`. `tabs-changed` and `browser_tabs` now carry a `BrowserSnapshot`.
- Produces (TS): the same fields on `TabInfo` and `TabsSnapshot`.

- [ ] **Step 1: Write the failing tests.** In `src-tauri/src/browser/model.rs`, add to the tests
  module:

```rust
    #[test]
    fn a_new_tab_has_nothing_blocked_and_no_warning() {
        let mut list = TabList::default();
        let id = list.open(true).unwrap();
        let tab = list.get(id).unwrap();
        assert_eq!((tab.site.as_str(), tab.blocked, &tab.http_warning), ("", 0, &None));
        let json = serde_json::to_value(tab).unwrap();
        assert_eq!(json["blocked"], 0);
        assert_eq!(json["site"], "");
        assert!(json["http_warning"].is_null());
        assert!(json.get("main_nav").is_none(), "internal field leaked to the UI");
    }
```

In `src-tauri/src/browser/mod.rs`, add at the end:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_sent_to_the_ui_is_flat() {
        let root = tempfile::tempdir().unwrap();
        let browser = Browser::new(root.path());
        browser.with_list(|list| list.open(true));
        let json = serde_json::to_value(browser.full_snapshot()).unwrap();
        assert_eq!(json["tabs"].as_array().unwrap().len(), 1);
        assert_eq!(json["active"], 1);
        assert_eq!(json["sites_off"], serde_json::json!([]));
        assert_eq!(json["held"], serde_json::json!([]));
    }
}
```

- [ ] **Step 2: Run them and see them fail to compile.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::`
Expected: compile errors: no field `site`, no method `full_snapshot`.

- [ ] **Step 3: Add the tab fields.** In `model.rs`, add to `struct TabInfo` after `audible`:

```rust
    /// The registrable domain of `url`, or empty. What the blocking switch applies to.
    pub site: String,
    /// Requests blocked since this tab last started loading a page.
    pub blocked: u32,
    /// Set when the secure version of this address could not be loaded: the plain-HTTP
    /// address the user may choose to continue to.
    pub http_warning: Option<String>,
    /// The address of the top-level load in progress, without fragment. Tells the request
    /// hook which document request is the page itself.
    #[serde(skip)]
    pub main_nav: String,
```

and in `TabList::open`, in the `TabInfo { … }` literal, after `audible: false,`:

```rust
            site: String::new(),
            blocked: 0,
            http_warning: None,
            main_nav: String::new(),
```

- [ ] **Step 4: Add the full snapshot.** In `mod.rs`:

Change the imports to `use std::collections::HashSet;` (new),
`use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};` and add `use serde::Serialize;`.

Add above `pub struct Browser`:

```rust
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Everything the UI draws the browser from.
#[derive(Clone, Debug, Serialize)]
pub struct BrowserSnapshot {
    #[serde(flatten)]
    pub tabs: TabsSnapshot,
    /// Sites where the user switched blocking off, sorted.
    pub sites_off: Vec<String>,
    /// Addresses of windows that pages tried to open and that are waiting for the user.
    pub held: Vec<String>,
}
```

Add to `struct Browser`:

```rust
    /// Sites with blocking switched off. `None` until loaded for the open session.
    sites_off: Mutex<Option<HashSet<String>>>,
    held: Mutex<Vec<String>>,
```

and to `Browser::new`: `sites_off: Mutex::new(None),` and `held: Mutex::new(Vec::new()),`.

Add to `impl Browser`:

```rust
    pub fn full_snapshot(&self) -> BrowserSnapshot {
        let mut sites_off: Vec<String> = locked(&self.sites_off).iter().flatten().cloned().collect();
        sites_off.sort();
        let held = locked(&self.held).clone();
        BrowserSnapshot { tabs: self.snapshot(), sites_off, held }
    }
```

Replace `emit_tabs` and add `emit_tabs_soon`:

```rust
pub fn emit_tabs(app: &AppHandle) {
    let _ = app.emit("tabs-changed", app.state::<Browser>().full_snapshot());
}

static EMIT_PENDING: AtomicBool = AtomicBool::new(false);

/// Like `emit_tabs`, but many calls in a quarter of a second become one event. For changes that
/// arrive in bursts, such as the blocked-request count.
pub fn emit_tabs_soon(app: &AppHandle) {
    if EMIT_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(250));
        EMIT_PENDING.store(false, Ordering::SeqCst);
        emit_tabs(&app);
    });
}
```

In `navigate`, in the `list.update(id, |tab| { … })` closure, add
`tab.site = blocker::site_of(&url).unwrap_or_default();` after `tab.url = url.clone();`.

In `shutdown`, after `app.state::<Browser>().with_list(|list| list.clear());` add:

```rust
    *locked(&app.state::<Browser>().sites_off) = None;
    locked(&app.state::<Browser>().held).clear();
```

- [ ] **Step 5: Keep `site` current and send the full snapshot.** In `engine.rs`, in `sync`,
  replace the `if !url.is_empty() && url != "about:blank" { tab.url = url; }` block with:

```rust
            if !url.is_empty() && url != "about:blank" {
                tab.site = blocker::site_of(&url).unwrap_or_default();
                tab.url = url;
            }
```

In `commands.rs`, replace `browser_tabs` and its import of `TabsSnapshot`:

```rust
use crate::browser::{self, Browser, BrowserSnapshot};

#[tauri::command]
pub fn browser_tabs(browser: State<'_, Browser>) -> BrowserSnapshot {
    browser.full_snapshot()
}
```

- [ ] **Step 6: Run the Rust tests.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass, including the two new ones. If an existing `model` test builds a `TabInfo`
literal, add the four new fields to it with the values from Step 3.

- [ ] **Step 7: Mirror the fields in TypeScript.** In `src/browser/api.ts` replace the two types:

```ts
export type TabInfo = {
  id: number;
  url: string;
  title: string;
  loading: boolean;
  can_go_back: boolean;
  can_go_forward: boolean;
  audible: boolean;
  /** Registrable domain of `url`, or "" when there is none. */
  site: string;
  /** Requests blocked since the tab last started loading a page. */
  blocked: number;
  /** The plain-HTTP address waiting for the user's decision, or null. */
  http_warning: string | null;
};

export type TabsSnapshot = {
  tabs: TabInfo[];
  active: number | null;
  /** Sites where blocking is switched off. */
  sites_off: string[];
  /** Addresses of windows pages tried to open. */
  held: string[];
};
```

In `src/screens/Browser.tsx` change the initial state to
`useState<TabsSnapshot>({ tabs: [], active: null, sites_off: [], held: [] })`.

In the three test files, add `site: "example.com", blocked: 0, http_warning: null,` to every
`TabInfo` literal (use `site: ""` where `url` is `""`) and `sites_off: [], held: [],` to every
`TabsSnapshot` literal.

- [ ] **Step 8: Run the frontend checks.**

Run: `pnpm build`
Expected: no type errors (it runs `tsc --noEmit` first).
Run: `pnpm test`
Expected: 42 passed, as before.

- [ ] **Step 9: Commit.**

```powershell
git add -A; git commit -m "Add blocking, popup and HTTP-warning fields to the tab snapshot"
```

---

## Task 4: Block requests

**Files:** modify `src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/selftest.rs`.

**Interfaces**
- Consumes: `with_blocker`, `Kind`, `blocker::strip_fragment`, `TabInfo::{blocked, main_nav}`,
  `browser::emit_tabs_soon`, `browser::rebuild_blocker`, `Browser::blocker_ready`.
- Produces: every tab blocks sub-resources; `TabInfo::blocked` counts them. In the self-test:
  `seen(host, path)`, a server that answers on any `*.localhost` name, `/blocktest`.

- [ ] **Step 1: Write the failing self-test checks.** In `src-tauri/src/browser/selftest.rs`:

Add `use std::sync::Mutex;` to the imports. Replace `page` and `serve` with:

```rust
/// Every request the test server received: (host without port, path, Referer header or "").
static SEEN: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

/// The Referer headers of the requests received for `path` on `host`.
fn seen(host: &str, path: &str) -> Vec<String> {
    let seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.iter().filter(|(h, p, _)| h == host && p == path).map(|(_, _, r)| r.clone()).collect()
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
        "/download" => ("application/octet-stream", "binary".into()),
        // A page on one site that pulls a script from an "ad" site, an image from a third
        // site and an image from itself.
        "/blocktest" => ("text/html", format!(
            "<!doctype html><title>Selftest Block</title><body>\
             <script src=\"http://ads.localhost:{port}/ad.js\"></script>\
             <img src=\"http://site-b.localhost:{port}/ok.png\"><img src=\"/same.png\">"
        )),
        "/ad.js" => ("application/javascript", "window.adRan = 1;".into()),
        "/ok.png" | "/same.png" => ("image/png", "x".into()),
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
                ));
                let (content_type, body) = page(&path, port);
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
```

In `run`, add directly after `browser::set_bounds(&app, 0.0, 0.0, 800.0, 600.0);`:

```rust
    // The real lists load in the background; then test rules replace them for this run.
    report.check("filter engine is ready", wait_for(120, || browser.blocker_ready()), "");
    let real = browser::on_main(&app, || {
        engine::would_block("https://googleads.g.doubleclick.net/pagead/id", "https://news.example.org/")
    })
    .flatten();
    report.check("bundled lists block a known ad host", real == Some(true), format!("{real:?}"));
    report.check(
        "test rules installed",
        browser::rebuild_blocker(&app, vec!["||ads.localhost^".to_string()]),
        "",
    );
    let site_a = format!("http://site-a.localhost:{port}");
```

and directly before the `// Bad input.` comment:

```rust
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
```

- [ ] **Step 2: Run the self-test and see it fail.**

```powershell
$env:SLATE_SELFTEST = "1"; cargo run --manifest-path src-tauri/Cargo.toml; $code = $LASTEXITCODE; Remove-Item Env:SLATE_SELFTEST; Get-Content "$env:TEMP\slate-selftest.log"; $code
```

Expected: `PASS filter engine is ready`, `PASS bundled lists block a known ad host`,
`PASS page with an ad loads`, `PASS request to an unlisted third party is sent`, then
`FAIL request to a listed host is not sent`, `FAIL blocked script did not run`,
`FAIL blocked requests are counted`, `RESULT FAIL`, exit code 1.

If instead `page with an ad loads` fails, `*.localhost` names do not reach the test server in
WebView2. Stop and report: the test design then needs
`--host-resolver-rules="MAP *.localhost 127.0.0.1"` added to the browser arguments for self-test
runs only, which is a change to this plan.

- [ ] **Step 3: Hook the requests.** In `src-tauri/src/browser/engine.rs`:

Add `WebResourceRequestedEventHandler` to the `webview2_com` import list and
`use windows::Win32::System::Com::IStream;` to the imports.

Add above `wire`:

```rust
/// What kind of request this is, or `None` for the page's own document, which is never blocked.
fn request_kind(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT, url: &str, main_nav: &str) -> Option<Kind> {
    if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
        return (blocker::strip_fragment(url) != main_nav).then_some(Kind::Subdocument);
    }
    Some(if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT {
        Kind::Script
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET {
        Kind::Stylesheet
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
        Kind::Image
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
        Kind::Media
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT {
        Kind::Font
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        || context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
    {
        Kind::Xhr
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING
        || context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT
    {
        Kind::Ping
    } else if context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET {
        Kind::Websocket
    } else {
        Kind::Other
    })
}
```

Change the signature of `wire` to take the environment:

```rust
unsafe fn wire(
    app: &AppHandle,
    id: u32,
    env: &ICoreWebView2Environment,
    controller: &ICoreWebView2Controller,
    core: &ICoreWebView2,
) -> windows::core::Result<()> {
```

and its call in `create` to `wire(app, id, &env, &controller, &core).map_err(internal)?;`.

In `wire`, replace the body of the `NavigationStarting` handler (after the
`is_allowed_navigation` check) so that it records the load and resets the count:

```rust
            let mut redirected = BOOL(0);
            let _ = args.IsRedirected(&mut redirected);
            handle.state::<Browser>().with_list(|list| {
                list.update(id, |tab| {
                    tab.loading = true;
                    tab.main_nav = blocker::strip_fragment(&url).to_string();
                    if !redirected.as_bool() {
                        tab.blocked = 0;
                    }
                })
            });
            browser::emit_tabs(&handle);
            Ok(())
```

Add at the end of `wire`, before the final `Ok(())`:

```rust
    // Every request of the page, its frames and its workers passes through here.
    core.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
        &HSTRING::from("*"),
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
    )?;
    let handle = app.clone();
    let env = env.clone();
    core.add_WebResourceRequested(
        &WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let request = args.Request()?;
            let url = read_text(|p| request.Uri(p));
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT(0);
            args.ResourceContext(&mut context)?;
            let browser = handle.state::<Browser>();
            let Some((page, main_nav)) =
                browser.with_list(|list| list.get(id).map(|tab| (tab.url.clone(), tab.main_nav.clone())))
            else {
                return Ok(());
            };
            let Some(kind) = request_kind(context, &url, &main_nav) else {
                return Ok(());
            };
            if with_blocker(|blocker| blocker.should_block(&url, &page, kind)).unwrap_or(false) {
                let response = env.CreateWebResourceResponse(
                    None::<&IStream>,
                    403,
                    &HSTRING::from("Blocked"),
                    &HSTRING::from(""),
                )?;
                args.SetResponse(&response)?;
                browser.with_list(|list| list.update(id, |tab| tab.blocked += 1));
                browser::emit_tabs_soon(&handle);
            }
            Ok(())
        })),
        &mut token,
    )?;
```

Update the comment on `BROWSER_ARGS`: replace its second sentence with
`Requests are filtered per tab in `wire`.`

- [ ] **Step 4: Run the self-test.** Same command as Step 2.
Expected: `RESULT PASS`, exit code 0, every earlier check still `PASS`.

- [ ] **Step 5: Run the unit tests and commit.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.

```powershell
git add -A; git commit -m "Block ad and tracker requests in every tab"
```

---

## Task 5: Per-site switch

**Files:** modify `src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/engine.rs`,
`src-tauri/src/browser/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`,
`src/browser/api.ts`, `src/browser/Toolbar.tsx`, `src/browser/Toolbar.test.tsx`,
`src/screens/Browser.tsx`, `src/styles.css`.

**Interfaces**
- Consumes: `Browser::sites_off`, `db::{get_meta, set_meta}`, `Session::db()`, `engine::history`.
- Produces: `Browser::blocking_off_for(page_url) -> bool`,
  `browser::set_site_blocking(app, id, enabled) -> Result<(), AppError>`, command
  `browser_set_site_blocking { id, enabled }`, `browserApi.setSiteBlocking(id, enabled)`,
  Toolbar prop `sitesOff: string[]`.

- [ ] **Step 1: Write the failing frontend tests.** In `src/browser/Toolbar.test.tsx`:

Add `setSiteBlocking: vi.fn(),` to the mocked `browserApi`, and change `renderToolbar` to:

```tsx
function renderToolbar(tab: TabInfo | null = base, sitesOff: string[] = []) {
  const addressRef = createRef<HTMLInputElement>();
  const view = render(<Toolbar tab={tab} addressRef={addressRef} sitesOff={sitesOff} />);
  return { addressRef, ...view };
}
```

Add:

```tsx
test("the blocking switch shows the count and switches blocking off for the site", async () => {
  renderToolbar({ ...base, blocked: 12 });
  const button = screen.getByRole("button", { name: "Blocking is on for example.com, 12 blocked" });
  expect(button).toHaveAttribute("aria-pressed", "true");
  expect(button).toHaveTextContent("12");
  await userEvent.click(button);
  expect(mocked.setSiteBlocking).toHaveBeenCalledWith(7, false);
});

test("the blocking switch says when blocking is off and switches it back on", async () => {
  renderToolbar(base, ["example.com"]);
  const button = screen.getByRole("button", { name: "Blocking is off for example.com" });
  expect(button).toHaveAttribute("aria-pressed", "false");
  expect(button).toHaveTextContent("Off");
  await userEvent.click(button);
  expect(mocked.setSiteBlocking).toHaveBeenCalledWith(7, true);
});

test("the blocking switch is disabled where there is no site", () => {
  renderToolbar({ ...base, url: "", site: "" });
  expect(screen.getByRole("button", { name: "Blocking" })).toBeDisabled();
});
```

- [ ] **Step 2: Run them and see them fail.**

Run: `pnpm test src/browser/Toolbar.test.tsx`
Expected: the three new tests fail (no such button).

- [ ] **Step 3: Add the switch to the toolbar.** In `src/browser/api.ts`, add to `browserApi`:

```ts
  setSiteBlocking: (id: number, enabled: boolean) =>
    invoke<void>("browser_set_site_blocking", { id, enabled }),
```

In `src/browser/Toolbar.tsx`, add `sitesOff: string[];` to `Props`, take it in the parameter
list, and add inside the component before `return`:

```tsx
  const site = tab?.site ?? "";
  const blockingOff = site !== "" && sitesOff.includes(site);
  const blockingLabel =
    site === ""
      ? "Blocking"
      : blockingOff
        ? `Blocking is off for ${site}`
        : `Blocking is on for ${site}, ${tab?.blocked ?? 0} blocked`;
```

and add between the address `<input>` and the error `<span>`:

```tsx
      <button
        type="button"
        className={blockingOff ? "blocking off" : "blocking"}
        aria-label={blockingLabel}
        aria-pressed={site === "" ? undefined : !blockingOff}
        title={blockingLabel}
        disabled={!tab || site === ""}
        onClick={() => tab && void browserApi.setSiteBlocking(tab.id, blockingOff)}
      >
        <span aria-hidden="true">{blockingOff ? "Off" : `Blocked ${tab?.blocked ?? 0}`}</span>
      </button>
```

In `src/screens/Browser.tsx`, pass the list:
`<Toolbar key={activeTab?.id ?? "none"} tab={activeTab} addressRef={addressRef} sitesOff={snapshot.sites_off} />`.

In `src/styles.css` add:

```css
.toolbar .blocking { white-space: nowrap; font-variant-numeric: tabular-nums; }
.toolbar .blocking.off { color: #ffd43b; border-color: #ffd43b; }
```

- [ ] **Step 4: Run the frontend tests.**

Run: `pnpm test`
Expected: 45 passed.

- [ ] **Step 5: Write the failing self-test checks.** In `selftest.rs`, directly after the
  `blocked requests are counted` check from Task 4:

```rust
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
    report.check("blocking switched back on", browser::set_site_blocking(&app, a, true).is_ok(), "");
    report.check("no site is listed as off", browser.full_snapshot().sites_off.is_empty(), "");
    report.check(
        "blocking a tab with no site is refused",
        browser::set_site_blocking(&app, 9999, false).is_err(),
        "",
    );
```

- [ ] **Step 6: Implement the switch.** In `src-tauri/src/browser/mod.rs`:

Add `use crate::db;` to the imports. Add to `impl Browser`:

```rust
    /// True if the user switched blocking off for the site of `page_url`.
    pub fn blocking_off_for(&self, page_url: &str) -> bool {
        let Some(site) = blocker::site_of(page_url) else { return false };
        locked(&self.sites_off).as_ref().is_some_and(|sites| sites.contains(&site))
    }
```

Add below `start_blocker`:

```rust
/// Where the profile keeps the sites with blocking switched off: a JSON array of site names.
const SITES_OFF_KEY: &str = "blocking_off_sites";

/// Reads the open session's switched-off sites, once per session. An ephemeral session starts
/// with none. Does nothing while locked.
fn load_sites_off(app: &AppHandle) {
    let browser = app.state::<Browser>();
    if locked(&browser.sites_off).is_some() {
        return;
    }
    let stored = app.state::<AppState>().with_session(|session| Ok(db::get_meta(session.db(), SITES_OFF_KEY)?));
    let Ok(stored) = stored else { return };
    let sites: HashSet<String> = stored
        .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
        .unwrap_or_default()
        .into_iter()
        .collect();
    locked(&browser.sites_off).get_or_insert(sites);
}

/// Switches blocking on or off for the site shown in tab `id`, remembers it in the profile and
/// reloads the tab.
pub fn set_site_blocking(app: &AppHandle, id: u32, enabled: bool) -> Result<(), AppError> {
    let browser = app.state::<Browser>();
    let site = browser
        .with_list(|list| list.get(id).map(|tab| tab.site.clone()))
        .ok_or(AppError::NoSuchTab)?;
    if site.is_empty() {
        return Err(AppError::InvalidAddress);
    }
    load_sites_off(app);
    let json = {
        let mut guard = locked(&browser.sites_off);
        let sites = guard.as_mut().ok_or(AppError::Locked)?;
        if enabled {
            sites.remove(&site);
        } else {
            sites.insert(site);
        }
        let mut sorted: Vec<&String> = sites.iter().collect();
        sorted.sort();
        serde_json::to_string(&sorted).map_err(|e| AppError::Internal(e.to_string()))?
    };
    app.state::<AppState>().with_session(|session| Ok(db::set_meta(session.db(), SITES_OFF_KEY, &json)?))?;
    on_main(app, move || engine::history(id, "reload"));
    emit_tabs(app);
    Ok(())
}
```

In `navigate`, add `load_sites_off(app);` as the first line of the function body.

In `engine.rs`, in the `WebResourceRequested` handler, add directly after the
`let Some(kind) = … else { return Ok(()); };` statement:

```rust
            if browser.blocking_off_for(&page) {
                return Ok(());
            }
```

In `commands.rs` add:

```rust
#[tauri::command]
pub fn browser_set_site_blocking(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u32,
    enabled: bool,
) -> CmdResult<()> {
    require_session(&state)?;
    browser::set_site_blocking(&app, id, enabled)
}
```

and register `browser::commands::browser_set_site_blocking,` in `generate_handler!` in `lib.rs`.

`set_site_blocking` writes through `Session::db()` for every session. An ephemeral session's
database dies with the session, which is the wanted behaviour. If the self-test (which runs in
an ephemeral session) reports `blocking switched off for the site` as failed because an
ephemeral session cannot write `meta`, skip the write when `session.is_ephemeral()` instead.

- [ ] **Step 7: Add a site-matching test.** Add to
  the `tests` module of `mod.rs`:

```rust
    #[test]
    fn switched_off_sites_decide_blocking_by_site_not_by_address() {
        let root = tempfile::tempdir().unwrap();
        let browser = Browser::new(root.path());
        assert!(!browser.blocking_off_for("https://www.example.com/a"));
        *locked(&browser.sites_off) = Some(HashSet::from(["example.com".to_string()]));
        assert!(browser.blocking_off_for("https://www.example.com/a"));
        assert!(browser.blocking_off_for("http://cdn.example.com:8080/"));
        assert!(!browser.blocking_off_for("https://example.org/"));
        assert!(!browser.blocking_off_for("about:blank"));
        assert_eq!(browser.full_snapshot().sites_off, vec!["example.com".to_string()]);
    }
```

- [ ] **Step 8: Run everything.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test (command in Task 4 Step 2).
Expected: `RESULT PASS`.

- [ ] **Step 9: Check persistence by hand.** Run `pnpm tauri dev`. Create or unlock a profile,
  open any site, press the blocking button (it now reads "Off"), lock, unlock the same profile,
  open the same site.
Expected: the button still reads "Off". In an ephemeral session after the lock it reads
"Blocked N" again.

- [ ] **Step 10: Commit.**

```powershell
git add -A; git commit -m "Add a per-site blocking switch to the toolbar"
```

---

## Task 6: Popup policy

**Files:** modify `src-tauri/src/browser/policy.rs`, `src-tauri/src/browser/mod.rs`,
`src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/commands.rs`, `src-tauri/src/lib.rs`,
`src-tauri/src/browser/selftest.rs`, `src/browser/api.ts`, `src/browser/Sidebar.tsx`,
`src/browser/Sidebar.test.tsx`, `src/screens/Browser.tsx`, `src/styles.css`.

**Interfaces**
- Produces: `policy::{PopupAction, popup_action, push_held, MAX_HELD}`,
  `Browser::hold_popup(url)`, `browser::open_held(app, url) -> Result<u32, AppError>`,
  `browser::clear_held(app)`, commands `browser_open_held { url }` and `browser_clear_held`,
  `browserApi.{openHeld, clearHeld}`, Sidebar prop `held: string[]`.

The rule, as approved: a window a page asks for never opens by itself. If its address is not
loadable, is `about:blank`, or is on the filter lists, it is dropped. If the user clicked for it
and it stays on the same site, it opens as a background tab. Everything else waits in a list in
the sidebar until the user opens or clears it.

- [ ] **Step 1: Write the failing policy tests.** In `policy.rs`, add to the tests module:

```rust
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
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::policy`
Expected: compile errors: `PopupAction`, `popup_action`, `push_held`, `MAX_HELD` not found.

- [ ] **Step 2: Implement the rules.** In `policy.rs`, above `shortcut`:

```rust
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
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::policy`
Expected: all pass.

- [ ] **Step 3: Write the failing sidebar tests.** In `src/browser/Sidebar.test.tsx`, add
  `openHeld: vi.fn(), clearHeld: vi.fn(),` to the mocked `browserApi`, add `held={[]}` to the
  existing renders (or to the helper they share), and add (adapt the render call to the file's
  existing helper; the props are the existing ones plus `held`):

```tsx
test("held popups are hidden until asked for, then can be opened or cleared", async () => {
  render(
    <Sidebar
      tabs={[]}
      active={null}
      collapsed={false}
      held={["https://a.example/", "https://b.example/x"]}
      onToggleCollapsed={() => {}}
      onSettings={() => {}}
      onLock={() => {}}
    />,
  );
  const toggle = screen.getByRole("button", { name: "2 popups held" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("button", { name: "Open https://a.example/" })).not.toBeInTheDocument();
  await userEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  await userEvent.click(screen.getByRole("button", { name: "Open https://b.example/x" }));
  expect(browserApi.openHeld).toHaveBeenCalledWith("https://b.example/x");
  await userEvent.click(screen.getByRole("button", { name: "Clear held popups" }));
  expect(browserApi.clearHeld).toHaveBeenCalled();
});

test("no popup control when nothing is held; one popup is singular", () => {
  const props = {
    tabs: [],
    active: null,
    collapsed: false,
    onToggleCollapsed: () => {},
    onSettings: () => {},
    onLock: () => {},
  };
  const { rerender } = render(<Sidebar {...props} held={[]} />);
  expect(screen.queryByRole("button", { name: /popups? held/ })).not.toBeInTheDocument();
  rerender(<Sidebar {...props} held={["https://a.example/"]} />);
  expect(screen.getByRole("button", { name: "1 popup held" })).toBeInTheDocument();
});

test("a collapsed sidebar expands to show held popups", async () => {
  const onToggleCollapsed = vi.fn();
  render(
    <Sidebar
      tabs={[]}
      active={null}
      collapsed={true}
      held={["https://a.example/"]}
      onToggleCollapsed={onToggleCollapsed}
      onSettings={() => {}}
      onLock={() => {}}
    />,
  );
  await userEvent.click(screen.getByRole("button", { name: "1 popup held" }));
  expect(onToggleCollapsed).toHaveBeenCalled();
});
```

Run: `pnpm test src/browser/Sidebar.test.tsx`
Expected: the three new tests fail.

- [ ] **Step 4: Add the list to the sidebar.** In `src/browser/api.ts`, add to `browserApi`:

```ts
  openHeld: (url: string) => invoke<number>("browser_open_held", { url }),
  clearHeld: () => invoke<void>("browser_clear_held"),
```

In `src/browser/Sidebar.tsx`: add `import { useState } from "react";`, add `held: string[];` to
`Props` and to the parameter list, add `const [showHeld, setShowHeld] = useState(false);` and
`const heldLabel = held.length === 1 ? "1 popup held" : `${held.length} popups held`;` at the top
of the component, and add directly after the "New tab" button:

```tsx
      {held.length > 0 && (
        <button
          type="button"
          className="sidebar-action"
          aria-label={heldLabel}
          aria-expanded={showHeld && !collapsed}
          onClick={() => {
            if (collapsed) {
              onToggleCollapsed();
              setShowHeld(true);
            } else {
              setShowHeld((value) => !value);
            }
          }}
        >
          <span aria-hidden="true">{collapsed ? held.length : heldLabel}</span>
        </button>
      )}
      {held.length > 0 && showHeld && !collapsed && (
        <ul className="held-list" aria-label="Held popups">
          {held.map((url) => (
            <li key={url}>
              <button
                type="button"
                className="held-open"
                aria-label={`Open ${url}`}
                title={url}
                onClick={() => void browserApi.openHeld(url)}
              >
                <span aria-hidden="true">{url}</span>
              </button>
            </li>
          ))}
          <li>
            <button type="button" aria-label="Clear held popups" onClick={() => void browserApi.clearHeld()}>
              <span aria-hidden="true">Clear</span>
            </button>
          </li>
        </ul>
      )}
```

In `src/screens/Browser.tsx`, pass `held={snapshot.held}` to `<Sidebar>`.

In `src/styles.css` add:

```css
.held-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 2px; max-height: 30vh; overflow-y: auto; }
.held-list button { width: 100%; text-align: left; }
.held-open { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
```

Run: `pnpm test`
Expected: 48 passed.

- [ ] **Step 5: Write the failing self-test checks.** In `selftest.rs`, replace the two lines

```rust
    report.check("script popup opens no tab", browser.snapshot().tabs.len() == tabs_before, browser.snapshot().tabs.len());
    report.info("popups dropped", engine::POPUPS_DROPPED.load(Ordering::Relaxed));
```

with:

```rust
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
    report.info("popups dropped", engine::POPUPS_DROPPED.load(Ordering::Relaxed));
```

- [ ] **Step 6: Implement holding.** In `mod.rs`, add to `impl Browser`:

```rust
    /// Remembers a window a page asked for. Safe from an event handler.
    pub fn hold_popup(&self, url: &str) {
        policy::push_held(&mut locked(&self.held), url);
    }
```

and below `set_site_blocking`:

```rust
/// Opens a held popup as the active tab and takes it off the list.
pub fn open_held(app: &AppHandle, url: &str) -> Result<u32, AppError> {
    let was_held = {
        let mut held = locked(&app.state::<Browser>().held);
        let before = held.len();
        held.retain(|existing| existing != url);
        held.len() != before
    };
    if !was_held {
        return Err(AppError::InvalidAddress);
    }
    let opened = open_tab(app, Some(url), true);
    emit_tabs(app);
    opened
}

pub fn clear_held(app: &AppHandle) {
    locked(&app.state::<Browser>().held).clear();
    emit_tabs(app);
}
```

In `engine.rs`, replace the whole `NewWindowRequested` block (comment included) with:

```rust
    // A page never gets a window by asking. See `policy::popup_action`.
    let handle = app.clone();
    core.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            args.SetHandled(true)?;
            let url = read_text(|p| args.Uri(p));
            let mut user_initiated = BOOL(0);
            let _ = args.IsUserInitiated(&mut user_initiated);
            let browser = handle.state::<Browser>();
            let opener = browser.with_list(|list| list.get(id).map(|tab| tab.url.clone())).unwrap_or_default();
            let filtered = !browser.blocking_off_for(&opener)
                && with_blocker(|blocker| blocker.should_block(&url, &opener, Kind::Other)).unwrap_or(false);
            match policy::popup_action(&url, blocker::same_site(&opener, &url), user_initiated.as_bool(), filtered) {
                PopupAction::Drop => {
                    POPUPS_DROPPED.fetch_add(1, Ordering::Relaxed);
                }
                PopupAction::OpenBackground => defer(&handle, move |app| {
                    let _ = browser::open_tab(app, Some(&url), false);
                }),
                PopupAction::Hold => {
                    browser.hold_popup(&url);
                    browser::emit_tabs(&handle);
                }
            }
            Ok(())
        })),
        &mut token,
    )?;
```

and change the policy import to `use crate::browser::policy::{self, PopupAction, Shortcut};`.

In `commands.rs` add (the first is `async` for the reason given above `browser_open`):

```rust
#[tauri::command(async)]
pub fn browser_open_held(app: AppHandle, state: State<'_, AppState>, url: String) -> CmdResult<u32> {
    require_session(&state)?;
    browser::open_held(&app, &url)
}

#[tauri::command]
pub fn browser_clear_held(app: AppHandle) {
    browser::clear_held(&app);
}
```

and register both in `generate_handler!` in `lib.rs`.

- [ ] **Step 7: Run everything.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test (command in Task 4 Step 2).
Expected: `RESULT PASS`.

- [ ] **Step 8: Check a real click by hand.** The self-test cannot click. Run `pnpm tauri dev`,
  start an ephemeral session, open `https://en.wikipedia.org/wiki/Main_Page`, and middle-click a
  link to another Wikipedia article, then middle-click an external link in an article's
  references.
Expected: the first opens a background tab; the second appears under "1 popup held" and opens
when chosen there.

- [ ] **Step 9: Commit.**

```powershell
git add -A; git commit -m "Hold popups for the user instead of opening or dropping them"
```

---

## Task 7: HTTPS first

**Files:** modify `src-tauri/src/browser/policy.rs`, `src-tauri/src/browser/model.rs`,
`src-tauri/src/browser/mod.rs`, `src-tauri/src/browser/engine.rs`,
`src-tauri/src/browser/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`,
`src/browser/api.ts`, `src/screens/Browser.tsx`, `src/screens/Browser.test.tsx`, `src/styles.css`.

**Interfaces**
- Produces: `policy::{host_of, is_local_name, https_upgrade}`, `model::Upgrade`,
  `TabInfo::{upgrade, upgrade_started, navigation_started, is_upgraded_load, upgrade_failed,
  navigation_completed}`, `Browser::https_upgrade(url) -> Option<String>`,
  `browser::allow_http(app, id)`, `browser::dismiss_http_warning(app, id)`, commands
  `browser_allow_http { id }` and `browser_dismiss_http_warning { id }`,
  `browserApi.{allowHttp, dismissHttpWarning}`.

How it works: a top-level load of a plain `http://` address that is not on this machine is
cancelled, and the same address with `https://` is loaded instead. If that load fails, or is
redirected back to plain HTTP, the tab is covered by a warning in the app's own UI. "Continue
with HTTP" remembers the host until the app locks and loads the original address.

- [ ] **Step 1: Write the failing policy tests.** In `policy.rs`, add to the tests module:

```rust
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
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::policy`
Expected: compile errors: `https_upgrade`, `host_of`, `is_local_name` not found.

- [ ] **Step 2: Implement the rules.** In `policy.rs`:

Add at the top: `use std::collections::HashSet;` and `use url::{Host, Url};`.

Replace `is_local_host` with:

```rust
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
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::policy`
Expected: all pass.

- [ ] **Step 3: Write the failing state-machine tests.** In `model.rs`, add to the tests module:

```rust
    fn tab() -> TabInfo {
        let mut list = TabList::default();
        let id = list.open(true).unwrap();
        list.get(id).unwrap().clone()
    }

    #[test]
    fn a_failed_secure_load_asks_about_the_plain_address() {
        let mut tab = tab();
        tab.upgrade_started("http://example.com/");
        tab.navigation_completed(1, false, true); // the cancelled plain load ends
        assert_eq!(tab.http_warning, None);
        tab.navigation_started(2); // the secure load begins
        assert!(tab.is_upgraded_load(2) && !tab.is_upgraded_load(1));
        tab.navigation_started(2); // a redirect inside the same load
        tab.navigation_completed(2, false, false);
        assert_eq!(tab.http_warning.as_deref(), Some("http://example.com/"));
        assert_eq!(tab.upgrade, None);
    }

    #[test]
    fn a_successful_or_stopped_secure_load_asks_nothing() {
        for (success, cancelled) in [(true, false), (false, true)] {
            let mut tab = tab();
            tab.upgrade_started("http://example.com/");
            tab.navigation_started(2);
            tab.navigation_completed(2, success, cancelled);
            assert_eq!((tab.http_warning.clone(), tab.upgrade.clone()), (None, None));
        }
    }

    #[test]
    fn a_secure_load_sent_back_to_plain_http_asks() {
        let mut tab = tab();
        tab.upgrade_started("http://example.com/");
        tab.navigation_started(2);
        tab.upgrade_failed();
        assert_eq!(tab.http_warning.as_deref(), Some("http://example.com/"));
        assert!(!tab.is_upgraded_load(2));
    }

    #[test]
    fn another_navigation_replaces_the_upgrade_and_clears_the_warning() {
        let mut tab = tab();
        tab.upgrade_started("http://example.com/");
        tab.navigation_started(2);
        tab.navigation_started(3); // the user went somewhere else
        tab.navigation_completed(2, false, false);
        assert_eq!((tab.http_warning.clone(), tab.upgrade.clone()), (None, None));
        tab.http_warning = Some("http://old.example/".into());
        tab.navigation_started(4);
        assert_eq!(tab.http_warning, None);
    }

    #[test]
    fn a_tab_waits_while_its_secure_load_has_not_begun() {
        let mut tab = tab();
        assert!(!tab.awaiting_upgrade());
        tab.upgrade_started("http://example.com/");
        assert!(tab.awaiting_upgrade());
        tab.navigation_started(2);
        assert!(!tab.awaiting_upgrade());
    }
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::model`
Expected: compile errors: no method `upgrade_started`.

- [ ] **Step 4: Implement the state machine.** In `model.rs`:

Add above `struct TabInfo`:

```rust
/// A plain-HTTP load that is being retried over HTTPS.
#[derive(Clone, Debug, PartialEq)]
pub struct Upgrade {
    /// The address the page or the user asked for.
    pub http_url: String,
    /// The engine's id of the HTTPS load, once it has started.
    pub nav_id: Option<u64>,
}
```

Add to `struct TabInfo` after `main_nav`:

```rust
    #[serde(skip)]
    pub upgrade: Option<Upgrade>,
```

and `upgrade: None,` to the literal in `TabList::open`. Add below the struct:

```rust
impl TabInfo {
    /// A plain-HTTP load was cancelled; its HTTPS twin is about to be started.
    pub fn upgrade_started(&mut self, http_url: &str) {
        self.upgrade = Some(Upgrade { http_url: http_url.to_string(), nav_id: None });
        self.http_warning = None;
    }

    /// A load that was not cancelled is starting (or being redirected) under id `nav_id`.
    pub fn navigation_started(&mut self, nav_id: u64) {
        self.http_warning = None;
        let keep = match &mut self.upgrade {
            Some(upgrade) if upgrade.nav_id.is_none() => {
                upgrade.nav_id = Some(nav_id);
                true
            }
            Some(upgrade) => upgrade.nav_id == Some(nav_id),
            None => false,
        };
        if !keep {
            self.upgrade = None;
        }
    }

    /// True if `nav_id` is the HTTPS twin of a plain-HTTP load.
    pub fn is_upgraded_load(&self, nav_id: u64) -> bool {
        self.upgrade.as_ref().is_some_and(|upgrade| upgrade.nav_id == Some(nav_id))
    }

    /// True between cancelling a plain-HTTP load and the start of its HTTPS twin.
    pub fn awaiting_upgrade(&self) -> bool {
        self.upgrade.as_ref().is_some_and(|upgrade| upgrade.nav_id.is_none())
    }

    /// The HTTPS twin cannot be used: ask the user about the plain address.
    pub fn upgrade_failed(&mut self) {
        if let Some(upgrade) = self.upgrade.take() {
            self.http_warning = Some(upgrade.http_url);
        }
    }

    /// Load `nav_id` ended. `cancelled` means it was stopped, not that the site failed.
    pub fn navigation_completed(&mut self, nav_id: u64, success: bool, cancelled: bool) {
        if !self.is_upgraded_load(nav_id) {
            return;
        }
        if success || cancelled {
            self.upgrade = None;
        } else {
            self.upgrade_failed();
        }
    }
}
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::model`
Expected: all pass.

- [ ] **Step 5: Write the failing frontend tests.** In `src/screens/Browser.test.tsx`, add
  `allowHttp: vi.fn(), dismissHttpWarning: vi.fn(),` to the mocked `browserApi` and add:

```tsx
test("an HTTP warning covers the page and offers to continue or cancel", async () => {
  const warned: TabsSnapshot = {
    ...oneTab,
    tabs: [{ ...oneTab.tabs[0], http_warning: "http://old.example/page" }],
  };
  mockedBrowser.tabs.mockResolvedValue(warned);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  const warning = await screen.findByRole("alert");
  expect(warning).toHaveTextContent("old.example");
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(false);
  await userEvent.click(screen.getByRole("button", { name: "Continue with HTTP" }));
  expect(mockedBrowser.allowHttp).toHaveBeenCalledWith(1);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(mockedBrowser.dismissHttpWarning).toHaveBeenCalledWith(1);
});

test("the page comes back when the warning is gone", async () => {
  const warned: TabsSnapshot = {
    ...oneTab,
    tabs: [{ ...oneTab.tabs[0], http_warning: "http://old.example/page" }],
  };
  mockedBrowser.tabs.mockResolvedValue(warned);
  render(<Browser profile={profile} onProfileChange={() => {}} onLocked={() => {}} />);
  await screen.findByRole("alert");
  act(() => tabsHandler?.(oneTab));
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  expect(mockedBrowser.setPageVisible).toHaveBeenLastCalledWith(true);
});
```

Run: `pnpm test src/screens/Browser.test.tsx`
Expected: the two new tests fail.

- [ ] **Step 6: Add the warning to the UI.** In `src/browser/api.ts`, add to `browserApi`:

```ts
  allowHttp: (id: number) => invoke<void>("browser_allow_http", { id }),
  dismissHttpWarning: (id: number) => invoke<void>("browser_dismiss_http_warning", { id }),
```

In `src/screens/Browser.tsx`:

Add below `const activeTab = …`:

```tsx
  const httpWarning = view === "page" ? (activeTab?.http_warning ?? null) : null;
  const warningHost = (() => {
    try {
      return httpWarning ? new URL(httpWarning).host : "";
    } catch {
      return httpWarning ?? "";
    }
  })();
```

Replace the page-visibility effect with:

```tsx
  // The native tab covers the page area, so it must be hidden while the app's UI needs it.
  const pageVisible = view === "page" && httpWarning === null;
  useEffect(() => {
    void browserApi.setPageVisible(pageVisible);
  }, [pageVisible]);
```

Add inside `<div className="page-area" ref={pageRef}>`, after the settings block:

```tsx
          {httpWarning !== null && activeTab && (
            <section className="http-warning" role="alert">
              <h2>No secure connection</h2>
              <p>
                {warningHost} could not be loaded over HTTPS. Over plain HTTP, anyone on the network
                between you and the site can see and change what is sent.
              </p>
              <div className="row">
                <button type="button" onClick={() => void browserApi.dismissHttpWarning(activeTab.id)}>
                  Cancel
                </button>
                <button type="button" className="danger" onClick={() => void browserApi.allowHttp(activeTab.id)}>
                  Continue with HTTP
                </button>
              </div>
            </section>
          )}
```

In `src/styles.css` add:

```css
.http-warning { max-width: 520px; margin: 15vh auto 0; padding: 0 24px; }
.http-warning h2 { margin: 0 0 8px; }
```

Run: `pnpm test`
Expected: 50 passed.

- [ ] **Step 7: Write the failing self-test checks.** In `selftest.rs`, directly before the
  `// Bad input.` comment (after the blocking checks):

```rust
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
```

and, in the `// A second session gets a fresh, empty browser.` part, after
`second ephemeral session starts`:

```rust
    report.check("allowed HTTP hosts are forgotten on lock", browser.https_upgrade("http://slate-selftest.invalid/").is_some(), "");
```

- [ ] **Step 8: Implement in the backend.** In `mod.rs`:

Add `http_allowed: Mutex<HashSet<String>>,` to `struct Browser`,
`http_allowed: Mutex::new(HashSet::new()),` to `Browser::new`, and to `impl Browser`:

```rust
    /// See `policy::https_upgrade`; hosts the user allowed this session are left alone.
    pub fn https_upgrade(&self, url: &str) -> Option<String> {
        policy::https_upgrade(url, &locked(&self.http_allowed))
    }
```

In `shutdown`, next to the other clears: `locked(&app.state::<Browser>().http_allowed).clear();`.

Add below `clear_held`:

```rust
/// The user chose plain HTTP for the address tab `id` is warning about: remember the host for
/// this session and load it.
pub fn allow_http(app: &AppHandle, id: u32) -> Result<(), AppError> {
    let browser = app.state::<Browser>();
    let url = browser
        .with_list(|list| list.get(id).and_then(|tab| tab.http_warning.clone()))
        .ok_or(AppError::NoSuchTab)?;
    let host = policy::host_of(&url).ok_or(AppError::InvalidAddress)?;
    locked(&browser.http_allowed).insert(host);
    browser.with_list(|list| list.update(id, |tab| tab.http_warning = None));
    navigate(app, id, &url)
}

pub fn dismiss_http_warning(app: &AppHandle, id: u32) {
    app.state::<Browser>().with_list(|list| list.update(id, |tab| tab.http_warning = None));
    emit_tabs(app);
}
```

In `engine.rs`, replace the whole `NavigationStarting` registration with:

```rust
    let handle = app.clone();
    core.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else { return Ok(()) };
            let url = read_text(|p| args.Uri(p));
            if !policy::is_allowed_navigation(&url) {
                return args.SetCancel(true);
            }
            let browser = handle.state::<Browser>();
            let (mut nav_id, mut redirected) = (0u64, BOOL(0));
            let _ = args.NavigationId(&mut nav_id);
            let _ = args.IsRedirected(&mut redirected);

            // HTTPS first: a plain-HTTP load is cancelled and its HTTPS twin loaded instead.
            if let Some(secure) = browser.https_upgrade(&url) {
                args.SetCancel(true)?;
                let sent_back = browser.with_list(|list| list.get(id).is_some_and(|tab| tab.is_upgraded_load(nav_id)));
                if sent_back {
                    // The HTTPS twin itself redirected to plain HTTP. Trying again would loop.
                    browser.with_list(|list| {
                        list.update(id, |tab| {
                            tab.upgrade_failed();
                            tab.loading = false;
                        })
                    });
                } else {
                    browser.with_list(|list| {
                        list.update(id, |tab| {
                            tab.upgrade_started(&url);
                            tab.loading = true;
                        })
                    });
                    defer(&handle, move |app| {
                        if load(app, id, &secure).is_err() {
                            app.state::<Browser>().with_list(|list| {
                                list.update(id, |tab| {
                                    tab.upgrade = None;
                                    tab.loading = false;
                                })
                            });
                            browser::emit_tabs(app);
                        }
                    });
                }
                browser::emit_tabs(&handle);
                return Ok(());
            }

            browser.with_list(|list| {
                list.update(id, |tab| {
                    tab.navigation_started(nav_id);
                    tab.loading = true;
                    tab.main_nav = blocker::strip_fragment(&url).to_string();
                    if !redirected.as_bool() {
                        tab.blocked = 0;
                    }
                })
            });
            browser::emit_tabs(&handle);
            Ok(())
        })),
        &mut token,
    )?;
```

and the whole `NavigationCompleted` registration with:

```rust
    let handle = app.clone();
    core.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
            let (mut nav_id, mut success) = (0u64, BOOL(0));
            let mut status = COREWEBVIEW2_WEB_ERROR_STATUS(0);
            if let Some(args) = &args {
                let _ = args.NavigationId(&mut nav_id);
                let _ = args.IsSuccess(&mut success);
                let _ = args.WebErrorStatus(&mut status);
            }
            let cancelled = status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
            handle.state::<Browser>().with_list(|list| {
                list.update(id, |tab| {
                    tab.navigation_completed(nav_id, success.as_bool(), cancelled);
                    // The end of a cancelled plain-HTTP load is not the end of loading.
                    tab.loading = tab.awaiting_upgrade();
                })
            });
            if let Some(core) = sender {
                sync(&handle, id, &core);
            }
            Ok(())
        })),
        &mut token,
    )?;
```

In `commands.rs` add:

```rust
#[tauri::command(async)]
pub fn browser_allow_http(app: AppHandle, state: State<'_, AppState>, id: u32) -> CmdResult<()> {
    require_session(&state)?;
    browser::allow_http(&app, id)
}

#[tauri::command]
pub fn browser_dismiss_http_warning(app: AppHandle, id: u32) {
    browser::dismiss_http_warning(&app, id);
}
```

and register both in `generate_handler!` in `lib.rs`.

- [ ] **Step 9: Run everything.**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.
Run the self-test (command in Task 4 Step 2).
Expected: `RESULT PASS`.

- [ ] **Step 10: Check real sites by hand.** Run `pnpm tauri dev`, start an ephemeral session:
  1. Type `http://example.com`. Expected: the page loads and the address bar shows `https://example.com/`.
  2. Type `http://neverssl.com`. Expected: either it loads over HTTPS, or the "No secure
     connection" warning appears; "Continue with HTTP" then loads it and "Cancel" removes the warning.
  3. Type `http://http.badssl.com`. Expected: the warning (that host serves no HTTPS).

- [ ] **Step 11: Commit.**

```powershell
git add -A; git commit -m "Load pages over HTTPS first and ask before falling back to HTTP"
```

---

## Task 8: Tracking prevention and referrers

**Files:** modify `src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/selftest.rs`.

**Interfaces**
- Consumes: `blocker::same_site`, `seen` (self-test).
- Produces: every tab's profile has strict tracking prevention; requests to another site carry
  no `Referer`. Debug-only `engine::tracking_is_strict(app, id) -> Option<bool>`.

- [ ] **Step 1: Write the failing self-test checks.** In `selftest.rs`, directly after the
  `blocked requests are counted` check from Task 4 (before the per-site switch checks, so the
  requests examined are the ones from the first load):

```rust
    // Other sites are not told which page a request came from; the site itself still is.
    let cross = seen("site-b.localhost", "/ok.png");
    report.check("no referrer is sent to another site", cross.iter().all(String::is_empty), format!("{cross:?}"));
    wait_for(5, || !seen("site-a.localhost", "/same.png").is_empty());
    let same = seen("site-a.localhost", "/same.png");
    report.check(
        "the referrer is still sent within a site",
        !same.is_empty() && same.iter().all(|r| r.starts_with(&site_a)),
        format!("{same:?}"),
    );
    let strict = engine::tracking_is_strict(&app, a);
    report.check("tracking prevention is strict", strict == Some(true), format!("{strict:?}"));
```

- [ ] **Step 2: Run the self-test and see it fail to compile.** `tracking_is_strict` does not
  exist. Add it, returning the truth, at the end of `engine.rs`:

```rust
/// Debug only. Whether the profile of tab `id` uses strict tracking prevention.
#[cfg(debug_assertions)]
pub(super) fn tracking_is_strict(app: &AppHandle, id: u32) -> Option<bool> {
    browser::on_main(app, move || {
        let core = engine(|e| e.tabs.get(&id).map(|t| t.core.clone()))?;
        let mut level = COREWEBVIEW2_TRACKING_PREVENTION_LEVEL(0);
        unsafe {
            let profile = core.cast::<ICoreWebView2_13>().ok()?.Profile().ok()?;
            profile.cast::<ICoreWebView2Profile3>().ok()?.PreferredTrackingPreventionLevel(&mut level).ok()?;
        }
        Some(level == COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)
    })
    .flatten()
}
```

Run the self-test (command in Task 4 Step 2).
Expected: `FAIL no referrer is sent to another site` (the list holds
`http://site-a.localhost:<port>/`), `PASS the referrer is still sent within a site`,
`FAIL tracking prevention is strict` (`Some(false)`), `RESULT FAIL`.

- [ ] **Step 3: Implement both.** In `engine.rs`:

In `harden`, add before `Ok(())`:

```rust
    // Edge's own tracker blocking, at its strictest, underneath the filter lists.
    core.cast::<ICoreWebView2_13>()?
        .Profile()?
        .cast::<ICoreWebView2Profile3>()?
        .SetPreferredTrackingPreventionLevel(COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT)?;
```

and change the doc comment of `harden` to
`/// No channel from page to app, nothing that reports browsing to Microsoft, strict tracking prevention.`

In the `WebResourceRequested` handler, add directly after
`let url = read_text(|p| request.Uri(p));`:

```rust
            // Another site is not told which page the request came from. This applies to the
            // page's own document too: following a link reveals nothing about where it was.
            if let Ok(headers) = request.Headers() {
                let referrer = read_text(|p| headers.GetHeader(&HSTRING::from("Referer"), p));
                if !referrer.is_empty() && !blocker::same_site(&referrer, &url) {
                    let _ = headers.RemoveHeader(&HSTRING::from("Referer"));
                }
            }
```

- [ ] **Step 4: Run the self-test.**

Expected: `RESULT PASS`.

**If `no referrer is sent to another site` still fails** while everything else passes, WebView2
does not let the hook change this header. Then, and only then: delete the `Referer` block added
in Step 3, change that one check in `selftest.rs` from `report.check(…)` to
`report.info("referrer sent to another site (cannot be removed at this layer)", format!("{cross:?}"));`,
confirm `RESULT PASS`, and record it under "Deviations" in the verification document of Task 10.
Chromium's default already cuts cross-site referrers down to the origin; removing them entirely
then moves to the proxy plan.

**If `tracking prevention is strict` fails**, stop and report: the profile interface behaves
differently for InPrivate profiles than documented, and the constraint needs a decision.

- [ ] **Step 5: Commit.**

```powershell
git add -A; git commit -m "Use strict tracking prevention and send no referrer to other sites"
```

---

## Task 9: Updating the lists

**Files:** modify `src-tauri/Cargo.toml`, `src-tauri/src/error.rs`,
`src-tauri/src/browser/filters.rs`, `src-tauri/src/browser/mod.rs`,
`src-tauri/src/browser/commands.rs`, `src-tauri/src/lib.rs`, `src/api.ts`, `src/browser/api.ts`,
`src/screens/Browser.tsx`, `src/screens/Browser.test.tsx`; create
`src/browser/BlockingSettings.tsx`, `src/browser/BlockingSettings.test.tsx`.

**Interfaces**
- Produces: `AppError::UpdateFailed` (code `update_failed`), `filters::{SOURCES, store, update_with, update}`,
  `browser::BlockingStatus { ready, fetched_at }`, `browser::blocking_status(app)`,
  `browser::update_lists(app) -> Result<BlockingStatus, AppError>`, commands `blocking_status`
  and `blocking_update`, `browserApi.{blockingStatus, updateLists}`, `<BlockingSettings />`.

- [ ] **Step 1: Add the dependency and the error.** In `src-tauri/Cargo.toml`: `ureq = "3"`.

In `src-tauri/src/error.rs` add the variant above `Internal`:

```rust
    #[error("filter lists could not be updated")]
    UpdateFailed,
```

and the arm `AppError::UpdateFailed => "update_failed",` in `code`. Add
`assert_eq!(AppError::UpdateFailed.code(), "update_failed");` to the test
`errors_serialise_to_their_code`.

In `src/api.ts`, add to `MESSAGES`: `update_failed: "The filter lists could not be updated.",`.

- [ ] **Step 2: Write the failing tests.** In `filters.rs`, add to the tests module:

```rust
    #[test]
    fn an_update_stores_every_list_and_load_then_uses_them() {
        let root = tempfile::tempdir().unwrap();
        let fetched = update_with(root.path(), |url| Ok(fake_list(&format!("from-{}", url.len()))));
        assert!(fetched.is_ok());
        let (texts, fetched_at) = load(root.path());
        assert!(fetched_at.is_some());
        assert!(texts.iter().all(|text| text.contains("from-")));
    }

    #[test]
    fn a_failed_or_bogus_download_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        update_with(root.path(), |_| Ok(fake_list("good.example"))).unwrap();
        // The second list fails to download.
        let mut calls = 0;
        let failed = update_with(root.path(), |_| {
            calls += 1;
            if calls == 1 { Ok(fake_list("newer.example")) } else { Err(AppError::UpdateFailed) }
        });
        assert!(matches!(failed, Err(AppError::UpdateFailed)));
        assert!(load(root.path()).0.iter().all(|text| text.contains("good.example")));
        // A download that is not a list.
        let bogus = update_with(root.path(), |_| Ok("<html>captive portal</html>".to_string()));
        assert!(matches!(bogus, Err(AppError::UpdateFailed)));
        assert!(load(root.path()).0.iter().all(|text| text.contains("good.example")));
    }

    #[test]
    fn lists_come_only_from_easylist_over_https() {
        assert_eq!(SOURCES.len(), BUNDLED.len());
        for ((name, url), (bundled_name, _)) in SOURCES.iter().zip(BUNDLED) {
            assert_eq!(*name, bundled_name);
            assert!(url.starts_with("https://easylist.to/"), "{url}");
        }
    }
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::filters`
Expected: compile errors: `update_with`, `SOURCES` not found.

- [ ] **Step 3: Implement downloading and storing.** In `filters.rs`:

Add to the imports: `use std::time::Duration;` and `use crate::error::AppError;`. Add:

```rust
/// (file name, address) of each list. The only addresses the app itself ever contacts.
pub const SOURCES: [(&str, &str); 2] = [
    ("easylist.txt", "https://easylist.to/easylist/easylist.txt"),
    ("easyprivacy.txt", "https://easylist.to/easylist/easyprivacy.txt"),
];

/// Writes the fetched lists, each through a temporary file so a crash leaves no half list.
pub fn store(data_root: &Path, lists: &[(&str, String)]) -> std::io::Result<()> {
    let folder = dir(data_root);
    fs::create_dir_all(&folder)?;
    for (name, text) in lists {
        let temporary = folder.join(format!("{name}.part"));
        fs::write(&temporary, text)?;
        fs::rename(&temporary, folder.join(name))?;
    }
    Ok(())
}

/// Fetches every list with `fetch` and stores them. Nothing is stored unless all are sane.
pub fn update_with(
    data_root: &Path,
    mut fetch: impl FnMut(&str) -> Result<String, AppError>,
) -> Result<(), AppError> {
    let mut lists = Vec::new();
    for (name, url) in SOURCES {
        let text = fetch(url)?;
        if !looks_like_list(&text) {
            return Err(AppError::UpdateFailed);
        }
        lists.push((name, text));
    }
    store(data_root, &lists).map_err(|_| AppError::UpdateFailed)
}

fn download(url: &str) -> Result<String, AppError> {
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).build();
    let agent: ureq::Agent = config.into();
    agent
        .get(url)
        .call()
        .map_err(|_| AppError::UpdateFailed)?
        .body_mut()
        .read_to_string()
        .map_err(|_| AppError::UpdateFailed)
}

/// Fetches fresh lists from easylist.to. Blocks for as long as the downloads take.
pub fn update(data_root: &Path) -> Result<(), AppError> {
    update_with(data_root, download)
}
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml browser::filters`
Expected: 7 passed.

- [ ] **Step 4: Expose it.** In `mod.rs`, add below `start_blocker`:

```rust
#[derive(Clone, Debug, Serialize)]
pub struct BlockingStatus {
    /// False until the filter engine has been built after launch.
    pub ready: bool,
    /// When the lists in use were fetched, in seconds since 1970. `None` for the built-in ones.
    pub fetched_at: Option<u64>,
}

pub fn blocking_status(app: &AppHandle) -> BlockingStatus {
    let browser = app.state::<Browser>();
    BlockingStatus { ready: browser.blocker_ready(), fetched_at: filters::load(browser.data_root()).1 }
}

/// Downloads fresh lists and rebuilds the filter engine. Slow: never call on the main thread.
pub fn update_lists(app: &AppHandle) -> Result<BlockingStatus, AppError> {
    let data_root = app.state::<Browser>().data_root().to_path_buf();
    filters::update(&data_root)?;
    let (lists, _) = filters::load(&data_root);
    if !rebuild_blocker(app, lists) {
        return Err(AppError::UpdateFailed);
    }
    Ok(blocking_status(app))
}
```

In `commands.rs` add (import `BlockingStatus` from `crate::browser`):

```rust
#[tauri::command]
pub fn blocking_status(app: AppHandle) -> BlockingStatus {
    browser::blocking_status(&app)
}

// `async`: this downloads and parses, which must not happen on the main thread.
#[tauri::command(async)]
pub fn blocking_update(app: AppHandle, state: State<'_, AppState>) -> CmdResult<BlockingStatus> {
    require_session(&state)?;
    browser::update_lists(&app)
}
```

and register `browser::commands::blocking_status,` and `browser::commands::blocking_update,` in
`generate_handler!` in `lib.rs`.

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: all pass.

- [ ] **Step 5: Write the failing component tests.** In `src/browser/api.ts` add:

```ts
export type BlockingStatus = { ready: boolean; fetched_at: number | null };
```

and to `browserApi`:

```ts
  blockingStatus: () => invoke<BlockingStatus>("blocking_status"),
  updateLists: () => invoke<BlockingStatus>("blocking_update"),
```

Create `src/browser/BlockingSettings.test.tsx`:

```tsx
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import BlockingSettings from "./BlockingSettings";
import { browserApi } from "./api";

vi.mock("./api", () => ({
  browserApi: { blockingStatus: vi.fn(), updateLists: vi.fn() },
}));

const mocked = vi.mocked(browserApi);

beforeEach(() => {
  vi.clearAllMocks();
});

test("says the built-in lists are in use", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  render(<BlockingSettings />);
  expect(await screen.findByText("Using the filter lists built into the app.")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Blocking" })).toBeInTheDocument();
});

test("says when the lists were updated", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: 1796256000 });
  render(<BlockingSettings />);
  const date = new Date(1796256000 * 1000).toLocaleDateString();
  expect(await screen.findByText(`Filter lists updated on ${date}.`)).toBeInTheDocument();
});

test("updating is busy while it runs and then shows the new date", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  let finish: (status: { ready: boolean; fetched_at: number | null }) => void = () => {};
  mocked.updateLists.mockReturnValue(new Promise((resolve) => (finish = resolve)));
  render(<BlockingSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Update lists" }));
  expect(screen.getByRole("button", { name: "Updating…" })).toBeDisabled();
  finish({ ready: true, fetched_at: 1796256000 });
  expect(await screen.findByRole("button", { name: "Update lists" })).toBeEnabled();
  expect(screen.getByText(/^Filter lists updated on /)).toBeInTheDocument();
});

test("a failed update is reported and the button comes back", async () => {
  mocked.blockingStatus.mockResolvedValue({ ready: true, fetched_at: null });
  mocked.updateLists.mockRejectedValue("update_failed");
  render(<BlockingSettings />);
  await userEvent.click(await screen.findByRole("button", { name: "Update lists" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The filter lists could not be updated.");
  expect(screen.getByRole("button", { name: "Update lists" })).toBeEnabled();
});
```

Run: `pnpm test src/browser/BlockingSettings.test.tsx`
Expected: fails: cannot find `./BlockingSettings`.

- [ ] **Step 6: Write the component.** Create `src/browser/BlockingSettings.tsx`:

```tsx
import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi, type BlockingStatus } from "./api";

export default function BlockingSettings() {
  const [status, setStatus] = useState<BlockingStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void browserApi.blockingStatus().then((current) => {
      if (!cancelled) setStatus(current);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function update() {
    setBusy(true);
    setError("");
    try {
      setStatus(await browserApi.updateLists());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="blocking-settings">
      <h2>Blocking</h2>
      {status && (
        <p>
          {status.fetched_at === null
            ? "Using the filter lists built into the app."
            : `Filter lists updated on ${new Date(status.fetched_at * 1000).toLocaleDateString()}.`}
        </p>
      )}
      <p className="note">
        Updating downloads EasyList and EasyPrivacy from easylist.to. That site sees your network
        address, as any site you visit does.
      </p>
      <button type="button" disabled={busy || status === null} onClick={() => void update()}>
        {busy ? "Updating…" : "Update lists"}
      </button>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
```

In `src/screens/Browser.tsx`, import it and render `<BlockingSettings />` directly after
`<Home … />` inside the settings view. In `src/screens/Browser.test.tsx`, add
`blockingStatus: vi.fn().mockResolvedValue({ ready: true, fetched_at: null }), updateLists: vi.fn(),`
to the mocked `browserApi` (if `vi.clearAllMocks()` in `beforeEach` drops the resolved value, set
it again there with `mockedBrowser.blockingStatus.mockResolvedValue(…)`).

In `src/styles.css` add: `.blocking-settings { max-width: 520px; margin-top: 24px; }`

Run: `pnpm build`
Expected: no type errors.
Run: `pnpm test`
Expected: 54 passed.

- [ ] **Step 7: Check a real update by hand.** Run `pnpm tauri dev`, start an ephemeral session,
  open Settings, press "Update lists".
Expected: within about ten seconds the text changes to "Filter lists updated on <today>", and
`Get-ChildItem "$env:LOCALAPPDATA\app.slate.desktop\filters"` shows `easylist.txt` and
`easyprivacy.txt`, no `.part` files. Then disconnect the network and press it again.
Expected: "The filter lists could not be updated." and the two files unchanged.

- [ ] **Step 8: Commit.**

```powershell
git add -A; git commit -m "Add a manual update for the filter lists"
```

---

## Task 10: Verify on the release build

**Files:** create `docs/verification/2026-12-03-blocking-hardening.md`.

- [ ] **Step 1: Run every automated check and record the counts.**

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
```
```powershell
pnpm build
```
```powershell
pnpm test
```

Then the self-test (command in Task 4 Step 2). Expected: all pass, `RESULT PASS`.

- [ ] **Step 2: Confirm nothing new reaches the disk in the clear.** With the app locked after a
  profile session in which blocking was switched off for one site:

```powershell
Get-ChildItem "$env:LOCALAPPDATA\app.slate.desktop" -Recurse -File | Select-String -Pattern "<the site name you switched off>" -List | Select-Object Path
```

Expected: no output. (The `filters` folder holds only the two public lists; a match there means
the site is on a public filter list, not that the app wrote it: note it if it happens.)

- [ ] **Step 3: Build and use the release build.**

```powershell
pnpm tauri build
```

Start `src-tauri\target\release\slate.exe`, start an ephemeral session, and record for each:

1. A news site with heavy advertising (for example `https://www.theguardian.com`): the count in
   the toolbar is above zero and no ad frames load. Switch blocking off: the page reloads with ads.
2. The video sites this browser is for: pages load, video plays, the search and login forms work.
   **If a site breaks, switch blocking off for it and note the site and what broke.**
3. A click on a thumbnail that opens a popup on such a site: nothing opens by itself; the
   sidebar shows the held count.
4. `http://http.badssl.com`: the warning appears; both buttons work.
5. Lock with a warning showing, with held popups, and with a site switched off in an ephemeral
   session; start a new ephemeral session: none of the three carried over.
6. Memory with one tab open on the same page used in plan 2a's verification, to compare with
   its 1,340 MB.
7. Time from launch until the launch screen accepts input, compared with before this plan (the
   lists are parsed in the background and must not delay it).

- [ ] **Step 4: Write the verification document** in the form of
  `docs/verification/2026-12-03-browser-shell.md`: counts, self-test log, the seven observations,
  deviations from this plan with their reasons, and what was not verified. State plainly the
  known gaps: WebSocket connections are not filtered, WebView2 still contacts Microsoft,
  DNS is the system's, and cosmetic filtering is absent.

- [ ] **Step 5: Commit.**

```powershell
git add -A; git commit -m "Record blocking and hardening verification results"
```

---

## Self-review

- **Coverage of the 2b outline:** blocking with EasyList and EasyPrivacy in the request hook for
  every source kind (Tasks 1, 2, 4); per-site switch in the toolbar (5); manual update (9);
  popup policy with sidebar counter (6); HTTPS-first with warning (7); strict tracking prevention
  and cross-site referrer trimming (8). Encrypted DNS is deferred with the other two proxy-only
  items and raised as an open question.
- **Names used across tasks agree:** `Kind`, `site_of`, `same_site`, `strip_fragment` (Task 1) are
  the names used in Tasks 3 to 8; `with_blocker` and `install_blocker` (2) in 4 and 6;
  `full_snapshot`, `emit_tabs_soon`, `locked`, `sites_off`, `held` (3) in 4 to 7;
  `blocking_off_for` (5) in 6; `seen` and `site_a` (4) in 5, 7 and 8.
- **Test counts:** frontend 42 → 45 (Task 5) → 48 (6) → 50 (7) → 54 (9).
- **Order inside the self-test** after all tasks: engine ready → real lists → test rules →
  existing shell checks (popup checks extended) → block test → referrer and tracking checks →
  per-site switch → HTTPS-first → bad input → the existing lock and second-session checks.
- **Uncertain points are fenced:** the three library APIs never compiled here, `*.localhost`
  reachability and `Referer` removal each have a stated check and a stated fallback or stop.

## Open questions for the user

1. **Encrypted DNS, WebSocket blocking and WebView2's own calls to Microsoft are not in this
   plan.** The approved design had 2b test encrypted DNS first. The spike showed all three need
   the same thing, a small proxy inside the app that every tab is pointed at, and that is a
   design of its own. Proposed: a separate plan "2d Local proxy" after 2c. Until then tracker
   WebSockets connect, Windows' DNS settings apply, and WebView2 fetches its configuration from
   Microsoft at start.
2. **Popups that leave the site are held even when you clicked for them** (a middle-click on an
   external link, for example). That is the approved rule; if it annoys in practice the rule is
   one line in `policy::popup_action`.
3. **No cosmetic filtering.** Blocked ads leave empty boxes, and ads served from the same host
   as the video (in-stream ads) are not removed. Fixing either means injecting script into pages.
4. **The filter lists are GPLv3 / CC BY-SA 3.0** and are committed to the repository and built
   into the binary. Fine for personal use; it matters only if Slate is ever distributed.
5. **Blocking is off for the first second or so after launch**, while the lists are parsed. A
   tab cannot be opened before the passcode is typed, so in practice nothing loads unfiltered,
   but it is not enforced.

## Handoff

Execute with the `executing-plans` skill, one task at a time, on branch `blocking-hardening`.
Tasks 1 to 3 are groundwork and change nothing a user can see; Tasks 4 to 9 each add one
visible behaviour and end with a passing self-test.
