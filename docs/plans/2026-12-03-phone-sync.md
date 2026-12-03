# Piece 6: phone sync and streaming (desktop side)

A phone running Slate pairs with a profile by scanning a QR code, then lists, streams and copies
that profile's saved videos, playlists and bookmarks over the local network. No server outside
the house is involved ("no tunnel, just hardening").

Piece 5 (the Android app) is blocked until the Android toolchain is installed, so this piece
builds everything that runs on the desktop, plus the phone's side as a Rust client
(`sync::client`) that the Android app will reuse through the shared Rust core.

## Rules

- **Off by default.** The user switches phone access on in Settings → Phone. It listens only
  while that profile stays open: every lock (`browser::shutdown`) stops it.
- **Never for an ephemeral session.** Nothing there is kept, so a pairing would be lost anyway.
- **Pairing is one-time and short.** "Pair a phone" makes a random 32-byte key, shown in the
  QR code as `slate-pair:1?h=<ip:port>&k=<hex key>`. It works for one connection within
  120 seconds.
- **Paired phones get their own key.** Pairing stores a device (random 16-byte id, name,
  random 32-byte key) in the profile's encrypted database and gives the phone its id and key.
  Removing the device in Settings revokes it.
- **Everything on the wire is encrypted and authenticated.** Nothing is readable or changeable
  by someone else on the network, and nobody without a key gets past the handshake.

## Protocol

Handshake (phone → desktop): `SLS1`, a mode byte (0 pair, 1 device followed by its 16-byte id),
and a 32-byte random nonce. The desktop answers with its own 32-byte nonce. Each direction's key
is HKDF-SHA256 of the shared secret (pairing key or device key), salted with both nonces, with
info `slate/sync/phone-to-desktop` or `slate/sync/desktop-to-phone`.

Frames: a u32 length, then XChaCha20-Poly1305 with a counter nonce, so a changed, dropped,
reordered or replayed frame fails. At most 8 MiB.

Requests are JSON with an `op` tag: `hello` (required first; pairs or greets), `videos`,
`playlists`, `bookmarks`, `info` (mime, length, fragment index), `read` (a byte range, at most
4 MiB), `poster`. Replies are byte 0 + JSON (`kind` tag) or byte 1 + raw bytes.

The server: at most 4 phones at once, 2-second read timeout so a stop is noticed, a connection
idle for 120 seconds is closed. The port is remembered in profile meta `phone_port`, so a paired
phone finds the same address next time. The LAN address is the one the PC would use for the
internet (a UDP `connect` picks the route; nothing is sent).

## Pieces

1. `sync::channel` — handshake and frames. Unit tests: round trip, wrong key, tampered and
   replayed frames.
2. `sync::protocol` — requests and replies.
3. `sync::server` — `Source` trait, listener, pairing window.
4. `sync::client` — pairing text, `Client::{pair, connect, request, info, read}`.
5. `sync::devices` — the `devices` table.
6. `sync` (mod) — `AppSource` reading the open session through `with_session_of`; `Sharing`
   state; commands `sharing_status/start/stop/pair`, `devices_remove`; event `devices-changed`;
   QR as SVG (`qrcode` crate).
7. UI — Settings → Phone: switch, address, "Pair a phone", QR with countdown, paired phones with
   last seen and Remove.
8. Self-test — a real client pairs over the LAN address, lists videos, streams bytes and compares
   them with what the app's player gets, comes back with its credentials, is refused with a wrong
   key, and is shut out after a lock. An ephemeral session is refused.

## Not in this piece

- The Android app itself (piece 5).
- Finding the PC without the QR code (mDNS). The phone uses the address it paired with; the
  port stays the same, but the IP can change with the network, and then the phone must pair
  again.
- Copying from the phone to the PC.
