# Piece 2d (local proxy): verification results

Plan: `docs/plans/2026-12-03-local-proxy.md`. Branch `local-proxy`, executed 2026-12-03 in the
same session that wrote the plan.

## Results

| Check | Result |
|---|---|
| `cargo test` unit tests | 164 passed (129 before; dnsmsg 6, resolver 8, gate 8, blocker 1, filters 1, proxy 9, settings 1, browser 1) |
| `cargo test` integration | 1 passed |
| `pnpm test` | 72 passed (68 before; NetworkSettings 4) |
| `pnpm build` | passed |
| Self-test after Task 5 (tabs through the proxy, no new checks) | 107 PASS, same as the baseline |
| Self-test after Task 6 | 116 PASS, 0 FAIL, exit 0 (`ipconfig` was readable, so the Windows-cache check ran) |
| Self-test with `SLATE_SELFTEST_ONLINE=1`, after Task 8 | 119 PASS, 0 FAIL, exit 0 |
| Window check (`pnpm tauri build --debug --no-bundle`, `SLATE_SELFTEST_UI=1`) | `PASS the app's own window loaded its interface`, exit 0 |

## The uncertain points

| Point | Outcome |
|---|---|
| 2a `ureq` paths | Compiled unchanged |
| 3a real lists against `blocks_host` | Passed unchanged |
| 5a pages do not load | Did not happen: all 107 existing checks passed on the first run through the proxy |
| 5b `<-loopback>` | Honoured: "the first page came through the proxy" passes, and the loopback WebSocket checks only pass if loopback traffic reaches the proxy |
| 5c plain-HTTP warning | Still raised: a refused tunnel counts as a failed secure load |
| 6a WebSocket to an unlisted host | Connected on the first run |
| 8a the four extra switches | No check changed. Engine-service refusals in one run fell from 12 to 1 |
| 8b the app's own window | Loads its interface with the dead proxy set |

## What the engine contacted on its own

- After Task 6 (before the switches): `config.edge.skype.com`, refused; 12 engine-service
  refusals in the run.
- After Task 8, online run: 1 engine-service refusal. The only unvouched host in the last
  session was `example.com` (allowed; a preconnect for the page being opened).
- No host was added to `ENGINE_HOSTS`: nothing new was observed. The log is cleared on every
  lock, so each run shows only its last session.

## Deviations

1. Tasks 1 to 4 were copied from the scratch crate that had already run them; the "write the
   stub and see the tests fail" steps were not repeated, and `cargo test` ran once after Task 4
   (162) rather than after each task.
2. The "see it fail" mutation runs of Task 6 and Task 8 were skipped.
3. Tasks 7 and 8 were applied together and tested together.
4. The self-test ran once per stage, not three times in a row.

## Not verified

- Memory and thread measurements (plan Task 9).
- "Release build ignores `SLATE_SELFTEST`" was not re-run for this piece.
- Anything with a real profile; WebSocket-heavy real sites; video sites under the
  32-connection limit; the "Windows" lookup choice on a real network; `network_set_dns` end to
  end; the settings view by eye.

## Known gaps

- The network still sees which sites are visited (the TLS handshake names them). Only the
  lookups are hidden.
- WebSocket blocking is by host, not by address, and a socket to a listed host passes for a
  minute after any allowed request to that host.
- While a tab shows a site with blocking switched off, the proxy refuses no listed host for
  any tab.
- The engine no longer updates its components (certificate-revocation sets, the DRM module).
- Chromium opens at most 32 connections at a time through the proxy.
- Any program on this PC can use the proxy while the app runs.
- Quad9 and Mullvad cannot be offered without an HTTP/2 client.
- Unchanged: other sites get the origin as referrer; no cosmetic filtering; the search engine
  is fixed.
