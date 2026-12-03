# Persistence verification — 2026-12-03

Build under test: `src-tauri/target/release/slate.exe` built from the tree of commit `8e53bd5`
(installer: `src-tauri/target/release/bundle/nsis/Slate_0.1.0_x64-setup.exe`, 6.28 MiB; 6.26 MiB
after piece 2b).
Plan: `docs/plans/2026-12-03-persistence.md`. Branch: `persistence`, eight commits on top of
`main` at `c6e135d`. Not merged, not pushed.

No dependency was added or changed.

## Automated tests

| Suite | Result |
|---|---|
| `cargo test` unit tests | 129 passed (the 112 from piece 2b, plus places 7, cookies 6, model +3, db +1) |
| `cargo test` integration (`tests/no_plaintext.rs`) | 1 passed |
| `pnpm test` | 68 passed (Launch 6, Home 7, App 2, Sidebar 9, Toolbar 17, Browser 15, BlockingSettings 4, PrivacySettings 5, StartPage 3) |
| `pnpm build` (type check + bundle) | passed |
| Self-test (`SLATE_SELFTEST=1`, debug build) | `RESULT PASS`, exit code 0: 105 PASS, 0 FAIL. Three runs in a row, each 105 PASS (41 s, 41 s, 32 s). After the guard added later (Deviation 6): one run, 107 PASS, 0 FAIL |
| Release build ignores `SLATE_SELFTEST` | Pass: no `slate-selftest.log` after 9 s; app on its launch screen |

The frontend counts after each task matched the plan: 53, 58, 64, 68.

### The self-test can fail

| Task | Result before the implementation |
|---|---|
| 1 | `FAIL self-test uses its own data folder: C:\Users\Mark\AppData\Local\app.slate.desktop`, `RESULT FAIL`, exit 1. This one run started an ephemeral session in the real data folder, as every self-test before it did; no profile was involved |
| 4 | With the `save_session` stub: `FAIL a save stores every cookie of the profile: []` and `FAIL the saved login is sent with the first request after unlock`, the other new checks PASS, exit 1. Exactly as the plan predicts |
| 5, 6, 7 | Did not compile before the implementation (`restore_session`, `set_history_enabled`, `add_bookmark` missing). The plan has no fail-first run for these |
| Guard (Deviation 6) | `FAIL a save before the tabs are restored keeps the saved tabs: []`, 106 PASS, `RESULT FAIL`, exit 1 |

The unit and component tests were each run before their implementation and failed as the plan
says: `db::init` missing; places 2 passed and 5 failed; cookies 3 passed and 3 failed; the
model tests did not compile; all 14 Browser tests failed until the screen called `restore`; the
PrivacySettings and StartPage suites could not be resolved; the 2 + 1 bookmark tests and the 4
`combobox` tests failed.

### The two decisions the self-test had to make (Task 4)

- **`GetCookies` with an empty address returns every cookie of the profile.**
  `PASS a save stores every cookie of the profile: ["sid", "keep"]`. No stop.
- **Restored cookies are in place before the first navigation.**
  `PASS the saved login is sent with the first request after unlock: sid=CANARY-SID-77f1; keep=yes`
  on the first run with the code as the plan has it. The `GetCookies` round-trip fallback was
  not needed and is not in the code.

### Self-test log

Third of the three consecutive runs. The 23 `INFO   not read:` lines are the same files as in
piece 2b's log and are left out here.

```
PASS ephemeral session starts: 
PASS self-test uses its own data folder: C:\Users\Mark\AppData\Local\Temp\slate-selftest-data
PASS filter engine is ready: 
PASS bundled lists block a known ad host: Some(true)
PASS test rules installed: 
PASS blank tab opens: Ok(1)
PASS blank tab creates no working folder: 
PASS page loads and reports its title: Some("Selftest One")
PASS tab reports its url: http://127.0.0.1:59322/
PASS no app objects in the page: "undefined,undefined,undefined"
PASS second tab loads: Some("Selftest Two")
PASS new tab is active: Some(3)
PASS only the active tab is visible: a=Some(false) b=Some(true)
PASS activating swaps visibility: a=Some(true) b=Some(false)
PASS hiding the page area hides the active tab: 
PASS navigation in an existing tab: Some("Selftest Two")
PASS history is reported: 
PASS script popup opens no tab: 3
PASS script popup is held for the user: ["http://127.0.0.1:59322/two"]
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
INFO referrer sent to another site (cannot be removed at this layer): ["http://site-a.localhost:59322/"]
PASS the referrer is still sent within a site: ["http://site-a.localhost:59322/blocktest"]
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
PASS working folder is under the webview root: Some("C:\\Users\\Mark\\AppData\\Local\\Temp\\slate-selftest-data\\webview\\2f9f9613dcad23ea8b1cc6f440a80953")
PASS no page text or cookie value on disk while open: []
INFO working-folder files that could not be read: 23
PASS lock closes every tab: 
PASS lock closes the session: 
PASS working folder deleted after lock: Some("C:\\Users\\Mark\\AppData\\Local\\Temp\\slate-selftest-data\\webview\\2f9f9613dcad23ea8b1cc6f440a80953")
PASS second ephemeral session starts: 
PASS allowed HTTP hosts are forgotten on lock: 
PASS page loads in the second session: Some("Selftest One")
PASS second session has a different working folder: Some("C:\\Users\\Mark\\AppData\\Local\\Temp\\slate-selftest-data\\webview\\a59c950a2c0105ccd9acf6956a58e0f9")
PASS tabs closed with the working folder kept: Some("C:\\Users\\Mark\\AppData\\Local\\Temp\\slate-selftest-data\\webview\\a59c950a2c0105ccd9acf6956a58e0f9")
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
PASS session for creating a profile: 
PASS profile created: 
PASS profile unlocks: 
PASS login page loads: Some("Selftest Login")
PASS background tab loads: Some("Selftest Two")
PASS a save stores every cookie of the profile: ["sid", "keep"]
PASS no cookie value readable on disk after lock: []
PASS profile unlocks again: 
PASS tabs are restored with their addresses and titles: [("http://127.0.0.1:59322/login", "Selftest Login"), ("http://127.0.0.1:59322/two", "Selftest Two")]
PASS the tab that was active is active again: Some(14)
PASS only the active tab gets a page: 1
PASS a restored tab's first request carries the saved login: sid=CANARY-SID-77f1; keep=yes
PASS a restored tab loads when it is shown: 2
PASS loaded pages are in the history: 2
PASS a visit is stored with its title: [Suggestion { url: "http://127.0.0.1:59322/two", title: "Selftest Two", bookmark: false }]
PASS history switched off: 
PASS nothing is recorded while history is off: 2
PASS history switched on: 
PASS history cleared: 0
PASS a bookmark is added: Ok(1)
PASS only web pages can be bookmarked: 
PASS saved logins cleared: 
PASS after clearing, no login is sent: 
PASS after clearing, no login is stored: 0
PASS restoring twice adds nothing: 2
PASS page loads after unlock: Some("Selftest Whoami")
PASS the saved login is sent with the first request after unlock: sid=CANARY-SID-77f1; keep=yes
PASS a restored HttpOnly cookie is still hidden from scripts: "keep=yes"
PASS profile unlocks a third time: 
PASS bookmarks survive a lock: [Bookmark { url: "http://127.0.0.1:59322/two", title: "Two" }]
PASS ephemeral session after the profile: 
PASS an ephemeral session starts with one blank tab: 1
PASS an ephemeral session receives no saved login: 
RESULT PASS
exit code 0
```

The run after the guard has the same lines (other port and tab ids) plus these two, after
`bookmarks survive a lock`:

```
PASS profile unlocks a fourth time: 
PASS a save before the tabs are restored keeps the saved tabs: ["http://127.0.0.1:55892/login", "http://127.0.0.1:55892/login", "http://127.0.0.1:55892/whoami"]
```

## What a script could check on `slate.exe`

No profile was created, unlocked or deleted in the real vault. That leaves two sources of
evidence, and they are kept apart below:

- **The self-test** (debug build, its own vault in `%TEMP%\slate-selftest-data`, a local test
  server) is the only place where a profile is locked and unlocked.
- **A scripted pass on the release `slate.exe`**, in ephemeral sessions only. As in pieces 2a
  and 2b the app was started with
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9334`, which exposes only the
  app's own UI; a script clicked and typed in that UI and read it back. Window geometry and
  processes were read with Win32 calls; the window was closed with `WM_CLOSE`. Pages came from
  a test server on `127.0.0.1:8765` that records the `Cookie` header of each request. Two real
  mouse clicks were sent as Windows input with Slate in the foreground. Display scale 100%.
  The pass ran twice; the second run was 42 PASS, 0 FAIL. The one failure of the first run was
  the script's own (it read the address field while the field still had focus from `Ctrl+T`
  and showed what was typed, not the tab's address) and was replaced by a check on the request
  reaching the test server. An ephemeral session uses the real data folder for its temporary
  database and working folder; both were gone after each run.

Page content cannot be read this way and the window is excluded from screen capture, so
nothing below says how anything looked.

### Task 4 Step 7: closing the window

| Check | Result | Evidence |
|---|---|---|
| The app exits within a second or two of the click, leaving no process | Pass | `WM_CLOSE` at the launch screen: no `slate.exe` and no `msedgewebview2.exe` for Slate's data folder after 0.97 s and 1.03 s. With three tabs open in an ephemeral session: 0.99 s and 1.04 s (14 WebView2 processes before, 0 after). With one YouTube tab: 1.8 s and 1.0 s |
| Nothing of the session stays on disk | Pass (ephemeral) | `webview` and `data\ephemeral` both empty one second after the exit |
| The site is still logged in after starting again and unlocking | **Not verified** | Needs a profile. The same code path (`lock_app` on a worker thread, then exit) is the one the self-test's lock uses |

### Task 8 Step 4: the page moves down

| Check | Result | Evidence |
|---|---|---|
| The list appears under the toolbar, without gap or overlap | Pass | Toolbar bottom 58, list top 58; list bottom 135, page area top 135 |
| The page moves down by the list's height | Pass | Page area 220,58 880×662 before; 220,135 880×585 with a two-entry list (77 px high). The native tab container had exactly the page area's rectangle in both states |
| Keyboard opens an entry and the page moves back up | Pass | Arrow down marked "Alpha Cats" (`aria-selected`, `aria-activedescendant`); Enter loaded `…/alpha`; list gone; container back at 220,58 880×662 |
| Mouse opens an entry | Pass | Click on the second entry loaded `…/beta` |
| Clicking into the page closes the list | Pass | Real click on the address field, text typed, list shown, real click in the middle of the page area: list gone |

### Task 9 Step 2: the eleven observations

| # | Check | Result | Evidence |
|---|---|---|---|
| 1 | Log in, three tabs, bookmark, Lock button, unlock: tabs listed, only the active one loads, still logged in, bookmark on the start page | **Not run on `slate.exe`.** Self-test only | Self-test, debug build, two tabs: both listed with address and title, the active one active again, one live page until the other is activated, the restored tab's first request carried `sid` and `keep`, the bookmark was there after a further lock and unlock. The bookmark on the start page of a new tab was seen in an ephemeral session only |
| 2 | The same, ending with the window's X | **Not verified** | Only the exit itself, above |
| 3 | The same, ending with the panic key | **Not verified** | No test presses the panic key or calls `lock_app` with `hide = true`; the tab-list-only save is untested |
| 4 | Idle lock | **Not verified** | |
| 5 | End the process from Task Manager after a minute | **Not verified** | The 30-second save was not observed running in a real session; `save_session` itself is what the self-test calls |
| 6 | Suggestions appear, the page moves down, keyboard and mouse open an entry | Pass (ephemeral) | See Task 8 Step 4 |
| 7 | Privacy: history off, clear history, sign out | Pass in an ephemeral session; **"stays logged out after lock and unlock" not verified** | Section showed "Nothing from this session is kept", the box checked and "4 pages remembered." Switched off: a newly visited page ("Delta Dogs") was not suggested. "Clear history": "0 pages remembered.", and typing "cats" then suggested only the bookmarked page, marked "(bookmark)". "Sign out of all sites": status "Signed out of all sites."; the reload sent no `Cookie` header where the request before had sent `sid=…; keep=yes`. In the self-test, on a profile: after clearing, no login was sent and none was stored |
| 8 | An ephemeral session right after: nothing restored, no suggestions, logged out, no bookmarks | Pass for ephemeral → ephemeral on `slate.exe`, and profile → ephemeral in the self-test | After the Lock button and a new ephemeral session: one blank tab, no bookmark list, no suggestions for "cats", no `Cookie` header on `/whoami`. Self-test after the profile: one blank tab, no saved login |
| 9 | A second profile sees nothing of the first | **Not verified** | No test opens two profiles. The guard (`with_session_of`) has no test of its own |
| 10 | Nothing readable in the data folder while locked | **Not run on the real folder.** Self-test only | Self-test: no file under its data folder contained the login cookie's value after a lock (every file readable). Unit test: a cookie's value and domain are not in the database file. The site name and bookmark title of a real session were not searched for |
| 11 | Memory | Recorded | Launch screen: 356 and 358 MB working set (160 and 161 MB private), 7 processes; piece 2b: 401 MB (198 MB). One tab on `youtube.com/watch?v=jNQXAC9IVRw`, 25 s after loading: 1,336 and 1,339 MB (1,015 and 1,039 MB private), 15 processes; piece 2b: 1,359 MB (1,090 MB). Whether the video was playing was not observed |

Other things the scripted pass showed: a session with nothing saved starts with exactly one
blank tab (the backend opens it now, not the UI); the bookmark button turned into "Remove
bookmark"; a new tab showed the bookmark as "Beta Cats, 127.0.0.1:8765" and a click loaded it
in that tab with one request and no extra tab; the Lock button left the `webview` folder empty.
The process count taken at that moment read zero WebView2 processes for Slate, which cannot be
right while its own UI is showing, so that reading is not used.

## Deviations from the plan

1. **One assertion in the plan's `places` test was wrong and was replaced** (Task 2). In
   `blank_text_suggests_nothing_and_wildcards_are_literal` the plan has
   `assert_eq!(urls(&suggest(&conn, "0_d", 10).unwrap()).len(), 2)`. The text `0_d` occurs in
   `…/1000_done` only (`…/100%_done` has a `%` between), so the count is 1 for any
   implementation, with or without escaping. The line is now
   `assert_eq!(urls(&suggest(&conn, "00_", 10).unwrap()), ["https://b.example/1000_done"])`:
   as a wildcard `_` would also match `00%` in the other address, so this does prove that `_`
   is literal. The implementation is the plan's, unchanged.
2. **`src/App.test.tsx` gained a `bookmarks` mock** (Task 7). The plan gives that file a
   `restore` mock in Task 5 and does not mention it again; without `bookmarks` the Browser
   screen threw in the App test.
3. **The new Browser test waits for the tab before clicking the bookmark button** (Task 7).
   As written it found "Bookmark this page" at once, on the toolbar that is shown before the
   tab list arrives, where the button is disabled; the click did nothing. One line,
   `await screen.findByRole("button", { name: "Example" })`, as the neighbouring tests do.
4. **Manual steps were run by script, on the release build, in ephemeral sessions** (Task 4
   Step 7, Task 8 Step 4, Task 9 Step 2), not with `pnpm tauri dev` and a profile. What that
   leaves open is under "Not verified".
5. The plan file was committed with Task 1 (`git add -A`).
6. **`save_session` writes the tab list only once the session's tabs have been restored**
   (added after the nine tasks, at the user's request). As the plan has it, a save that ran
   before the UI's `browser_restore` call (the 30-second save, a lock or the panic key landing
   in that short window) wrote the still empty list over the profile's saved tabs. Now such a
   save leaves the saved list as it was; cookies are saved as before. The self-test checks it:
   its third unlock locks without restoring, and the fourth gets the three tabs back. Because
   of the guard, the self-test's first profile session now calls `restore_session` after
   unlocking, as the browser screen does; without that call its tabs were, correctly, not
   saved and six later checks failed. No assertion was changed. The rerun after the guard
   covered `cargo test` (129 + 1), `pnpm test` (68), `pnpm build` and the self-test; the
   release build and the scripted pass on `slate.exe` were not repeated.

Nothing needed changing for the compiler: every snippet compiled as written, including the
WebView2 calls. The spike's `cookies` and `set_cookie` agree with the plan on the shape of
`GetCookies`, `CreateCookie`, `SetExpires`, `SetIsHttpOnly`, `SetIsSecure` and
`AddOrUpdateCookie`; `SameSite`/`SetSameSite` are not in the spike and compiled against the
bindings as the plan has them. Every "replace X with Y" found X as the plan quotes it.
`Toolbar.tsx` held nothing beyond the plan's version before it was replaced.

The two rules were kept: writes of data gathered earlier (`save_cookies`, the tab list,
`record_visit`, `retitle_visit`, `clear_cookies`) go through `with_session_of`; copies into
`Browser` (`load_session_data`, `restore_session`, `set_history_enabled`) happen inside
`with_session`; `read_cookies` is reached only from `save_session`, which skips it on the main
thread; `lock`, `browser_close`, `browser_activate`, `browser_cycle` and `browser_restore` are
`#[tauri::command(async)]`.

## Observations

- A save that ran before the tabs were restored used to replace the saved tab list with an
  empty one. This is fixed; see Deviation 6.
- "Sign out of all sites" and a 30-second save can overlap: a save that read the cookies just
  before the sign-out can write them back after it. The next save (30 seconds later, or the
  lock) reads the now empty set and corrects it; only a crash in between would leave them
  stored.
- The self-test's profile database stays in `%TEMP%\slate-selftest-data` until the next run
  empties it. It is encrypted, made with the fast test key derivation and a fixed passcode, and
  holds only the test server's addresses and cookies.
- Tab ids continue across sessions within one run of the app (the restored tab was id 14).
- Exit after the window's X took about one second in every case, with up to three tabs.
- An ephemeral session has working history, suggestions and bookmarks of its own; they go with
  the session.

## Not verified

- **Everything that needs a real profile in the real vault**: items 1 to 5, 9 and 10 of Task 9
  Step 2 on `slate.exe`, the login half of Task 4 Step 7, and "stays logged out after lock and
  unlock" in item 7. For items 1, 7 (part), 8 and 10 the self-test gives evidence on the debug
  build with a test server; for 2 to 5 and 9 there is none beyond the code being shared.
- **A real site.** Every login here is two cookies from a test server over plain HTTP on
  `127.0.0.1`. Secure cookies, SameSite values other than the default, cookies for a domain
  with a leading dot, and a site with many cookies were not exercised end to end (the storage
  round trip of those fields is unit-tested).
- **The panic key** with a profile: that the tab list is saved and nothing waits.
- **The 30-second save** running by itself in a real session, and what a killed process leaves.
- **The idle lock, `Win+L` and lock on minimise** with a profile (minimise now locks on a
  worker thread; not exercised).
- **Two profiles**: that nothing crosses from one to the other.
- How anything new looks: the start page grid, the suggestion list, the bookmark star, the
  Privacy section. Only text, labels, state and rectangles were read.
- A second display scale. Every scripted check ran with the debugging flag set.
- No code review was requested for this branch.

## Known gaps

- Logins that a site keeps in local storage or IndexedDB instead of cookies are not remembered.
- The panic key and a crash can lose up to 30 seconds of cookie changes.
- There is no page that lists the history.
- Restored tabs come back at their address, not with their back/forward history or scroll
  position.
- Cookies are read only while at least one tab has a live page; a session in which every tab
  is still suspended saves no cookies, which loses nothing because none can have changed.
- The search engine is still fixed (the plan's open question 4).
