# Slate

A private browser for Windows, with a companion app for Android. Everything a profile holds
(history, tabs, sign-ins, saved media, settings that say what you use it for) lives in an
encrypted vault that is closed whenever the app is locked. What Slate does beyond browsing
comes from extensions.

Slate is a Tauri 2 app: a Rust backend, a React interface, and WebView2 for the pages you
visit.

## What is in it

- **The browser.** Tabs are their own WebView2 windows, kept apart from the app's interface.
  Their traffic goes through Slate's own local proxy, with blocking and a choice of DNS.
- **The vault.** One SQLCipher database per profile. The plain settings file beside it never
  holds anything that tells what the app is used for.
- **Locking.** By hand, by a global key, when the window is minimized, and when Windows
  locks. Locking closes every tab and every extension.
- **Extensions.** A `.slate` file adds pages, settings and background work to Slate. Each
  runs in a sandboxed frame and can only do what its permissions, approved on install, allow.
  See [Extensions](#extensions).
- **The phone.** An Android app that pairs with a profile over the local network.
- **Updates.** Settings → About has Check for updates. Slate asks only when you press it;
  an update is a signed installer from this repository's releases.

Some features are still built in and are moving out into extensions one at a time: the media
library, downloads, and the tools around them. The plan and its state are in
[`docs/plans/2026-12-04-extensions.md`](docs/plans/2026-12-04-extensions.md).

## Installing it

Download the file ending in `x64-setup.exe` from the
[latest release](https://github.com/m-de-graaff/slate/releases/latest) and run it. It installs
for the current user and asks for no administrator rights. Windows may warn that the
publisher is unknown: the installer is not signed with a certificate. Installing over an
older version keeps your profiles.

## Running it from source

You need Rust (stable), Node 22 or later with pnpm, and on Windows the WebView2 runtime,
which Windows 11 has.

```powershell
pnpm install
```

```powershell
pnpm tauri dev
```

That starts Vite on port 1420 and the app against it. To build the installer:

```powershell
pnpm tauri build
```

## Checking it

| What | Command | Where |
|---|---|---|
| Interface tests | `pnpm test` | repository root |
| Type check and build | `pnpm build` | repository root |
| Rust tests | `cargo test --lib` | `src-tauri` |
| The app, end to end | see below | `src-tauri` |

The self-test starts the real app with a vault of its own in the temp folder, drives it
through about two hundred checks (tabs, blocking, the vault, locking, extensions in their
real frames, the phone), and writes the result to `%TEMP%\slate-selftest.log`. Vite must be
running on port 1420.

```powershell
$env:SLATE_SELFTEST = '1'; cargo run --manifest-path src-tauri/Cargo.toml
```

It also measures whether an extension's background page keeps time, and fails if it does
not: that depends on how WebView2 treats frames nobody can see.

## Extensions

An extension is a zip named `<id>.slate`: a `manifest.json`, the pages it adds, and their
scripts. A `marketplace.slate` is a zip of several with a list of their hashes. Install
either under Settings → Extensions; the permissions are shown first.

What an extension can add:

| Place | Manifest entry |
|---|---|
| A page that runs unseen while the profile is open | `background` |
| A full page, opened from the bottom of the sidebar | `view` |
| A section under its name in Settings | `settings` |
| A toolbar button and a bar under the toolbar | `bar` |
| A strip under the video in the player | `player` |

What it can ask for:

| Permission | Allows |
|---|---|
| `storage` | Its own encrypted storage in the profile |
| `net:<host>` | Fetching from that site, through Slate's proxy |
| `cookies:<host>` | Requests with your sign-in there; it never sees the cookies |
| `bluetooth` | Finding and controlling Bluetooth devices nearby |
| `video-clock` | Which video is playing in front, and where in it |
| `local-socket` | A web socket to a program on this computer |
| `stored-scripts` | The scripts the profile keeps for its videos and pages |
| `files:<ext>` | Reading files of that kind in folders you name |

An extension's page has no origin, no network and no way to the app's window. It asks for
everything by message, and the Rust side checks every call against the extension's
permissions. The interface it gets is described in `api/slate.d.ts` of the extensions
repository, [slate-extensions](https://github.com/m-de-graaff/slate-extensions), which also
holds the extensions themselves and the script that packs them.

## Where things are

| Path | What |
|---|---|
| `src/` | The interface (React). `src/extensions/` is the window's side of extensions |
| `src-tauri/src/` | The desktop app (Rust): browser engine, proxy, locking, the blocks extensions use |
| `src-tauri/core/` | `slate-core`: the vault and everything shared with the phone app |
| `src-tauri/src/extensions/` | Serving extension pages, checking their calls, and one module per permission |
| `src-tauri/src/scripts/`, `src/scripts/` | Marks on the videos of web pages that have a script, and making a script from a video. Playing one on a device is the Sync extension's work |
| `docs/plans/` | The design of each part, with what was built and what was measured |
| `extensions/` | A checkout of slate-extensions, ignored by this repository |

## Releases

A tag `v<version>` matching `version` in `src-tauri/tauri.conf.json` builds the Windows
installer, signs it for updates and attaches it to a draft release. Publishing the draft
makes it the version installed apps update to. The steps are in
[`docs/plans/2026-12-04-auto-updates.md`](docs/plans/2026-12-04-auto-updates.md). The Android
app is built by its own workflow.
