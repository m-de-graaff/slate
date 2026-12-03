# Verification: phone sync and streaming (desktop side)

Plan: `docs/plans/2026-12-03-phone-sync.md`. Run on 2026-12-03, Windows 11.

## Results

- `cargo test`: 199 unit tests + 1 integration test pass (11 new in `sync`: channel round trip,
  wrong key, tampering and replay; pairing text; devices table; server end to end with a fake
  source, including one-time pairing, expiry, hello-first and refusal of unknown devices).
- `pnpm vitest run`: 99 tests pass (5 new for the Phone card). `tsc --noEmit` clean.
- App self-test (`SLATE_SELFTEST=1`, debug build): **155 PASS, 0 FAIL**. New checks:
  - phone access switches on (listened on the PC's LAN address)
  - pairing shows a QR code
  - a phone pairs with the QR code; the same code works only once
  - the phone lists the saved videos
  - the phone streams the same bytes the app plays (64 KiB compared with the player's range)
  - a paired phone comes back without a QR code; a wrong key is refused
  - the paired phone is listed with when it was last seen
  - locking switches phone access off (connection refused, server gone)
  - an ephemeral session cannot switch phone access on
- Settings → Phone checked by eye in the dev preview (switch, address, QR, countdown, devices).

## Deviations from the plan

- The download, library and phone self-checks now run in the test profile instead of an
  ephemeral session, because phone access is refused in ephemeral sessions. This also means the
  final no-plaintext scan now covers a profile that held saved videos.

## Not verified

- A real phone: there is no Android app yet (piece 5).
- Windows Firewall: listening on all interfaces may make Windows ask whether to allow Slate on
  private networks the first time phone access is switched on. The self-test connected from this
  PC to its own LAN address, which the firewall does not filter.
- Behaviour when the PC changes networks while phone access is on.
- A removed device that is connected at that moment keeps its open connection until it
  disconnects or the app locks; new connections are refused.
