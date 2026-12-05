# Extensions: design

Status: steps 1 and 2 are built on the `extensions` branch (2026-12-05); see "What is built"
at the end. Steps 3 to 8 are not. Revised once after an audit (2026-12-04).

## What the user asked for

Slate should be a very basic private browser by default. Everything adult-specific becomes an
extension: a single `[name].slate` file that adds interface and behaviour. Extensions show at
the bottom of the sidebar. They install from a file or a GitHub address, and a
`marketplace.slate` can carry several at once. Extensions can hold phone code, and an
extension installed on the desktop reaches the paired phone.

Decided with the user (2026-12-04):

- These become extensions: **Library, Downloads, Sync (devices), Script Finder, Script Maker,
  Page badges, Panic key**.
- These stay in plain Slate: the browser, blocking, DNS and proxy, history, profiles and the
  vault, updates, **phone pairing**.
- The built-in online lookup (`haptics/online.rs`) goes once extensions cover what it does.
- Extension source lives in a gitignored `extensions/` folder with its own git repository.

Proposed by the audit, against the user's first answer, and still theirs to overrule:

- **Auto-lock stays in core.** It is native by nature (idle time, Windows lock events),
  background JavaScript is slowed when the window is minimized, which is when it matters, and
  a private browser whose vault never locks itself is a worse default.
- **Panic key is a thin extension**: a switch and a key picker over a native building block.

## Decisions

**Language: TypeScript, shipped as JavaScript.** Desktop and phone are the same React and
Tauri stack, so one package serves both. Native extensions would need a Windows and an
Android build each; Python needs an interpreter shipped; a language of our own buys nothing.

**Trust: sandboxed, with declared permissions.** An install spreads to the phone, so a
full-trust extension from a GitHub address could read the vault on two devices. Rust keeps
the native work as generic building blocks; extensions hold the adult-specific logic and
reach the building blocks only through permissions the user approved.

**A building block must be generic and narrow.** "Serve this encrypted file", not "the video
library". "Download this address into the media store", never "run yt-dlp with these
arguments" (free arguments let an extension read any file or run any program). If a block
cannot be described without naming an adult feature, it belongs in the extension.

## The `.slate` file

A zip holding:

- `manifest.json`: `manifest` (format version, starts at 1), `id`, `name`, `version`, icon,
  permissions, the places it adds to the interface, and entry points each marked `desktop`,
  `mobile` or `both`.
- the compiled JavaScript entry points
- assets

`marketplace.slate` is the same zip format holding several `.slate` files and a list of them
with their SHA-256 hashes.

## Where extensions live

Inside the encrypted vault, per profile. A locked Slate shows no sign of what is installed,
and the unencrypted settings file keeps its rule of never revealing what the app is for.

On lock, every extension frame is destroyed and its building-block handles are dropped. On
unlock they start fresh.

## Runtime

Each extension runs in a sandboxed iframe inside Slate's own window, served from an internal
address backed by the vault. The frame has an opaque origin and no access to Tauri. It sends
requests by `postMessage` to Slate's shell, which forwards them to Rust. **Rust checks every
request against the extension's granted permissions**; the shell is not the boundary.

This is unproven on WebView2, and today's content security policy forbids frames. Step 1
therefore opens with a spike that must show, in the real app:

1. a sandboxed frame from the internal address loads and runs under a tightened policy;
2. code in that frame cannot reach Tauri's command channel by any route;
3. the frame cannot fetch anything except through Slate.

If the spike fails, the runtime is redesigned (a separate webview per extension is the
fallback) before anything else is built.

## Places an extension can add to

Step 1: an entry in the Extensions area at the bottom of the sidebar that opens a full-page
view; a section in Settings; a background script. Later steps add places as an extension
needs them (the bar over a page, the player, the toolbar).

## Permissions

Shown and approved on install. An update that asks for more is approved again.

| Permission | Gives | First needed |
|---|---|---|
| `net:<host>` | Fetch from that site, through Slate's proxy and DNS | Script Finder |
| `cookies:<host>` | Send requests as the user on that site, and learn its cookies' names (never their values) | Script Finder |
| `storage` | The extension's own encrypted storage | Script Finder |
| `video-clock` | Time and paused state of the video playing in a tab or the player | Sync |
| `bluetooth` | Talk to Bluetooth devices the user picks | Sync |
| `page-script:<host>` | Run the extension's script in pages on that site | Page badges |
| `media` | Store, list and stream encrypted media | Library |
| `fetch-media` | Download an address into the media store | Downloads |
| `phone` | Talk to the extension's own half on the paired phone | Library |
| `lock` | Lock Slate; register the global key | Panic key |

`page-script` is the most dangerous: it breaks the engine's rule that nothing is injected
into remote pages. It is limited to listed sites, the script may only message its own
extension, and the install screen names it in plain words. It gets its own design in step 5.
Sync uses the narrower `video-clock` instead so it needs no page script at all.

## Extensions that need each other

Today's features lean on each other (Sync plays scripts attached to Library videos, Downloads
saves into Library, Script Finder hands scripts to Sync), so extensions must be able to.

- `needs` in the manifest lists the extensions that must be installed first. Installing
  without them is refused; removing one that another needs is refused.
- A background page offers things by name (`slate.provide`). Another extension may call them
  (`slate.call`) only if it lists the offering one under `needs`, which the user saw on install.
- `provides` lists what an extension offers to Slate itself, by kind. The first kind is
  `scripts`: find scripts for a title, fetch one, say which sites are reachable. Slate asks
  every running provider. When Sync becomes an extension it asks the same way.

## Parity: nothing is lost by moving

A feature's Rust code is deleted only when all of these hold, and the step's verification
note records them:

1. A list of what the feature does today exists, written before the move, from its code,
   its tests and its screens.
2. Every existing test of the moved code is ported and passes against the extension. A test
   that cannot be ported is named, with the reason.
3. The app's self-test (`SLATE_SELFTEST=1`) starts the built extension in its real frame.
4. Each item of the list is checked in the running app, or marked as not checked.

## Data that is already there

Moving a feature must not strand what a profile holds. Library videos, playlists, attached
and kept scripts stay in their tables; the building block an extension gets (`media`, and a
scripts block for Sync) reads those tables, so nothing is copied or converted. What is only
a cache may be dropped: the index of scripts seen online is rebuilt by Script Finder in its
own storage, and the old table is left unread.

## Authenticity

An install from a file trusts the file. An install from GitHub records the repository and the
package's SHA-256; a marketplace list pins a hash per extension. Updates come only from the
recorded source. Signing with a publisher key, as Slate's own updater does, is added in
step 3.

## Dev setup

`extensions/` (gitignored, own repository): `api/` with the TypeScript types for the
extension API, one folder per extension, and a `pack` script that builds each `.slate` and
the `marketplace.slate`.

## Steps

Each ships on its own.

1. **Platform.** The spike above, then: the format, the runtime, `net` / `cookies` /
   `storage`, install from a file, the sidebar area, teardown on lock, the dev repository.
2. **Script Finder**, the first extension. EroScripts and FapTap lookup in TypeScript, with
   the 17 tests of `online.rs` ported. The built-in lookup commands and the lookup part of
   Settings are removed. `online.rs` itself is trimmed to what built-in Page badges still
   calls and survives until step 5. A temporary call hands a found script to built-in sync;
   it goes in step 4.
3. **GitHub and `marketplace.slate` installs**, updates, signing.
4. **Sync (devices).** `video-clock` and `bluetooth`; the device protocols, funscript timing
   and the SyncBar move to TypeScript.
5. **Page badges and Script Maker.** `page-script` is designed and built; `online.rs` and
   `marks.rs` are deleted. Script Maker is a thin extension over a Rust "make a script for
   this media" block, because the motion analysis is heavy and already written.
6. **Library, and the phone.** `media` and `phone`; how a phone half talks to its desktop
   half; installs syncing to the paired phone. The phone design happens here because Library
   is the first extension with a phone part to test it against.
7. **Downloads.** `fetch-media`.
8. **Panic key.** `lock`.

## Step 4, Sync: timing measured first (2026-12-05)

The user chose to move all of device sync out: protocols and timing in TypeScript too. The
worry was that a background page cannot keep time. Measured in the running app by the
self-test, with the loop the built-in driver runs (every 15 ms, work out a move, hand it to
the app):

| Background page kept | Timer ticks | A call reaching the app |
|---|---|---|
| in a part of the window that is not laid out (`hidden`, as step 1 had it) | one a second | under 1 ms, but the page then waits up to 3.6 s for the answer |
| one pixel, transparent | one a second | the same |
| 16 pixels inside the window, underneath everything | all of them, at most 2 ms late | 0.3 ms usually, 2 ms for 19 in 20, 20 ms at worst |

The last row held with the window minimized as well. The built-in loop sleeps 15 ms on a
thread, so it is no better. Background pages are therefore kept the third way, and the
self-test fails if such a page loses more than one tick in ten or is late by 10 ms.

Not measured: a video in full screen over the whole window, the window fully covered by
another program's, and hours of running. This rests on how the engine treats frames it
thinks nobody can see, which can change with a WebView2 update; the self-test is the guard.
If it ever fails, the fallback is a block that plays writes the extension timed ahead.

`slate.time.now()` gives every extension the app's clock. It needs no permission.

### Stages

Each leaves the app working; the Rust code goes only in the last.

1. **The logic, in `extensions/sync`.** Funscript reading and the line between actions, the
   plan that sends each move once, the clock and what counts as a jump, the Handy (both
   firmwares) and Sam Neo 2 packets, the Intiface messages. Pure functions; every Rust test
   of `core/scripts.rs`, `haptics/mod.rs` (the plan), `bluetooth/protocol.rs` and
   `buttplug.rs` ported.
2. **Blocks.** `bluetooth` (find devices by advertised name, connect, write, be told when
   one goes), `video-clock` (where the video in a tab or the player is, pushed to the page),
   a socket to a program on this computer for Intiface, reading a folder the user chose,
   and the attached and kept scripts in their present tables. Events from the app to a page.
3. **Places.** A toolbar button, a bar under the toolbar, a strip in the player.
4. **The extension.** Its background page drives; its bar, strip and settings replace
   `SyncBar`, the player's sync strip and Settings → Sync. Script Finder `needs` it and
   hands scripts over by `slate.call`; `script_target` and `script_attach_fetched` go.
5. **Parity, then deletion.** The list of what sync does today checked item by item in the
   running app with a device; then `haptics/` goes, except what Page badges and Script
   Maker still use until step 5 of the main list.

Stage 1 is done (2026-12-05): `extensions/sync/src` holds `script.ts`, `plan.ts`,
`protocol.ts` and `intiface.ts` with 29 tests, every one of the Rust tests of that logic
among them. Not ported yet, because they test what later stages bring: which tab is followed
(2 tests, with the background page) and the connection to Intiface (2 tests, with the
socket). Nothing in the app uses the TypeScript yet; the built-in driver still runs.

Stages 2 to 4 are built (2026-12-05), by five sessions working at once against a contract
committed first (`extensions/api/slate.d.ts`, the SDK, a stub per block): the blocks in
`src-tauri/src/extensions/{bluetooth,video,socket,files,stored}.rs`, the toolbar button, bar
and player strip in the app's window, and the extension in `extensions/sync` (131 tests).
The self-test installs the built `sync.slate` and its background page answers from its
frame. **Not done:** nothing has driven a real device; the built-in driver is still there
and still the one in use; and `extensions/sync/PARITY.md` lists what the extension cannot
do yet because the API lacks it: following a video in a tab behind, opening a found
script's page or a sign-in, taking a script downloaded in a tab, opening its own settings
from the bar, attaching a kept script to any library video, stopping a scan, a stop packet
on lock, and telling an ephemeral session apart. The built-in prefs are not carried over.

The gaps are closed (2026-12-05), again contract first and five sessions at once:
`video.watch` (a tab behind), `scripts.open` and `signIn` from providers, `files.expect`
(a script downloaded in a tab), `ui.settings`, the player source's page,
`bluetooth.stopScan`, stop packets given at connect and written before a device is let go,
keep and save refused in an ephemeral session, and the built-in settings taken over once.
What remains is in `extensions/sync/PARITY.md` and is small. Still true: no real device
has been driven, and the built-in driver is in place and in use.

Stage 5 is done (2026-12-05), on the branch `remove-built-in-sync`: the user installed Sync,
tried it with a device and asked for the built-in one to go.

- **Gone from Rust:** `haptics/bluetooth/` and `haptics/buttplug.rs`; the driver in
  `haptics/mod.rs` (the plan, the clock, the 15 ms loop, following a tab); the catch of a
  downloaded script and its hook in `browser/engine.rs` (the extensions' `files.expect`
  hook stays); the commands `haptics_status`, `haptics_connect`, `haptics_disconnect`,
  `haptics_scan`, `haptics_bluetooth`, `haptics_set_prefs`, `haptics_test`, `haptics_load`,
  `haptics_clock`, `haptics_tab`, `haptics_tab_attach`, `haptics_tab_attach_found`,
  `haptics_tab_detach`, `haptics_tab_only`, `script_suggest`, `script_attach_found`,
  `script_target`, `script_open_found`, `script_attach_fetched`, `script_export`,
  `script_keep_page`, `script_feel`; and from `core/scripts.rs` what only the driver read
  (`next_after`, `position_at`, `speed_at`, `in_range`). `btleplug` and `tungstenite` stay:
  the `bluetooth` and `local-socket` blocks use them.
- **Gone from React:** `src/haptics/`, `src/extensions/scripts.ts` (the bridge that fed
  Script Finder's results to the built-in driver), the device and "script for this video"
  parts of the bar, Settings → Sync's Bluetooth, Devices, Intiface and Feel, the player's
  folder and online offers, and Downloads' "Keep in vault" and "Export file" for a page's
  script (both are in Sync's bar).
- **What is left, under names that say what it is:** `src-tauri/src/scripts/` (was
  `haptics/`) holds page marks (`marks.rs`, `online.rs`, `folder.rs`), Script Maker
  (`make.rs`) and the Library's script commands; its state is `Scripts`, its choices
  `MarkPrefs` (`folder`, `mark_pages`, `online`) with the commands `marks_prefs`,
  `marks_set_prefs`, `page_marks`, `page_marks_only` and `page_script` (the page's script,
  which Downloads saves with its video). In React, `src/scripts/`: `MarksBar`,
  `MarksSettings` (Settings → Scripts), `api.ts`, `feel.ts`. The toolbar's marks button is
  shown only while marks are on.
- **Nothing stored is touched.** The choices stay in the profile under the key `haptics`,
  written back with the entries the built-in driver kept there left as they are, because
  `stored.formerSettings` still hands them to Sync once. No table is dropped.
- **Feeling a made script before keeping it** goes through Sync: `script_made_text` gives
  the shaped script's text to the app's window, which asks Sync's background page for
  `preview` (`src/scripts/feel.ts`). Without Sync running the control is not shown.
- **The self-test** lost the checks that drove the built-in sync (a script found in the
  folder for a library video and attached; a script attached to a page being followed, its
  clock reported, left and come back to) and had two adapted: the marks checks call the new
  commands, and the download check expects a script on an extension's behalf
  (`files::expect_for_selftest`) where it asked the built-in catch. It gained one: a made
  script is handed over as text. Run afterwards on the built app: it passes, 202 checks.

Step 5 of the main list is still to do: page marks and Script Maker are the app's own.

## Risks

- **The building-block list grows until plain Slate is the old app again.** The rule under
  "Decisions" is the guard; each new block is reviewed against it.
- **The sandbox may not hold on WebView2.** The spike is first for that reason.
- **Rewrites lose behaviour.** Each move ports the existing tests before the Rust is deleted.
- **The manifest is fixed before the phone's needs are known.** Hence the format version.

## What is built (2026-12-05)

**Step 1, the platform.**

- `core/src/extensions.rs`: packages, manifests, permissions, storage, `marketplace.slate`
  reading; in the profile's encrypted database.
- `src-tauri/src/extensions/`: the `ext` scheme, the commands, and the checked calls
  (`storage.*`, `net.fetch`, `cookies.names`, `tabs.open`). Redirects are followed hop by
  hop so each is checked.
- `src/extensions/`: the frame, the message host, Settings → Extensions (install from a
  file with the permissions shown first, switch off, remove), and the sidebar area.
- `extensions/` (its own repository): the API types, `pack.mjs`, Script Finder.

**Step 2, Script Finder.** `online.rs` and `matching.rs` ported to TypeScript with all 27 of
their tests (4 adapted: sign-in is told by cookie name, threads became tasks, "no proxy"
became a failing fetch). The built-in `script_lookup` and `script_apply_found` commands and
the code only they used are gone; `script_target` and `script_attach_fetched` take their
place. The player and the sync bar look the same.

**The sandbox, measured in the running app** (the self-test's probe extension):

- Its frame has no origin. The parent window, `localStorage`, cookies, popups, `eval` and
  inline scripts are all refused.
- Requests, images, sockets and beacons it starts itself never leave; nothing arrived at
  the test server.
- **Tauri puts its command object into every frame, the sandboxed one too.** No command got
  through: the page's policy refuses the request, and Tauri refuses a caller that is not the
  app's own page. The fallback of a webview per extension was not needed. This rests on
  Tauri's own check as well as ours; the self-test would show a regression.
- The API refuses every call the probe had no permission for.

**Known gaps.**

- A frame can still navigate itself. Every tab's and frame's traffic goes to a dead proxy,
  so that reaches nothing on the internet, but Chromium does not proxy loopback addresses:
  a page can make one request, carrying what it likes in the address, to a program
  listening on this computer.
- EroScripts' script files are fetched from `/uploads/short-url/…`, which redirects. If the
  forum sends that to another host (a file store), the fetch is refused, because Script
  Finder has no permission for it, and the user gets the topic opened instead, as when a
  fetch failed before. Not checked: it needs a signed-in account.
- Parity items 1 and 4 above were not done for step 2: there is no written list, and the
  lookup was not exercised against the real sites in the running app.
- Esc does not leave an extension's view while the keyboard focus is inside its frame.
- Page marks still use the trimmed Rust `online.rs`, with the old "online" switch, until
  step 5. The index of scripts seen is therefore kept twice.
- The folder of scripts is set twice: under Settings → Scripts for marks, and in Sync's own
  settings for the video in front. Sync takes the first over once, with the rest of the
  built-in settings, and they go their own ways after that.
- Feeling a made script needs a Sync that offers `preview`; an older one answers
  `not_offered` and the player says to update it. After "Use it" the player ends the
  preview; whether Sync then plays the newly kept script without the video being reopened
  is Sync's to get right and was not tried with a device.
- With the built-in driver gone, the app itself stops no device on lock: `extensions::shut`
  does, through the stop packets extensions give at connect.
- The extension settings frame shows sign-in state and index size, not the background
  page's last note.
