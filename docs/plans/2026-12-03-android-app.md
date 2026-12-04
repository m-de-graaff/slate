# Piece 5: the Android app

Status: built on 2026-12-04, tasks 2 to 7 in a first form. Nothing Android is installed on
this PC: `.github/workflows/android.yml` builds a signed arm64 APK on GitHub's runners (their
JDK, SDK and NDK) on every push to `capture`, as the artifact `slate-apk`. Not yet: the panic
gesture, resumable copies, and the emulator run of task 8.

## What it is

A phone companion to the desktop, not a second browser. It pairs with a desktop profile by QR
code (piece 6), then shows that profile's library, plays its videos, and can keep copies on the
phone, all behind its own passcode.

A browser on Android would need a different engine and a different set of privacy controls
(Android System WebView has no per-request hook like WebView2's), so browsing stays on the
desktop.

## Stack

Tauri 2 mobile, from the same repository:

- **Shared Rust:** the core crate's `crypto`, `vault`, `db`, `media` (encrypted chunked
  store) and `sync::client` compile for Android unchanged. Windows-only modules (`browser`,
  `net`, `capture`, `lockwatch`, the WebView2 parts) move behind `cfg(windows)` or a `desktop`
  feature, so the Android build leaves them out.
- **UI:** the same React and Vite setup and the same design tokens, with a separate entry
  (`src/mobile/`) laid out for touch: bottom bar with Library, Playlists and Settings.
- **Playback:** the same `media` URI scheme as the desktop, served from the phone's encrypted
  copies or streamed from the desktop through `sync::client` reads. MSE is fed by fragment, as
  on the desktop.

## Screens

1. **Lock:** a passcode opens the phone's vault, the same Argon2id and XChaCha20 vault as on
   the desktop. It locks when the app goes to the background, after an idle time, and on a
   panic gesture (volume-down twice).
2. **Pair:** scan the desktop's QR code with the camera (`tauri-plugin-barcode-scanner`). The
   phone stores the device id, key and desktop address in its vault.
3. **Library:** the desktop's videos (when the desktop is reachable) merged with the copies on
   the phone. Each row shows whether it is on the phone; there is a "Keep on phone" action.
4. **Player:** full screen, seeking by fragment index, next in playlist.
5. **Settings:** auto-lock time, forget the desktop, delete all copies, change the passcode.

## Privacy on the phone

- `FLAG_SECURE` on the activity, so no screenshots and a blank thumbnail in Recents.
- No Android backup (`allowBackup=false`, data-extraction rules exclude everything).
- Nothing outside the app's private storage; copies are sealed chunks, as on the desktop.
- Only one network permission, used only to reach the paired desktop's LAN address.
- Neutral app name and icon, matching the desktop's non-suspicious naming.

## Tasks

1. **Done (2026-12-03).** The shared code is its own crate, `src-tauri/core` (`slate-core`):
   crypto, vault, db, session, state, settings, error, media, names, fmp4, videos, playlists,
   places and `sync::{channel, protocol, client, devices}`. It depends on no Windows, webview or
   Tauri crate (`cargo tree -p slate-core`). The desktop app re-exports it. Still to check once
   the toolchain is here: `cargo check -p slate-core --target aarch64-linux-android`
   (SQLCipher's vendored OpenSSL needs the NDK's compiler).
2. **Done (2026-12-04).** `pnpm tauri android init`, run on the runner; the project is kept in
   `src-tauri/gen/android`. `MainActivity` sets FLAG_SECURE; `allowBackup=false`, and
   `data_extraction_rules.xml` excludes everything from backup and device transfer.
   `tauri.android.conf.json` builds `mobile.html` (`pnpm build:mobile`) as the phone's page,
   with identifier `app.slate.phone`. The desktop's modules are `cfg(desktop)`; `src/phone`
   holds the phone's `phone_*` commands and its `media` scheme, and also builds on the desktop
   so that clippy and `phone::e2e` (pair, stream, keep, play offline, no plaintext on disk,
   against the real desktop server) cover it.
   Was: manifest: FLAG_SECURE, no backup, network permission.
3. Mobile vault commands: create, unlock, lock (reusing `vault`).
4. Pairing screen with the barcode scanner plugin; credentials into the vault.
5. Library screen: `Client::connect`, list videos and playlists, posters.
6. Streaming player over `sync::client` reads; then "Keep on phone" copying into the phone's
   `MediaStore` with progress, resumable.
7. Lock triggers: background, idle, panic gesture. **Background and idle done** (in
   `PhoneApp.tsx`: hidden page, or the settings' time with no touch and no video playing).
   The panic gesture is not.
8. Verification: Rust unit tests on the host; an emulator run that pairs with the desktop app
   over the emulator's host address (10.0.2.2), plays a video, and finds no plaintext in the
   app's storage (`adb shell run-as`).

## Toolchain to download (needs OK)

| What | From | Size |
|---|---|---|
| JDK 17 (Microsoft Build of OpenJDK) | learn.microsoft.com/java/openjdk | ~190 MB |
| Android SDK command-line tools, platform 35, build-tools, platform-tools | developer.android.com | ~350 MB |
| Android NDK r27 | developer.android.com | ~700 MB (~2 GB installed) |
| Rust targets aarch64/armv7/x86_64/i686-linux-android | rustup | ~300 MB |
| Emulator + x86_64 system image (optional) | developer.android.com | ~1.5–2 GB |
