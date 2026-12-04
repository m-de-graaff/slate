# Extensions: design

Status: design, not built. Revised once after an audit (2026-12-04).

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
| `cookies:<host>` | Read that site's sign-in cookies | Script Finder |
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

## Risks

- **The building-block list grows until plain Slate is the old app again.** The rule under
  "Decisions" is the guard; each new block is reviewed against it.
- **The sandbox may not hold on WebView2.** The spike is first for that reason.
- **Rewrites lose behaviour.** Each move ports the existing tests before the Rust is deleted.
- **The manifest is fixed before the phone's needs are known.** Hence the format version.
