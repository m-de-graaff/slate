# Vault core verification — 2026-12-02

Build under test: `src-tauri/target/release/slate.exe` from commit `df3b61f`
(installer: `src-tauri/target/release/bundle/nsis/Slate_0.1.0_x64-setup.exe`, 3.90 MiB).

## Automated tests

| Suite | Result |
|---|---|
| `cargo test` unit tests | 61 passed (crypto 7, vault 13, media 9, db 3, names 1, session 5, settings 3, error 2, state 12, lockwatch 5, SQLCipher smoke 1) |
| `cargo test` integration (`tests/no_plaintext.rs`) | 1 passed |
| `pnpm test` | 15 passed (Launch 6, Home 7, App 2) |
| `pnpm build` (type check + bundle) | passed |

## Checklist

How the scripted checks were run: the release `slate.exe` was started with WebView2 remote
debugging enabled (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port`), and a script
typed into the real UI and clicked its buttons. Window state was read with Win32 calls, the
panic key was sent as a synthetic `Ctrl+Shift+F12`, and files were inspected on disk. Check 19
used a clean launch without the debugging flag.

| # | Check | Result | Evidence |
|---|---|---|---|
| 1 | First launch shows passcode field, "Ephemeral session", "Reset everything…" only | Pass | Buttons: Unlock, Ephemeral session, Reset everything…; one input; no list |
| 2 | Wrong passcode rejected; second attempt visibly slower | Pass | "Incorrect passcode." after 1078 ms, then 2026 ms |
| 3 | Ephemeral session opens Home with note; rename, passcode, delete absent | Pass | Note shown; the three sections are not in the page |
| 4 | Create `test-one`, lock, unlock: neutral name, under two seconds | Pass | Name "Research"; unlock took 106 ms |
| 5 | Second profile `test-two`; each passcode opens its own profile; no mention of the other | Pass | Two different profile ids; no list on either Home |
| 6 | Third profile with `test-one` reports "Choose a different passcode." | Pass | Exact message shown |
| 7 | Rename, lock, unlock: new name shown | Pass | "Checklist renamed" after unlock |
| 8 | Change passcode: old rejected, new opens same profile | Pass | Old rejected; new opened the same profile id with the renamed name |
| 9 | Panic key from Home hides the window; pressing again returns on the launch screen | Pass (scripted) | Window visible → hidden (session closed) → visible on launch screen. Taskbar entry not checked by eye |
| 10 | Minimise from Home, restore: launch screen | Pass | Session closed on minimise; launch screen after restore |
| 11 | Idle 1 minute locks | **Not run — manual** | Needs the machine untouched for 70 seconds |
| 12 | `Win+L`, sign back in: launch screen | **Not run — manual** | |
| 13 | Snipping Tool capture shows the window black | **Not run — manual** | Scripted part only: the window's display affinity is `WDA_EXCLUDEFROMCAPTURE` |
| 14 | Taskbar icon right-click: no recent items or jump list | **Not run — manual** | |
| 15 | Profile folders are 32 hex characters; `library.db` unreadable; `header.json` has only the five fields | Pass | Both folders 32 hex; `library.db` does not start with `SQLite format 3` and contains none of the profile names or passcodes; header keys are `kdf, nonce, salt, version, wrapped_key`; `settings.json` holds no profile data |
| 16 | Ephemeral folder appears, and is gone after closing with the window X | Pass | 1 folder while open, 0 after `WM_CLOSE`; process exited. Also removed on lock |
| 17 | Delete a profile: back on launch, folder gone, passcode rejected | Pass | All three observed |
| 18 | "Reset everything…" + `RESET`: `data\profiles` gone, passcodes rejected | Pass | Notice shown; folder removed; old passcode rejected |
| 19 | Memory idle on the launch screen | Recorded | `slate.exe` 29 MB + 6 `msedgewebview2.exe` 315 MB = 344 MB working set (169 MB private) |

## Not verified

- Checks 11, 12, 13 (Snipping Tool itself) and 14 need a person at the machine.
- Check 9 confirmed the window is hidden, not that the taskbar button disappears.
- The production key-derivation cost was not measured directly. Unlock took about 100 ms per
  profile tried, which is consistent with Argon2id at 64 MiB and 3 passes on this machine.
