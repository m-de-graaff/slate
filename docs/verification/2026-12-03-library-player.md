# Piece 4 (library and player): verification results

Plan: `docs/plans/2026-12-03-library-player.md`. Branch `capture`, executed 2026-12-03 in the
session that wrote the plan.

## Results

| Check | Result |
|---|---|
| `cargo test` unit tests | 188 passed (184 before; serve 3, playlists 1) |
| `pnpm test` | 94 passed (81 before; Library 7, Player 6) |
| `pnpm build` | passed |
| Self-test (built debug app, real interface) | 143 PASS, 0 FAIL, exit 0 (137 before; 6 new) |
| Window check (`SLATE_SELFTEST_UI=1`) | PASS |
| Library grid, playlist view, player with queue | Looked at in the preview page |

## What the new self-test checks prove

- The `media` scheme answers a requested range with 206 and the right `Content-Range`, the
  bytes start with `ftyp`; the poster is a JPEG; a range past the end gets 416; an unknown row
  gets 404; after locking, the same request gets 404.
- In the app's own window, with the real CSP, a `<video>` pointed at a saved video reports its
  length (8 s), seeks to 5.0 s and has a picture there (`readyState` 4). The video was never
  written to disk unencrypted (piece 3's check).

## Changes from the plan

None in substance. The playlists' order of display is by name, case ignored.

## Not verified

- Playback by hand in the real app (the preview has no media server; the self-test plays and
  seeks in the window but nobody watched it).
- Long videos and large files (4 MiB answers were only exercised on an 0.75 MB video).
- That the idle lock waits while the app's player plays (the flag is wired into the lock
  watcher; no run waited for the idle time).
- Posters in the grid in the real app.

## Known gaps

- Each range is decrypted afresh; there is no cache, so seeking re-reads chunks.
- WebView2 may keep decoded media in memory and in its own media cache for the window; the app
  window's profile folder is not cleared on lock. (Its cache for a `no-store` custom scheme is
  expected to be empty; not inspected.)
- No sorting other than newest first; no tags.
