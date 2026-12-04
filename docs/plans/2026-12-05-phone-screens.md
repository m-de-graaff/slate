# Phone screens before the toolchain

Status: built on 2026-12-05: 8 tests pass, and lock, library and settings were checked at 390x844 in the preview. Part of `2026-12-03-android-app.md` (screens 1 to 5), done
ahead of tasks 2 to 8, which wait for the user's OK to download the Android toolchain.

## Why now

The phone app's interface is React, like the desktop's. It can be written, tested and seen
at phone size in the browser preview without the JDK, SDK or NDK. When the toolchain arrives,
the Rust side implements the commands these screens call, and nothing here has to wait.

## What is built

- `mobile.html` and `src/mobile/main.tsx`: the phone's own entry. The desktop entry
  (`index.html`) is unchanged.
- `src/mobile/api.ts`: the commands the screens call, named `phone_*`. They are the contract
  for tasks 3 to 7:
  - `phone_status` → `{ vault: "none" | "locked" | "open", desktop: { profile, address } | null }`
  - `phone_create(passcode)`, `phone_unlock(passcode)`, `phone_lock()`
  - `phone_scan()` (camera, returns the QR text), `phone_pair(code)`, `phone_forget()`
  - `phone_videos()` → `{ reachable, videos: PhoneVideo[] }`, `phone_playlists()`
  - `phone_keep(id)`, `phone_drop(id)`, `phone_copies_delete()`
  - `phone_settings()`, `phone_set_settings({ lock_after_secs })`,
    `phone_change_passcode(old, new)`
  - Event `phone-copy` with `{ id, progress }` while a copy is made.
  - Video and poster addresses use the same `media` scheme as the desktop.
- Screens, in the desktop's style (same tokens, hairline borders, one accent), laid out for
  touch: 44 px targets, a bottom bar, safe-area padding.
  1. **Lock**: create a passcode (twice) or enter it. A wrong one says so and clears.
  2. **Pair**: "Scan the code on your desktop" (Settings → Phone there), with a field to paste
     the code as a fallback.
  3. **Library**: the desktop's videos merged with the copies on the phone. Each row: poster,
     title, length, and "On phone" or a Keep button with progress. When the desktop cannot be
     reached, only the copies show, with a line saying so. Playlist chips filter, as on the
     desktop.
  4. **Player**: full screen over everything, back button, next in the filtered list when one
     ends.
  5. **Settings**: lock after (1, 5, 15 minutes), change passcode, forget the desktop, delete
     all copies (asks first), and Lock now.
- `mobile-preview.html`: the phone screens with a fake backend, for the preview at 390×844.

## Tests

Vitest: creating a passcode needs both entries to match; a wrong passcode shows an error;
unpaired goes to Pair and a pasted code pairs; the library marks phone copies, Keep calls
`phone_keep`, unreachable shows only copies; the player opens and Back closes it; deleting
copies asks first.

## Not in this

The Rust commands, the manifest (FLAG_SECURE, no backup), the barcode plugin and lock
triggers: tasks 2 to 8 of the Android plan, after the toolchain.
