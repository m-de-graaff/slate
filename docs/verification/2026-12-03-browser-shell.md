# Browser shell verification — 2026-12-02

Build under test: `src-tauri/target/release/slate.exe` built from the tree of commit `1bf4985`
(installer: `src-tauri/target/release/bundle/nsis/Slate_0.1.0_x64-setup.exe`, 3.95 MiB).
Plan: `docs/plans/2026-12-03-browser-shell.md`.

## Automated tests

| Suite | Result |
|---|---|
| `cargo test` unit tests | 83 passed (the 61 from piece 1, plus policy 8, model 12, lockwatch +2; error still 2 with three new assertions) |
| `cargo test` integration (`tests/no_plaintext.rs`) | 1 passed |
| `pnpm test` | 42 passed (Launch 6, Home 7, App 2, Sidebar 6, Toolbar 8, Browser 13) |
| `pnpm build` (type check + bundle) | passed |
| Self-test (`SLATE_SELFTEST=1`, debug build) | `RESULT PASS`, exit code 0: 43 PASS, 0 FAIL |
| Release build ignores `SLATE_SELFTEST` | Pass: no `slate-selftest.log` after 8 s; app on its launch screen |

The plan expected 39 frontend tests. The three extra Browser tests cover the address-bar focus
defect found on the release build (see Deviations).

### The self-test can fail

Each of these was run once and then reverted:

| Change | Result |
|---|---|
| Permission handler no longer denies (plan Task 3 step 8) | `FAIL permission request denied: 0`, `RESULT FAIL`, exit 1 |
| `SetIsInPrivateModeEnabled(false)` | Three FAILs: page canary found in `WV2Profile_session\Cache\Cache_Data\data_1` while open and after close; `WV2Profile_session\Network\Cookies` held 1 row |
| Lock/open race guard absent (state before commit `e005583`) | `FAIL ... lock 0 ms into opening a tab ...: live pages=1 listed tabs=0` |

### Self-test log

```
PASS ephemeral session starts:
PASS blank tab opens: Ok(1)
PASS blank tab creates no working folder:
PASS page loads and reports its title: Some("Selftest One")
PASS tab reports its url: http://127.0.0.1:49933/
PASS no app objects in the page: "undefined,undefined,undefined"
PASS second tab loads: Some("Selftest Two")
PASS new tab is active: Some(3)
PASS only the active tab is visible: a=Some(false) b=Some(true)
PASS activating swaps visibility: a=Some(true) b=Some(false)
PASS hiding the page area hides the active tab:
PASS navigation in an existing tab: Some("Selftest Two")
PASS history is reported:
PASS script popup opens no tab: 3
INFO popups dropped: 1
PASS permission request denied: 1
PASS download cancelled: 1
PASS muted playing video is detected: true
PASS media activity ends when the video is gone: false
PASS cycle moves to another tab: Some(3)
PASS closing removes the tab: 2
PASS a closed tab has no page:
PASS blank address is rejected:
PASS unknown tab is rejected:
PASS working folder is under the webview root: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\e5643b1239d444cf3a2a59908885612f")
PASS no page text or cookie value on disk while open: []
INFO working-folder files that could not be read: 23
INFO   not read: EBWebView\Default\Extension Rules\LOCK
INFO   not read: EBWebView\Default\Extension Scripts\LOCK
INFO   not read: EBWebView\Default\Extension State\LOCK
INFO   not read: EBWebView\Default\Local Storage\leveldb\LOCK
INFO   not read: EBWebView\Default\Network\Cookies
INFO   not read: EBWebView\Default\Network\Cookies-journal
INFO   not read: EBWebView\Default\shared_proto_db\LOCK
INFO   not read: EBWebView\Default\shared_proto_db\metadata\LOCK
INFO   not read: EBWebView\Default\Site Characteristics Database\LOCK
INFO   not read: EBWebView\Default\Sync Data\LevelDB\LOCK
INFO   not read: EBWebView\GPUPersistentCache\DawnGraphiteCache\NDWEEXLJMJ6C2FVOJVYE645YJQVCYHRX\cache.db
INFO   not read: EBWebView\GPUPersistentCache\DawnGraphiteCache\NDWEEXLJMJ6C2FVOJVYE645YJQVCYHRX\cache.db-wal
INFO   not read: EBWebView\GPUPersistentCache\DawnGraphiteCache\NDWEEXLJMJ6C2FVOJVYE645YJQVCYHRX\cache.journal
INFO   not read: EBWebView\WV2Profile_session\Extension Rules\LOCK
INFO   not read: EBWebView\WV2Profile_session\Extension Scripts\LOCK
INFO   not read: EBWebView\WV2Profile_session\Extension State\LOCK
INFO   not read: EBWebView\WV2Profile_session\Local Storage\leveldb\LOCK
INFO   not read: EBWebView\WV2Profile_session\Network\Cookies
INFO   not read: EBWebView\WV2Profile_session\Network\Cookies-journal
INFO   not read: EBWebView\WV2Profile_session\shared_proto_db\LOCK
INFO   not read: EBWebView\WV2Profile_session\shared_proto_db\metadata\LOCK
INFO   not read: EBWebView\WV2Profile_session\Site Characteristics Database\LOCK
INFO   not read: EBWebView\WV2Profile_session\Sync Data\LevelDB\LOCK
PASS lock closes every tab:
PASS lock closes the session:
PASS working folder deleted after lock: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\e5643b1239d444cf3a2a59908885612f")
PASS second ephemeral session starts:
PASS page loads in the second session: Some("Selftest One")
PASS second session has a different working folder: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\8b5bebc665f1ee367505df04dfe9f601")
PASS tabs closed with the working folder kept: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\8b5bebc665f1ee367505df04dfe9f601")
PASS cookie databases on disk hold no cookies: [("EBWebView\\Default\\Network\\Cookies", Ok(0)), ("EBWebView\\WV2Profile_session\\Network\\Cookies", Ok(0))]
PASS every working-folder file readable after close: []
PASS no page text or cookie value on disk after close: []
PASS kept working folder deleted:
PASS lock 0 ms into opening a tab leaves no page: live pages=0 listed tabs=0
PASS lock 0 ms into opening a tab leaves no page: live pages=0 listed tabs=0
PASS lock 0 ms into opening a tab leaves no page: live pages=0 listed tabs=0
PASS lock 5 ms into opening a tab leaves no page: live pages=0 listed tabs=0
PASS lock 50 ms into opening a tab leaves no page: live pages=0 listed tabs=0
PASS lock 300 ms into opening a tab leaves no page: live pages=0 listed tabs=0
PASS webview root is empty after the lock races:
RESULT PASS
exit code 0
```

Note on "no page text or cookie value on disk while open": while tabs are open WebView2 holds
23 files exclusively, including both `Network\Cookies` databases, so that check cannot read
them. The checks added after it close the tabs, keep the folder, and then read everything:
both cookie databases have zero rows and no file contains either canary.

## Checklist on `slate.exe`

How the scripted checks were run: the release `slate.exe` was started with
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9334`, which exposes only the
app's own UI (the tab environment cannot take the same port), and a script clicked and typed in
that UI. Input inside pages (clicks, middle-clicks, `Ctrl` shortcuts) and the panic key were
sent as synthetic Windows input with Slate in the foreground. Window and tab-container
geometry, visibility and display affinity were read with Win32 calls. Pages for popups,
downloads, permissions, cookies and audio came from a local test server on `127.0.0.1:8765`;
tab switching and memory used public sites. Display scale was 100% throughout.

| # | Check | Result | Evidence |
|---|---|---|---|
| 1 | Video plays with sound; audio mark in the sidebar | **Partly — manual** | Scripted part: a page playing (near-silent) Web Audio got the label "…, playing audio" and the `♪` mark. A real video with audible sound was not judged |
| 2 | Fullscreen video fills the screen; Escape restores | **Not run — manual** | |
| 3 | Idle lock paused during muted video, locks 70 s after pause | **Not run — manual** | Covered only by unit tests (`decide`) and the self-test's media probe |
| 4 | 5 tabs on different sites; switch by sidebar, `Ctrl+Tab`, `Ctrl+Shift+Tab` from a page and from the address bar | Pass | Active tab moved forward and back as expected from both places; exactly one tab container visible at a time |
| 5 | `Ctrl+T`, `Ctrl+L`, `Ctrl+W` from inside a page | Pass after fix | First run failed: `Ctrl+L` left the keyboard in the page and `Ctrl+T` left the address bar unfocused. After commit `fd2a5fa`: app UI has focus with the address field active after both, text typed straight after `Ctrl+T` navigated the new tab, `Ctrl+W` closed the active tab. Same three verified from the address bar |
| 6 | Middle-click opens a background tab; self-opened popups get no tab | Pass | Middle-click added "Target" with the active tab unchanged; a page calling `window.open` twice added none |
| 7 | Download link saves nothing | Pass | Clicked an `attachment` link; no file in `Downloads` or under the app's data folder |
| 8 | Location and notification requests get no prompt and no access | Pass | Page reported `geo:denied notif:denied` without waiting on a prompt |
| 9 | Page exactly fills the page area through resize, maximise, restore, collapse, expand | Pass at 100% | Container rectangle equalled the page area's `getBoundingClientRect` in every state, e.g. 220,58 664×503 at 900×600; 220,58 2340×1311 maximised; 52,58 832×503 collapsed. **A second display scale was not tested — manual** |
| 10 | Panic key: window and sound gone at once; again: launch screen; `webview` empty within 15 s | Pass (scripted) | With 5 tabs: window hidden, 12 tab WebView2 processes → 0 and `webview` empty within 2 s; second press showed the launch screen. Sound stopping was inferred from the processes ending, not heard |
| 11 | Lock from the sidebar, minimise, `Win+L` | Pass for sidebar and minimise | Each: launch screen, no tab containers, 0 tab processes, `webview` empty. **`Win+L` not run — manual** |
| 12 | Nothing carries over between sessions | Pass for ephemeral → ephemeral | Cookie and localStorage marker seen on a second visit in the same session, absent in the next session. **Unlocking a profile afterwards, and a real site sign-in, not run — manual** (no test profile was created in the real vault) |
| 13 | Window X with tabs open leaves no processes; `webview` empty | Pass after fix | First run left the working folder on disk after exit. After commit `1bf4985`: no `slate.exe`, no `msedgewebview2.exe` for Slate's data folder, and an empty `webview` folder 10 s after `WM_CLOSE` (3 tabs, and again with 5); a folder left by the earlier build was removed at next launch |
| 14 | Screen capture with a page showing | Pass (scripted); **Snipping Tool itself — manual** | A GDI screen capture taken with a white page showing contained 0 near-white pixels of 42,416 sampled in the page area; it showed the window behind Slate. On this Windows build an excluded window is left out of the capture rather than drawn black; the page area behaves the same as the rest of the window. Affinity is `WDA_EXCLUDEFROMCAPTURE` on the top-level window |
| 15 | Memory: `slate.exe` plus its `msedgewebview2.exe` children | Recorded | Launch screen: 352 MB working set (157 MB private), 7 processes. 1 tab on a YouTube watch page (not playing): 1,340 MB (1,019 MB private), 15 processes. 5 tabs (YouTube, Wikipedia, example.com, rust-lang.org, MDN): 1,548 MB (1,062 MB private), 19 processes |

## Deviations from the plan

1. **`browser_open` and `browser_navigate` are `#[tauri::command(async)]`** (commit `ae8ca74`).
   As plain commands they run on the main thread inside the app UI's own WebView2 callback, and
   creating a tab there never completes: the first navigation from the UI hung the app. The
   self-test did not see it because it calls from a worker thread.
2. **A tab whose opening races a lock is destroyed** (commit `e005583`). The session was
   checked on a worker thread before the tab was opened; a lock landing in between swept the
   tabs first and the page was created afterwards, alive with no session. `browser::navigate`
   now checks the session on the main thread, `engine::create` abandons its work if a shutdown
   ran during its waits (`Browser::generation`), and `lock_app` sweeps a second time after the
   session closes. The post-wait check in `engine::create` is not exercised by any test.
3. **Address-bar focus** (commit `fd2a5fa`). `Browser.tsx` holds a focus request until the
   wanted tab's toolbar is on screen, and `run_shortcut` focuses the app's own webview, not
   only the window.
4. **Exit waits for the working folder to be deleted** (commit `1bf4985`): new
   `browser::finish_removals`, called from the `RunEvent::Exit` handler. Exit can take up to
   15 seconds longer if WebView2 is slow to release its files.
5. **Self-test additions**: the names of unreadable files are logged; the tabs-closed cookie
   database and rescan checks; the lock-versus-open race rounds; debug-only
   `engine::live_count`.
6. The plan file was committed on its own first (`8e9bd78`) instead of with Task 1.

No COM call shape needed changing: the engine compiled as written against `webview2-com` 0.39
and `windows` 0.62.

## Not verified

- Items 1 (audible video), 2, 3, 11 (`Win+L`), 12 (profile unlock, real sign-in), 14 (Snipping
  Tool itself) and 9 at a second display scale need a person at the machine.
- Item 10 confirmed hidden window and ended processes, not silence by ear, and not that the
  taskbar button disappears.
- The checklist ran with the debugging flag set. Only the "release ignores `SLATE_SELFTEST`"
  check and normal launches between runs were without scripted input; no full pass was made
  without the flag.
- A blank tab and the "New tab" action share the accessible name "New tab". Not a plan
  requirement; noted for a later pass.
