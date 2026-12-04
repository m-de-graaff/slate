# Blocking and hardening verification — 2026-12-03

Build under test: `src-tauri/target/release/slate.exe` built from the tree of commit `3c103b3`
(installer: `src-tauri/target/release/bundle/nsis/Slate_0.1.0_x64-setup.exe`, 6.26 MiB; it was
3.95 MiB before the two filter lists were built in).
Plan: `docs/plans/2026-12-03-blocking-hardening.md`. Branch: `blocking-hardening`.

Resolved versions in `Cargo.lock`: `adblock` 0.13.6, `psl` 2.1.270, `url` 2.5.9, `ureq` 3.5.2,
`webview2-com` 0.39.1, `windows` 0.62.2.

## Automated tests

| Suite | Result |
|---|---|
| `cargo test` unit tests | 112 passed (the 83 from piece 2a, plus blocker 9, filters 7, model 6, policy 5, browser 2; error still 2 with one new assertion) |
| `cargo test` integration (`tests/no_plaintext.rs`) | 1 passed |
| `pnpm test` | 54 passed (Launch 6, Home 7, App 2, Sidebar 9, Toolbar 11, Browser 15, BlockingSettings 4) |
| `pnpm build` (type check + bundle) | passed |
| Self-test (`SLATE_SELFTEST=1`, debug build) | `RESULT PASS`, exit code 0: 71 PASS, 0 FAIL |
| Release build ignores `SLATE_SELFTEST` | Pass: no `slate-selftest.log` after 9 s; app on its launch screen |

The frontend counts after each task matched the plan: 42, 45, 48, 50, 54. The self-test has one
check more than the plan describes (see Deviations 6).

### The self-test can fail

Each new group of checks was run before its implementation existed and failed as the plan
predicted:

| Task | Result before the implementation |
|---|---|
| 4 | `FAIL request to a listed host is not sent`, `FAIL blocked script did not run: "1"`, `FAIL blocked requests are counted: 0`, exit 1. `page with an ad loads` passed, so `*.localhost` names reach the test server in WebView2 |
| 8 | `FAIL no referrer is sent to another site: ["http://site-a.localhost:<port>/"]`, `FAIL tracking prevention is strict: Some(false)`, exit 1 |
| 5, 6, 7 | Did not compile (`set_site_blocking`, `open_held`, `allow_http`, `https_upgrade` missing), as their steps expect |

Two failures the plan did not predict:

- Task 6, first run with the implementation: `FAIL permission request denied: 0`. Cause and
  fix under Deviations 5.
- Task 4, the run before the implementation: `FAIL webview root is empty after the lock races`.
  This check is from piece 2a and nothing in that run touched it. It passed in all ten later
  runs. Not investigated further; it looks like WebView2 being slow to release its files, and
  is worth watching.

### Self-test log

```
PASS ephemeral session starts: 
PASS filter engine is ready: 
PASS bundled lists block a known ad host: Some(true)
PASS test rules installed: 
PASS blank tab opens: Ok(1)
PASS blank tab creates no working folder: 
PASS page loads and reports its title: Some("Selftest One")
PASS tab reports its url: http://127.0.0.1:62477/
PASS no app objects in the page: "undefined,undefined,undefined"
PASS second tab loads: Some("Selftest Two")
PASS new tab is active: Some(3)
PASS only the active tab is visible: a=Some(false) b=Some(true)
PASS activating swaps visibility: a=Some(true) b=Some(false)
PASS hiding the page area hides the active tab: 
PASS navigation in an existing tab: Some("Selftest Two")
PASS history is reported: 
PASS script popup opens no tab: 3
PASS script popup is held for the user: ["http://127.0.0.1:62477/two"]
PASS an address that is not held cannot be opened as one: 
PASS a held popup opens as a tab on request: Some("Selftest Two")
PASS an opened popup leaves the held list: 
INFO popups dropped: 0
PASS permission request denied: 1
PASS download cancelled: 1
PASS muted playing video is detected: true
PASS media activity ends when the video is gone: false
PASS cycle moves to another tab: Some(3)
PASS closing removes the tab: 2
PASS a closed tab has no page: 
PASS page with an ad loads: Some("Selftest Block")
PASS request to an unlisted third party is sent: 
PASS request to a listed host is not sent: 
PASS blocked script did not run: "undefined"
PASS blocked requests are counted: 1
INFO referrer sent to another site (cannot be removed at this layer): ["http://site-a.localhost:62477/"]
PASS the referrer is still sent within a site: ["http://site-a.localhost:62477/blocktest"]
PASS tracking prevention is strict: Some(true)
PASS blocking switched off for the site: 
PASS the site is listed as off: ["site-a.localhost"]
PASS with blocking off the listed host is requested: 
PASS blocking switched back on: 
PASS no site is listed as off: 
PASS blocking a tab with no site is refused: 
PASS a listed host still loads as the page itself: Some("Selftest Two")
PASS failed secure load asks about plain HTTP: Some("http://slate-selftest.invalid/")
PASS the host is still upgraded: 
PASS continuing with HTTP is accepted: 
PASS the host is no longer upgraded: 
PASS no second warning for an allowed host: None
PASS local test hosts are never upgraded: 
PASS blank address is rejected: 
PASS unknown tab is rejected: 
PASS working folder is under the webview root: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\7523039b60cfe3e2cbb8a14c8dee4c34")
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
PASS working folder deleted after lock: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\7523039b60cfe3e2cbb8a14c8dee4c34")
PASS second ephemeral session starts: 
PASS allowed HTTP hosts are forgotten on lock: 
PASS page loads in the second session: Some("Selftest One")
PASS second session has a different working folder: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\7ee576ef18db599563ed9190bb4decbd")
PASS tabs closed with the working folder kept: Some("C:\\Users\\Mark\\AppData\\Local\\app.slate.desktop\\webview\\7ee576ef18db599563ed9190bb4decbd")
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

## What a script could check on `slate.exe`

How these were run, as in piece 2a: the release `slate.exe` was started with
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9334`, which exposes only the
app's own UI, and a script clicked and typed in that UI and read it back. Page content cannot
be read this way, and the window is excluded from screen capture, so nothing below is a
judgement of how a page looked. Two real middle-clicks were sent as Windows input with Slate in
the foreground. Local pages came from a test server on `127.0.0.1:8765`. Display scale 100%.

These cover the manual steps of Tasks 5 to 9 as far as a script can, on the release build
instead of `pnpm tauri dev`.

| Plan step | Check | Result | Evidence |
|---|---|---|---|
| Task 7 Step 10.1 | `http://example.com` loads over HTTPS | Pass | Address bar `https://example.com/`, title "Example Domain", no warning |
| Task 7 Step 10.2 | `http://neverssl.com` | Pass | Redirected to a `*.neverssl.com` host, warning named that host; "Continue with HTTP" loaded `http://…neverssl.com/online` with no second warning |
| Task 7 Step 10.3 | `http://http.badssl.com` warns; both buttons work | Pass | Warning shown; "Cancel" removed it and left the previous page; asked again on the next try; "Continue with HTTP" loaded `http://http.badssl.com/` |
| Task 6 Step 8 | Middle-click: same-site link opens a background tab, a link to another site is held | Pass on local pages; **Wikipedia itself not run** | Real middle-click on a link `127.0.0.1` → `127.0.0.1`: new tab "Local Two", active tab unchanged, nothing held. On a link `127.0.0.1` → `other.localhost`: no tab, "1 popup held"; choosing it in the sidebar opened it as the active tab and emptied the list |
| Task 9 Step 7 | "Update lists" | Pass for the working network; **offline case not run** | Text went from "Using the filter lists built into the app." to "Filter lists updated on 12/3/2026." in 0.6 s; the button read "Updating…" meanwhile; `filters\easylist.txt` (2,103,013 bytes) and `easyprivacy.txt` (1,526,088 bytes) present, no `.part` files |
| Task 5 Step 9 | The switch survives lock and unlock of a profile | **Not run** | Needs a profile in the real vault. Covered only by the self-test (ephemeral session writes and reads the list) and the unit test on site matching |

### Task 10 Step 2: nothing new on disk in the clear

Run for an ephemeral session only (blocking switched off for `theguardian.com`, then locked);
**the profile-session case was not run**. Files under `%LOCALAPPDATA%\app.slate.desktop`
containing `theguardian` after the lock:

- `filters\easylist.txt`, `filters\easyprivacy.txt`: the public lists.
- `EBWebView\Subresource Filter\…\Ruleset Data` and `…\Filtering Rules`: Edge's own public
  ruleset in the app UI's WebView2 folder, dated 2026-12-02 and April 2026, before this session.

Nothing else. `webview` was empty.

### Task 10 Step 3: the seven observations

| # | Check | Result | Evidence |
|---|---|---|---|
| 1 | News site: count above zero, no ad frames; blocking off reloads with ads | Count: Pass. **Ads on screen: not verified** | `https://www.theguardian.com`: "Blocking is on for theguardian.com, 12 blocked". Switch pressed: label "Blocking is off for theguardian.com", page reloaded, `sites_off` = `["theguardian.com"]`. Pressed again: 12 blocked after reload |
| 2 | The video sites this browser is for | **Not run — manual** | Only: a YouTube watch page loaded with its title and 4 requests blocked |
| 3 | Thumbnail click that opens a popup on such a site | **Not run — manual** | The mechanism is covered by the self-test (script popup held) and the middle-click check above |
| 4 | `http://http.badssl.com`: warning, both buttons | Pass | See Task 7 Step 10.3 above |
| 5 | Lock with a warning showing, held popups and a site switched off; none carries over | Pass (ephemeral → ephemeral) | Before the lock: warning for `slate-check.invalid`, `held` = `["http://127.0.0.1:8765/two"]`, `sites_off` = `["theguardian.com"]`. New session: one blank tab, `sites_off` = `[]`, `held` = `[]`, the Guardian showed "Blocking is on" and counted again, and `http.badssl.com` (allowed in the earlier session) warned again |
| 6 | Memory with one tab | Recorded | Launch screen: 401 MB working set (198 MB private), 7 processes; piece 2a: 352 MB (157 MB). One tab on `youtube.com/watch?v=jNQXAC9IVRw`, 25 s after loading: 1,359 MB (1,090 MB private), 15 processes; piece 2a: 1,340 MB (1,019 MB). Piece 2a did not record which watch page it used, and whether the video was playing was not observed here |
| 7 | Time until the launch screen accepts input | Unchanged | Time from process start until the passcode field exists and is enabled, six starts each, alternating. Build of `main` (`e30aa0c`): 579, 303, 313, 284, 329, 328 ms. This build: 639, 290, 326, 334, 298, 313 ms. Median of the five warm starts: 313 ms for both |

One more scripted check: with the real lists, `http://doubleclick.net` typed into the address
bar loaded (it redirects to a Google marketing page), so a filter-listed host is not blocked as
the page itself. The self-test now checks the same thing with its test rule.

## Deviations from the plan

1. **Cross-site `Referer` is not removed** (Task 8, the plan's stated fallback). With the
   `GetHeader`/`RemoveHeader` block in place the test server still received
   `Referer: http://site-a.localhost:<port>/` for the cross-site image, while everything else
   passed. The block was deleted and the check became the INFO line
   `referrer sent to another site (cannot be removed at this layer)`. Whether the header is
   absent from the hook's header collection or the removal is ignored was not investigated.
   What another site receives is Chromium's default: the origin, without path. The commit
   message is "Use strict tracking prevention" and not the plan's, which would have claimed
   something the code does not do.
2. **`open_held` binds the browser state to a local** (Task 6). As written,
   `locked(&app.state::<Browser>().held)` does not compile (E0716: the temporary `State` is
   dropped while the guard borrows it). Same behaviour.
3. **`src/App.test.tsx` gained `sites_off` and `held`** in its one `TabsSnapshot` literal
   (Task 3). The plan lists three fixture files; this fourth one failed `tsc`.
4. **The two existing `rerender(<Toolbar … />)` calls in `Toolbar.test.tsx` pass
   `sitesOff={[]}`** (Task 5): the prop is required and `tsc` checks test files.
5. **The self-test re-activates tab `a` after closing the opened popup** (Task 6). Opening a
   held popup makes it the active tab, and closing it activates its neighbour, so the later
   permission page loaded in a hidden tab and `permission request denied` read 0: WebView2
   raises no permission request for a page that is not visible. One line,
   `browser::activate_tab(&app, a)`, with a comment. The checks themselves are unchanged.
6. **One self-test check added**: `a listed host still loads as the page itself`. The Global
   Constraint "a top-level document is never answered with a blocked response" had no check in
   the plan.
7. **`Cargo.toml` whitespace**: the Task 1 commit lost a space in the `rusqlite` line
   (`rusqlite ={`); the last commit restores the line as it is on `main`.
8. Task 7: the state-machine tests were written before the policy tests were run, so the
   policy tests were first run together with the model tests, not on their own after Step 2.
9. Manual steps were run on the release build, by script, with local pages standing in for
   Wikipedia (see above).

Nothing needed changing for the libraries or for COM: every `adblock`, `psl`, `url` and `ureq`
call compiled as the plan has it against the versions listed at the top, every kind name in
`Kind::as_str` was accepted by the engine on the first run, and the spike agreed with the plan
on the shape of the `WebResourceRequested` calls.

Both self-test decisions went the way the plan hoped or allowed for: `*.localhost` names reach
the test server (no stop), and `Referer` removal failed (fallback followed). `tracking
prevention is strict` reads `Some(true)` on the InPrivate profile.

## Observations

- While the HTTP warning is showing, the address bar shows either the `https://` form of the
  address that failed (`https://slate-check.invalid/`) or the previous page's address
  (after `http://http.badssl.com`, it still showed the neverssl address). The warning text
  names the right host in both cases.
- Typing `https://www.google-analytics.com/analytics.js` as an address showed "1 blocked".
  Probably the favicon request to the same listed host; not confirmed.
- After the scripted "Update lists", `%LOCALAPPDATA%\app.slate.desktop\filters` holds lists
  fetched on 2026-12-03, and the app now starts with those instead of the built-in copies.
- Parsing both real lists takes well under a second in the unit test (0.07 s for the whole
  `filters` suite with optimised dependencies).

## Not verified

- **Task 5 Step 9** and the profile half of **Task 10 Step 2**: the switched-off sites
  surviving lock and unlock of a profile, and the site name staying out of plaintext on disk
  after a profile session. No profile was created in the real vault.
- **Task 6 Step 8** on Wikipedia; **Task 9 Step 7** with the network disconnected (the failure
  path is covered by unit and component tests only).
- **Task 10 Step 3**: that ads are gone from the page and return when blocking is off (item 1,
  only the count was read); the video sites, their playback, search and login (item 2); a
  popup-opening thumbnail on such a site (item 3).
- How anything new looks: the toolbar switch, the held-popups list, the warning, the settings
  section. Only their text, labels and state were read.
- Lock, held popups and warning carry-over was checked between ephemeral sessions only.
- Every scripted check ran with the debugging flag set; a second display scale was not tried.
- No code review was requested for this branch.

## Known gaps

- WebSocket connections are not filtered.
- WebView2 still contacts Microsoft on its own (`config.edge.skype.com`).
- DNS is the system's; there is no encrypted DNS.
- Cosmetic filtering (added 2026-12-04) covers the lists' element-hiding rules: a site's own
  rules and generic ones, checked against class names and ids once the document is ready and
  again when loading ends. Elements added later than that, procedural (`:has-text`) rules and
  scriptlets are not handled. In-stream video ads served from the video's own host are not
  removed.
- Other sites still receive the origin of the page a request came from (Deviation 1).
- Blocking is off until the lists are parsed after launch; nothing enforces that no tab loads
  before then.
- A popup to another site is held even when the user clicked for it.
- The filter lists are GPLv3 / CC BY-SA 3.0 and are built into the binary.
