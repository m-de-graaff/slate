# Slate Piece 1: Vault Core — Implementation Plan

> **To execute:** use the `executing-plans` skill. Steps use `- [ ]` for tracking.

**Goal:** A Windows desktop app that opens to a passcode field, unlocks one of any number of
encrypted profiles (or a throwaway ephemeral session), and locks itself on a panic key, idle,
minimise, or Windows lock, leaving nothing readable on disk.

**Architecture:** Tauri 2. All security logic is Rust in `src-tauri/src`, split into small
modules (`crypto`, `vault`, `media`, `db`, `session`, `state`, `lockwatch`) that are unit-tested
without Tauri. A thin `commands` layer exposes them to a React/TypeScript UI that holds no
secrets and stores nothing. Later pieces (browser, downloads, library) get a database handle and
a media store through `AppState::with_session`, which fails with `Locked` when no profile is open.

**Tech stack:** Rust 1.98 (`x86_64-pc-windows-msvc`), Tauri 2, `rusqlite` 0.32 with bundled
SQLCipher, `argon2` 0.5, `chacha20poly1305` 0.10, `hkdf` 0.12, `windows` 0.61, Node 24, pnpm 11,
React, Vite, Vitest, React Testing Library. WebView2 158 is already installed.

## Design summary (approved)

- Launch screen: passcode field plus "Ephemeral session". No profile list, ever. The passcode
  selects the profile by being the only one that decrypts it.
- First launch has no profiles. Profiles are created from inside a session. Unlimited profiles,
  each with its own unique passcode and a generated neutral name (renameable).
- Ephemeral session: random key held only in RAM. Its folder is deleted on lock, on exit, and
  again at next launch as a safety net.
- Key chain: passcode → Argon2id → KEK → unwraps a random 32-byte master key → HKDF subkeys for
  the database (`slate/db/v1`) and media (`slate/media/v1`). Changing the passcode re-wraps the
  master key only.
- On disk: `%LOCALAPPDATA%\app.slate.desktop\data\profiles\<32 hex>\` holding `header.json`,
  `library.db` (SQLCipher) and `media\<32 hex>` (64 KiB chunks, XChaCha20-Poly1305).
- Locking: panic hotkey (lock + hide window; press again to show), idle timeout, minimise,
  Windows session lock, resume from sleep. Each is a setting in an unencrypted `settings.json`.
- No passcode recovery. "Reset everything" wipes all profiles without a passcode.

## Global Constraints

- Platform target for this piece: Windows 11 x64 only.
- Product name `Slate`, identifier `app.slate.desktop`, window title `Slate`. No other
  user-visible name, anywhere.
- Never write plaintext user data to disk: no profile names, titles, URLs or media outside the
  SQLCipher database and the chunk-encrypted media store. No temp files of decrypted content.
- Never log a passcode, a key, or a profile name. No `println!`/`dbg!` of those values.
- The UI must not use `localStorage`, `sessionStorage`, `IndexedDB` or cookies.
- Passcodes cross the IPC boundary only as command arguments and are never stored in React
  state after the request settles.
- Minimum passcode length: 4 characters. Profile name length: 1–40 characters after trimming.
- Argon2id production parameters: 65536 KiB memory, 3 iterations, 1 lane. Tests use
  `KdfParams::TEST` (8 KiB, 1, 1) and must never use production parameters.
- Git: never add a `Co-Authored-By:` trailer to any commit message.
- All commands below are PowerShell, run from `D:\dev\vault` unless stated.

## File map

| File | Responsibility |
|---|---|
| `src-tauri/src/crypto.rs` | KDF, key wrap, subkeys, chunk seal/open. No I/O. |
| `src-tauri/src/vault.rs` | Profile folders on disk: create, unlock, re-passcode, delete, ephemeral, reset. |
| `src-tauri/src/media.rs` | Chunk-encrypted blob store with random-access reads. |
| `src-tauri/src/db.rs` | Open a SQLCipher database; `meta` key/value helpers. |
| `src-tauri/src/names.rs` | Neutral profile name generator. |
| `src-tauri/src/session.rs` | An unlocked profile: database + media store + profile name. |
| `src-tauri/src/settings.rs` | Unencrypted global settings: load, save, defaults. |
| `src-tauri/src/error.rs` | `AppError`, serialised to the UI as a short code string. |
| `src-tauri/src/state.rs` | `AppState`: the one current session, lock/unlock, settings. |
| `src-tauri/src/lockwatch.rs` | Lock decision logic, OS probes, panic toggle, watcher thread. |
| `src-tauri/src/commands.rs` | Tauri commands. Thin wrappers only. |
| `src-tauri/src/lib.rs` | Module list and `run()`: plugin, setup, window events. |
| `src-tauri/tests/no_plaintext.rs` | Integration test: nothing readable on disk after lock. |
| `src/api.ts` | Typed `invoke` wrappers and error messages. |
| `src/App.tsx` | Routes between Launch and Home; listens for `session-locked`. |
| `src/screens/Launch.tsx` | Passcode field, ephemeral button, reset. |
| `src/screens/Home.tsx` | Profile management and settings (placeholder home until piece 2). |

---

### Task 1: Scaffold, toolchain, and proof that SQLCipher builds

The riskiest dependency is bundled SQLCipher, which compiles OpenSSL from source and needs Perl
and NASM on Windows. This task proves it first.

**Files:**
- Create: `.gitignore`, `package.json`, `tsconfig.json`, `vite.config.ts`, `index.html`
- Create: `src/main.tsx`, `src/App.tsx`, `src/styles.css`, `src/test-setup.ts`, `src/App.test.tsx`
- Create: `src-tauri/Cargo.toml`, `src-tauri/build.rs`, `src-tauri/tauri.conf.json`
- Create: `src-tauri/capabilities/default.json`, `src-tauri/src/main.rs`, `src-tauri/src/lib.rs`
- Test: `src-tauri/src/lib.rs` (inline), `src/App.test.tsx`

**Interfaces:**
- Produces: crate `slate` with library `slate_lib` exposing `pub fn run()`; `pnpm test`,
  `pnpm tauri dev`, and `cargo test --manifest-path src-tauri/Cargo.toml` all work.

- [ ] **Step 1: Install build prerequisites**

```powershell
winget install --id StrawberryPerl.StrawberryPerl -e
```

```powershell
winget install --id NASM.NASM -e
```

Open a new terminal afterwards so `PATH` updates. Verify:

```powershell
perl -v; nasm -v
```

Expect: both print a version. If `nasm` is not found, add `C:\Program Files\NASM` to `PATH`.

- [ ] **Step 2: Initialise git and the frontend project**

```powershell
git init -b main
```

Create `.gitignore`:

```gitignore
node_modules/
dist/
src-tauri/target/
src-tauri/gen/
app-icon.png
*.log
```

Create `package.json`:

```json
{
  "name": "slate",
  "private": true,
  "version": "0.1.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc --noEmit && vite build",
    "test": "vitest run",
    "tauri": "tauri"
  }
}
```

Install dependencies (latest versions; the lockfile pins them):

```powershell
pnpm add react react-dom @tauri-apps/api
```

```powershell
pnpm add -D typescript vite @vitejs/plugin-react @tauri-apps/cli vitest jsdom @testing-library/react @testing-library/user-event @testing-library/jest-dom @types/react @types/react-dom
```

If pnpm reports ignored build scripts, run `pnpm approve-builds` and approve `esbuild` only.

- [ ] **Step 3: Frontend config and a placeholder app**

Create `tsconfig.json`:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "lib": ["ES2022", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "strict": true,
    "noUnusedLocals": true,
    "noUnusedParameters": true,
    "skipLibCheck": true,
    "isolatedModules": true,
    "noEmit": true,
    "types": ["vitest/globals", "@testing-library/jest-dom"]
  },
  "include": ["src", "vite.config.ts"]
}
```

Create `vite.config.ts`:

```ts
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: "./src/test-setup.ts",
  },
});
```

Create `index.html`:

```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <title>Slate</title>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
```

Create `src/test-setup.ts`:

```ts
import "@testing-library/jest-dom/vitest";
```

Create `src/styles.css`:

```css
:root {
  color-scheme: dark;
  font-family: "Segoe UI", system-ui, sans-serif;
  font-size: 15px;
  background: #16181d;
  color: #e6e8ec;
}
body { margin: 0; }
main { max-width: 420px; margin: 0 auto; padding: 48px 24px; }
h1 { font-size: 20px; font-weight: 600; margin: 0 0 24px; }
h2 { font-size: 15px; font-weight: 600; margin: 32px 0 12px; }
label { display: block; margin: 12px 0 4px; color: #a8aebb; }
input[type="password"], input[type="text"], input[type="number"] {
  width: 100%; box-sizing: border-box; padding: 9px 10px; border-radius: 6px;
  border: 1px solid #343944; background: #1e2128; color: inherit; font: inherit;
}
input:focus-visible, button:focus-visible { outline: 2px solid #7aa2f7; outline-offset: 2px; }
button {
  margin-top: 12px; padding: 9px 14px; border-radius: 6px; border: 1px solid #343944;
  background: #262a33; color: inherit; font: inherit; cursor: pointer;
}
button.primary { background: #3b5bdb; border-color: #3b5bdb; }
button.danger { color: #ff8787; }
button:disabled { opacity: 0.5; cursor: default; }
.row { display: flex; gap: 8px; }
.error { color: #ff8787; margin-top: 12px; min-height: 1.4em; }
.note { color: #a8aebb; margin-top: 12px; }
.check { display: flex; align-items: center; gap: 8px; margin: 12px 0 0; color: inherit; }
```

Create `src/App.tsx`:

```tsx
export default function App() {
  return (
    <main>
      <h1>Slate</h1>
    </main>
  );
}
```

Create `src/main.tsx`:

```tsx
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
```

Create `src/App.test.tsx`:

```tsx
import { render, screen } from "@testing-library/react";
import App from "./App";

test("renders the neutral app name", () => {
  render(<App />);
  expect(screen.getByRole("heading", { name: "Slate" })).toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: 1 passed.

- [ ] **Step 4: Rust crate and Tauri config**

Create `src-tauri/Cargo.toml`:

```toml
[package]
name = "slate"
version = "0.1.0"
edition = "2021"

[lib]
name = "slate_lib"
crate-type = ["staticlib", "cdylib", "rlib"]

[build-dependencies]
tauri-build = { version = "2", features = [] }

[dependencies]
tauri = { version = "2", features = [] }
tauri-plugin-global-shortcut = "2"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "2"
argon2 = "0.5"
chacha20poly1305 = "0.10"
hkdf = "0.12"
sha2 = "0.10"
rand = "0.8"
zeroize = "1"
hex = "0.4"
rusqlite = { version = "0.32", features = ["bundled-sqlcipher-vendored-openssl"] }

[target.'cfg(windows)'.dependencies]
windows = { version = "0.61", features = [
  "Win32_Foundation",
  "Win32_System_RemoteDesktop",
  "Win32_System_SystemInformation",
  "Win32_UI_Input_KeyboardAndMouse",
] }

[dev-dependencies]
tempfile = "3"

# Argon2 and SQLCipher are unusably slow unoptimised; optimise dependencies in dev builds.
[profile.dev.package."*"]
opt-level = 3
```

Create `src-tauri/build.rs`:

```rust
fn main() {
    tauri_build::build()
}
```

Create `src-tauri/tauri.conf.json`:

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "Slate",
  "version": "0.1.0",
  "identifier": "app.slate.desktop",
  "build": {
    "beforeDevCommand": "pnpm dev",
    "devUrl": "http://localhost:1420",
    "beforeBuildCommand": "pnpm build",
    "frontendDist": "../dist"
  },
  "app": {
    "windows": [
      {
        "label": "main",
        "title": "Slate",
        "width": 1100,
        "height": 720,
        "contentProtected": true
      }
    ],
    "security": {
      "csp": "default-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self' ipc: http://ipc.localhost ws://localhost:1420"
    }
  },
  "bundle": {
    "active": true,
    "targets": ["nsis"],
    "icon": [
      "icons/32x32.png",
      "icons/128x128.png",
      "icons/128x128@2x.png",
      "icons/icon.ico"
    ]
  }
}
```

Create `src-tauri/capabilities/default.json`:

```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Main window",
  "windows": ["main"],
  "permissions": ["core:default"]
}
```

Create `src-tauri/src/main.rs`:

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    slate_lib::run()
}
```

- [ ] **Step 5: Write the failing SQLCipher smoke test**

Create `src-tauri/src/lib.rs`:

```rust
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Slate");
}

#[cfg(test)]
mod tests {
    #[test]
    fn sqlcipher_is_linked() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let version: String = conn
            .query_row("PRAGMA cipher_version", [], |row| row.get(0))
            .unwrap();
        assert!(!version.is_empty());
        assert_eq!(version, "definitely-not-a-version");
    }
}
```

The last assertion is deliberately wrong so the test is seen failing for the right reason.

- [ ] **Step 6: Generate a neutral icon**

```powershell
Add-Type -AssemblyName System.Drawing; $b = New-Object System.Drawing.Bitmap 1024,1024; $g = [System.Drawing.Graphics]::FromImage($b); $g.Clear([System.Drawing.Color]::FromArgb(255,71,85,105)); $g.FillRectangle((New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb(255,226,232,240))),256,256,512,512); $b.Save("$PWD\app-icon.png",[System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $b.Dispose()
```

```powershell
pnpm tauri icon app-icon.png
```

Expect: `src-tauri/icons/` now contains `icon.ico`, `32x32.png`, `128x128.png`, `128x128@2x.png`.

- [ ] **Step 7: Run the test, confirm it fails on the wrong assertion only**

Run: `cargo test --manifest-path src-tauri/Cargo.toml sqlcipher_is_linked`
Expect: first build takes several minutes (OpenSSL compiles). Then FAIL with
`left: "4.x.y community"`, `right: "definitely-not-a-version"`.

**If the build itself fails in `openssl-sys` or `libsqlite3-sys`: stop and report to the user.**
Do not swap the database approach on your own. The fallback (plain SQLite held in memory and
saved as one encrypted snapshot) changes the design and needs a yes.

- [ ] **Step 8: Remove the wrong assertion, confirm it passes**

Delete the line `assert_eq!(version, "definitely-not-a-version");` from `src-tauri/src/lib.rs`.

Run: `cargo test --manifest-path src-tauri/Cargo.toml sqlcipher_is_linked`
Expect: 1 passed.

- [ ] **Step 9: Confirm the window opens**

Run: `pnpm tauri dev`
Expect: a window titled "Slate" showing the heading "Slate". Close it.

- [ ] **Step 10: Commit**

```powershell
git add -A; git commit -m "Scaffold Tauri app with SQLCipher build verified"
```

---

### Task 2: `crypto` — key derivation, wrapping, subkeys, chunk encryption

**Files:**
- Create: `src-tauri/src/crypto.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod crypto;` as the first line)
- Test: inline `#[cfg(test)]` in `src-tauri/src/crypto.rs`

**Interfaces:**
- Consumes: nothing.
- Produces:
  - `pub const KEY_LEN: usize = 32; SALT_LEN = 16; NONCE_LEN = 24; PREFIX_LEN = 16; TAG_LEN = 16`
  - `pub type Key = zeroize::Zeroizing<[u8; KEY_LEN]>`
  - `pub enum CryptoError { Decrypt, Kdf }`
  - `pub struct KdfParams { pub m_cost_kib: u32, pub t_cost: u32, pub p_cost: u32 }` with
    `KdfParams::PRODUCTION` and `KdfParams::TEST`; derives `Clone, Copy, Debug, PartialEq,
    Serialize, Deserialize`
  - `pub struct WrappedKey { pub nonce: [u8; NONCE_LEN], pub ciphertext: Vec<u8> }`
  - `pub fn random_bytes<const N: usize>() -> [u8; N]`
  - `pub fn random_key() -> Key`
  - `pub fn derive_kek(passcode: &str, salt: &[u8; SALT_LEN], params: KdfParams) -> Result<Key, CryptoError>`
  - `pub fn wrap_key(kek: &Key, master: &Key) -> WrappedKey`
  - `pub fn unwrap_key(kek: &Key, wrapped: &WrappedKey) -> Result<Key, CryptoError>`
  - `pub fn subkey(master: &Key, info: &str) -> Key`
  - `pub fn seal_chunk(key: &Key, prefix: &[u8; PREFIX_LEN], index: u32, last: bool, plaintext: &[u8]) -> Vec<u8>`
  - `pub fn open_chunk(key: &Key, prefix: &[u8; PREFIX_LEN], index: u32, last: bool, sealed: &[u8]) -> Result<Vec<u8>, CryptoError>`

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/src/crypto.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kek_is_deterministic_and_salted() {
        let a = derive_kek("1234", &[1u8; SALT_LEN], KdfParams::TEST).unwrap();
        let b = derive_kek("1234", &[1u8; SALT_LEN], KdfParams::TEST).unwrap();
        let c = derive_kek("1234", &[2u8; SALT_LEN], KdfParams::TEST).unwrap();
        let d = derive_kek("1235", &[1u8; SALT_LEN], KdfParams::TEST).unwrap();
        assert_eq!(*a, *b);
        assert_ne!(*a, *c);
        assert_ne!(*a, *d);
    }

    #[test]
    fn wrap_then_unwrap_returns_the_master_key() {
        let kek = random_key();
        let master = random_key();
        let wrapped = wrap_key(&kek, &master);
        assert_eq!(*unwrap_key(&kek, &wrapped).unwrap(), *master);
    }

    #[test]
    fn unwrap_with_wrong_kek_fails() {
        let wrapped = wrap_key(&random_key(), &random_key());
        assert_eq!(unwrap_key(&random_key(), &wrapped).unwrap_err(), CryptoError::Decrypt);
    }

    #[test]
    fn unwrap_of_tampered_ciphertext_fails() {
        let kek = random_key();
        let mut wrapped = wrap_key(&kek, &random_key());
        wrapped.ciphertext[0] ^= 1;
        assert_eq!(unwrap_key(&kek, &wrapped).unwrap_err(), CryptoError::Decrypt);
    }

    #[test]
    fn subkeys_differ_by_info_and_are_stable() {
        let master = random_key();
        assert_eq!(*subkey(&master, "slate/db/v1"), *subkey(&master, "slate/db/v1"));
        assert_ne!(*subkey(&master, "slate/db/v1"), *subkey(&master, "slate/media/v1"));
        assert_ne!(*subkey(&master, "slate/db/v1"), *master);
    }

    #[test]
    fn chunk_round_trip() {
        let key = random_key();
        let prefix = [7u8; PREFIX_LEN];
        let sealed = seal_chunk(&key, &prefix, 3, false, b"hello");
        assert_eq!(sealed.len(), 5 + TAG_LEN);
        assert_eq!(open_chunk(&key, &prefix, 3, false, &sealed).unwrap(), b"hello");
    }

    #[test]
    fn chunk_is_bound_to_its_index_and_last_flag() {
        let key = random_key();
        let prefix = [7u8; PREFIX_LEN];
        let sealed = seal_chunk(&key, &prefix, 3, false, b"hello");
        assert_eq!(open_chunk(&key, &prefix, 4, false, &sealed).unwrap_err(), CryptoError::Decrypt);
        assert_eq!(open_chunk(&key, &prefix, 3, true, &sealed).unwrap_err(), CryptoError::Decrypt);
        assert_eq!(
            open_chunk(&key, &[8u8; PREFIX_LEN], 3, false, &sealed).unwrap_err(),
            CryptoError::Decrypt
        );
    }
}
```

Add `pub mod crypto;` as the first line of `src-tauri/src/lib.rs`.

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml crypto::`
Expect: compile errors, "cannot find function `derive_kek`".

- [ ] **Step 3: Implement**

Insert above the `tests` module in `src-tauri/src/crypto.rs`:

```rust
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

pub const KEY_LEN: usize = 32;
pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 24;
pub const PREFIX_LEN: usize = 16;
pub const TAG_LEN: usize = 16;

pub type Key = Zeroizing<[u8; KEY_LEN]>;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CryptoError {
    #[error("decryption failed")]
    Decrypt,
    #[error("key derivation failed")]
    Kdf,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    pub const PRODUCTION: Self = Self { m_cost_kib: 65536, t_cost: 3, p_cost: 1 };
    pub const TEST: Self = Self { m_cost_kib: 8, t_cost: 1, p_cost: 1 };
}

pub struct WrappedKey {
    pub nonce: [u8; NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn random_key() -> Key {
    Zeroizing::new(random_bytes::<KEY_LEN>())
}

pub fn derive_kek(
    passcode: &str,
    salt: &[u8; SALT_LEN],
    params: KdfParams,
) -> Result<Key, CryptoError> {
    let params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(KEY_LEN))
        .map_err(|_| CryptoError::Kdf)?;
    let mut out: Key = Zeroizing::new([0u8; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passcode.as_bytes(), salt, &mut out[..])
        .map_err(|_| CryptoError::Kdf)?;
    Ok(out)
}

fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new_from_slice(&key[..]).expect("key is 32 bytes")
}

pub fn wrap_key(kek: &Key, master: &Key) -> WrappedKey {
    let nonce = random_bytes::<NONCE_LEN>();
    let ciphertext = cipher(kek)
        .encrypt(XNonce::from_slice(&nonce), &master[..])
        .expect("encryption cannot fail for in-memory buffers");
    WrappedKey { nonce, ciphertext }
}

pub fn unwrap_key(kek: &Key, wrapped: &WrappedKey) -> Result<Key, CryptoError> {
    let plain = Zeroizing::new(
        cipher(kek)
            .decrypt(XNonce::from_slice(&wrapped.nonce), wrapped.ciphertext.as_slice())
            .map_err(|_| CryptoError::Decrypt)?,
    );
    if plain.len() != KEY_LEN {
        return Err(CryptoError::Decrypt);
    }
    let mut key: Key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&plain);
    Ok(key)
}

pub fn subkey(master: &Key, info: &str) -> Key {
    let mut out: Key = Zeroizing::new([0u8; KEY_LEN]);
    Hkdf::<Sha256>::new(None, &master[..])
        .expand(info.as_bytes(), &mut out[..])
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// Nonce = 16-byte per-file prefix, 4-byte big-endian chunk index, 1 byte last-flag, 3 zero bytes.
/// Binding index and last-flag into the nonce makes reordered or truncated files fail to open.
fn chunk_nonce(prefix: &[u8; PREFIX_LEN], index: u32, last: bool) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[..PREFIX_LEN].copy_from_slice(prefix);
    nonce[PREFIX_LEN..PREFIX_LEN + 4].copy_from_slice(&index.to_be_bytes());
    nonce[PREFIX_LEN + 4] = last as u8;
    nonce
}

pub fn seal_chunk(
    key: &Key,
    prefix: &[u8; PREFIX_LEN],
    index: u32,
    last: bool,
    plaintext: &[u8],
) -> Vec<u8> {
    cipher(key)
        .encrypt(XNonce::from_slice(&chunk_nonce(prefix, index, last)), plaintext)
        .expect("encryption cannot fail for in-memory buffers")
}

pub fn open_chunk(
    key: &Key,
    prefix: &[u8; PREFIX_LEN],
    index: u32,
    last: bool,
    sealed: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    cipher(key)
        .decrypt(XNonce::from_slice(&chunk_nonce(prefix, index, last)), sealed)
        .map_err(|_| CryptoError::Decrypt)
}
```

- [ ] **Step 4: Run, confirm it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml crypto::`
Expect: 7 passed.

- [ ] **Step 5: Commit**

```powershell
git add -A; git commit -m "Add crypto module: Argon2id KEK, key wrap, HKDF subkeys, chunk AEAD"
```

---

### Task 3: `vault` — profile folders on disk

**Files:**
- Create: `src-tauri/src/vault.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod vault;` after `pub mod crypto;`)
- Test: inline `#[cfg(test)]` in `src-tauri/src/vault.rs`

**Interfaces:**
- Consumes from `crypto`: `Key`, `KdfParams`, `WrappedKey`, `CryptoError`, `SALT_LEN`,
  `NONCE_LEN`, `random_bytes`, `random_key`, `derive_kek`, `wrap_key`, `unwrap_key`.
- Produces:
  - `pub const MIN_PASSCODE_LEN: usize = 4`
  - `pub enum VaultError { WrongPasscode, PasscodeInUse, PasscodeTooShort, Io(io::Error), Crypto(CryptoError) }`
  - `pub struct Unlocked { pub id: String, pub dir: PathBuf, pub master: Key, pub ephemeral: bool }`
  - `pub struct Vault` with:
    - `pub fn new(root: PathBuf, kdf: KdfParams) -> Self`
    - `pub fn create_profile(&self, passcode: &str) -> Result<Unlocked, VaultError>`
    - `pub fn unlock(&self, passcode: &str) -> Result<Unlocked, VaultError>`
    - `pub fn verify(&self, id: &str, passcode: &str) -> bool`
    - `pub fn change_passcode(&self, id: &str, old: &str, new: &str) -> Result<(), VaultError>`
    - `pub fn delete_profile(&self, id: &str, passcode: &str) -> Result<(), VaultError>`
    - `pub fn start_ephemeral(&self) -> Result<Unlocked, VaultError>`
    - `pub fn end_ephemeral(&self, id: &str)`
    - `pub fn purge_ephemeral(&self) -> io::Result<()>`
    - `pub fn reset_everything(&self) -> io::Result<()>`
- On-disk layout: `<root>/profiles/<32 hex id>/header.json`, `<root>/ephemeral/<32 hex id>/`.

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/src/vault.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::KdfParams;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::new(dir.path().to_path_buf(), KdfParams::TEST);
        (dir, vault)
    }

    #[test]
    fn unlock_with_no_profiles_is_wrong_passcode() {
        let (_d, v) = vault();
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
    }

    #[test]
    fn created_profile_unlocks_with_its_passcode_to_the_same_key() {
        let (_d, v) = vault();
        let created = v.create_profile("1234").unwrap();
        let opened = v.unlock("1234").unwrap();
        assert_eq!(created.id, opened.id);
        assert_eq!(*created.master, *opened.master);
        assert!(!opened.ephemeral);
        assert!(opened.dir.join("header.json").is_file());
    }

    #[test]
    fn wrong_passcode_is_rejected() {
        let (_d, v) = vault();
        v.create_profile("1234").unwrap();
        assert!(matches!(v.unlock("9999"), Err(VaultError::WrongPasscode)));
    }

    #[test]
    fn short_passcode_is_rejected() {
        let (_d, v) = vault();
        assert!(matches!(v.create_profile("123"), Err(VaultError::PasscodeTooShort)));
    }

    #[test]
    fn passcodes_must_be_unique_and_select_their_own_profile() {
        let (_d, v) = vault();
        let a = v.create_profile("aaaa").unwrap();
        let b = v.create_profile("bbbb").unwrap();
        assert!(matches!(v.create_profile("aaaa"), Err(VaultError::PasscodeInUse)));
        assert_ne!(a.id, b.id);
        assert_eq!(v.unlock("aaaa").unwrap().id, a.id);
        assert_eq!(v.unlock("bbbb").unwrap().id, b.id);
    }

    #[test]
    fn profile_folder_names_are_32_hex_characters() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        assert_eq!(p.id.len(), 32);
        assert!(p.id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(p.dir.file_name().unwrap().to_str().unwrap(), p.id);
    }

    #[test]
    fn change_passcode_keeps_the_master_key() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        v.change_passcode(&p.id, "1234", "5678").unwrap();
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
        assert_eq!(*v.unlock("5678").unwrap().master, *p.master);
    }

    #[test]
    fn change_passcode_checks_old_and_uniqueness_and_length() {
        let (_d, v) = vault();
        let a = v.create_profile("aaaa").unwrap();
        v.create_profile("bbbb").unwrap();
        assert!(matches!(v.change_passcode(&a.id, "zzzz", "cccc"), Err(VaultError::WrongPasscode)));
        assert!(matches!(v.change_passcode(&a.id, "aaaa", "bbbb"), Err(VaultError::PasscodeInUse)));
        assert!(matches!(v.change_passcode(&a.id, "aaaa", "cc"), Err(VaultError::PasscodeTooShort)));
        assert_eq!(v.unlock("aaaa").unwrap().id, a.id);
    }

    #[test]
    fn verify_reports_whether_the_passcode_opens_that_profile() {
        let (_d, v) = vault();
        let a = v.create_profile("aaaa").unwrap();
        let b = v.create_profile("bbbb").unwrap();
        assert!(v.verify(&a.id, "aaaa"));
        assert!(!v.verify(&a.id, "bbbb"));
        assert!(!v.verify(&b.id, "aaaa"));
        assert!(!v.verify("../../etc", "aaaa"));
    }

    #[test]
    fn delete_needs_the_passcode_and_removes_the_folder() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        assert!(matches!(v.delete_profile(&p.id, "9999"), Err(VaultError::WrongPasscode)));
        assert!(p.dir.exists());
        v.delete_profile(&p.id, "1234").unwrap();
        assert!(!p.dir.exists());
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
    }

    #[test]
    fn ephemeral_sessions_live_apart_and_are_removed() {
        let (d, v) = vault();
        let e = v.start_ephemeral().unwrap();
        assert!(e.ephemeral);
        assert!(e.dir.starts_with(d.path().join("ephemeral")));
        assert!(!e.dir.join("header.json").exists());
        v.end_ephemeral(&e.id);
        assert!(!e.dir.exists());
    }

    #[test]
    fn purge_ephemeral_leaves_profiles_alone() {
        let (d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        let e = v.start_ephemeral().unwrap();
        v.purge_ephemeral().unwrap();
        assert!(!e.dir.exists());
        assert!(!d.path().join("ephemeral").exists());
        assert!(p.dir.exists());
    }

    #[test]
    fn reset_everything_removes_all_profiles() {
        let (_d, v) = vault();
        let p = v.create_profile("1234").unwrap();
        let e = v.start_ephemeral().unwrap();
        v.reset_everything().unwrap();
        assert!(!p.dir.exists());
        assert!(!e.dir.exists());
        assert!(matches!(v.unlock("1234"), Err(VaultError::WrongPasscode)));
    }
}
```

Add `pub mod vault;` to `src-tauri/src/lib.rs` after `pub mod crypto;`.

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml vault::`
Expect: compile errors, "cannot find type `Vault`".

- [ ] **Step 3: Implement**

Insert above the `tests` module in `src-tauri/src/vault.rs`:

```rust
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::crypto::{self, CryptoError, KdfParams, Key, WrappedKey, NONCE_LEN, SALT_LEN};

pub const MIN_PASSCODE_LEN: usize = 4;
const HEADER_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("wrong passcode")]
    WrongPasscode,
    #[error("passcode already in use")]
    PasscodeInUse,
    #[error("passcode too short")]
    PasscodeTooShort,
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
}

/// Stored unencrypted. Contains nothing that identifies the profile or its contents.
#[derive(Serialize, Deserialize)]
struct HeaderFile {
    version: u32,
    salt: String,
    kdf: KdfParams,
    nonce: String,
    wrapped_key: String,
}

pub struct Unlocked {
    pub id: String,
    pub dir: PathBuf,
    pub master: Key,
    pub ephemeral: bool,
}

pub struct Vault {
    root: PathBuf,
    kdf: KdfParams,
}

fn new_id() -> String {
    hex::encode(crypto::random_bytes::<16>())
}

fn is_valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn check_length(passcode: &str) -> Result<(), VaultError> {
    if passcode.chars().count() < MIN_PASSCODE_LEN {
        return Err(VaultError::PasscodeTooShort);
    }
    Ok(())
}

fn remove_dir_if_exists(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl Vault {
    pub fn new(root: PathBuf, kdf: KdfParams) -> Self {
        Self { root, kdf }
    }

    fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }

    fn ephemeral_dir(&self) -> PathBuf {
        self.root.join("ephemeral")
    }

    fn profile_ids(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(self.profiles_dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str() {
                if is_valid_id(name) && entry.path().is_dir() {
                    ids.push(name.to_string());
                }
            }
        }
        Ok(ids)
    }

    /// Returns the master key if `passcode` opens profile `id`. Any failure, including a
    /// missing or damaged header, is treated as "does not match".
    fn try_open(&self, id: &str, passcode: &str) -> Option<Key> {
        if !is_valid_id(id) {
            return None;
        }
        let text = fs::read_to_string(self.profiles_dir().join(id).join("header.json")).ok()?;
        let header: HeaderFile = serde_json::from_str(&text).ok()?;
        if header.version != HEADER_VERSION {
            return None;
        }
        let salt: [u8; SALT_LEN] = hex::decode(&header.salt).ok()?.try_into().ok()?;
        let nonce: [u8; NONCE_LEN] = hex::decode(&header.nonce).ok()?.try_into().ok()?;
        let ciphertext = hex::decode(&header.wrapped_key).ok()?;
        let kek = crypto::derive_kek(passcode, &salt, header.kdf).ok()?;
        crypto::unwrap_key(&kek, &WrappedKey { nonce, ciphertext }).ok()
    }

    fn write_header(&self, dir: &Path, passcode: &str, master: &Key) -> Result<(), VaultError> {
        let salt = crypto::random_bytes::<SALT_LEN>();
        let kek = crypto::derive_kek(passcode, &salt, self.kdf)?;
        let wrapped = crypto::wrap_key(&kek, master);
        let header = HeaderFile {
            version: HEADER_VERSION,
            salt: hex::encode(salt),
            kdf: self.kdf,
            nonce: hex::encode(wrapped.nonce),
            wrapped_key: hex::encode(&wrapped.ciphertext),
        };
        let json = serde_json::to_string(&header).map_err(io::Error::other)?;
        let tmp = dir.join("header.json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, dir.join("header.json"))?;
        Ok(())
    }

    pub fn unlock(&self, passcode: &str) -> Result<Unlocked, VaultError> {
        for id in self.profile_ids()? {
            if let Some(master) = self.try_open(&id, passcode) {
                let dir = self.profiles_dir().join(&id);
                return Ok(Unlocked { id, dir, master, ephemeral: false });
            }
        }
        Err(VaultError::WrongPasscode)
    }

    pub fn verify(&self, id: &str, passcode: &str) -> bool {
        self.try_open(id, passcode).is_some()
    }

    pub fn create_profile(&self, passcode: &str) -> Result<Unlocked, VaultError> {
        check_length(passcode)?;
        if self.unlock(passcode).is_ok() {
            return Err(VaultError::PasscodeInUse);
        }
        let id = new_id();
        let dir = self.profiles_dir().join(&id);
        fs::create_dir_all(&dir)?;
        let master = crypto::random_key();
        self.write_header(&dir, passcode, &master)?;
        Ok(Unlocked { id, dir, master, ephemeral: false })
    }

    pub fn change_passcode(&self, id: &str, old: &str, new: &str) -> Result<(), VaultError> {
        check_length(new)?;
        let master = self.try_open(id, old).ok_or(VaultError::WrongPasscode)?;
        if self.unlock(new).is_ok() {
            return Err(VaultError::PasscodeInUse);
        }
        self.write_header(&self.profiles_dir().join(id), new, &master)
    }

    pub fn delete_profile(&self, id: &str, passcode: &str) -> Result<(), VaultError> {
        if !self.verify(id, passcode) {
            return Err(VaultError::WrongPasscode);
        }
        remove_dir_if_exists(&self.profiles_dir().join(id))?;
        Ok(())
    }

    pub fn start_ephemeral(&self) -> Result<Unlocked, VaultError> {
        let id = new_id();
        let dir = self.ephemeral_dir().join(&id);
        fs::create_dir_all(&dir)?;
        Ok(Unlocked { id, dir, master: crypto::random_key(), ephemeral: true })
    }

    pub fn end_ephemeral(&self, id: &str) {
        if is_valid_id(id) {
            let _ = remove_dir_if_exists(&self.ephemeral_dir().join(id));
        }
    }

    pub fn purge_ephemeral(&self) -> io::Result<()> {
        remove_dir_if_exists(&self.ephemeral_dir())
    }

    pub fn reset_everything(&self) -> io::Result<()> {
        remove_dir_if_exists(&self.profiles_dir())?;
        remove_dir_if_exists(&self.ephemeral_dir())
    }
}
```

- [ ] **Step 4: Run, confirm it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml vault::`
Expect: 13 passed.

- [ ] **Step 5: Commit**

```powershell
git add -A; git commit -m "Add vault module: passcode-selected profiles and ephemeral sessions"
```

---

### Task 4: `media` — chunk-encrypted blob store with range reads

**Files:**
- Create: `src-tauri/src/media.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod media;` after `pub mod crypto;`)
- Test: inline `#[cfg(test)]` in `src-tauri/src/media.rs`

**Interfaces:**
- Consumes from `crypto`: `Key`, `CryptoError`, `PREFIX_LEN`, `TAG_LEN`, `random_bytes`,
  `seal_chunk`, `open_chunk`.
- Produces:
  - `pub const CHUNK: usize = 64 * 1024`
  - `pub enum MediaError { Io(io::Error), Crypto(CryptoError), BadId, Corrupt }`
  - `pub struct MediaStore` with:
    - `pub fn new(dir: PathBuf, key: Key) -> io::Result<Self>` (creates `dir`)
    - `pub fn put(&self, src: impl Read) -> Result<String, MediaError>` (returns a 32-hex blob id)
    - `pub fn len(&self, id: &str) -> Result<u64, MediaError>` (plaintext length)
    - `pub fn read_range(&self, id: &str, offset: u64, len: usize) -> Result<Vec<u8>, MediaError>`
    - `pub fn delete(&self, id: &str) -> Result<(), MediaError>`
- File format: 8-byte magic `SLATEM01`, 16-byte random prefix, then sealed chunks. Every chunk
  but the last holds exactly `CHUNK` plaintext bytes. File name is the blob id, no extension.

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/src/media.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;
    use std::fs;

    fn store() -> (tempfile::TempDir, MediaStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = MediaStore::new(dir.path().join("media"), random_key()).unwrap();
        (dir, store)
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn small_blob_round_trips() {
        let (_d, s) = store();
        let id = s.put(&b"hello world"[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), 11);
        assert_eq!(s.read_range(&id, 0, 100).unwrap(), b"hello world");
        assert_eq!(s.read_range(&id, 6, 5).unwrap(), b"world");
    }

    #[test]
    fn empty_blob_round_trips() {
        let (_d, s) = store();
        let id = s.put(&b""[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), 0);
        assert!(s.read_range(&id, 0, 10).unwrap().is_empty());
    }

    #[test]
    fn multi_chunk_blob_reads_whole_and_across_boundaries() {
        let (_d, s) = store();
        let data = pattern(CHUNK * 2 + 123);
        let id = s.put(&data[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), data.len() as u64);
        assert_eq!(s.read_range(&id, 0, data.len()).unwrap(), data);
        let start = CHUNK - 10;
        assert_eq!(s.read_range(&id, start as u64, 20).unwrap(), &data[start..start + 20]);
        let tail = CHUNK * 2 + 100;
        assert_eq!(s.read_range(&id, tail as u64, 1000).unwrap(), &data[tail..]);
        assert!(s.read_range(&id, data.len() as u64, 10).unwrap().is_empty());
    }

    #[test]
    fn blob_of_exactly_one_chunk_round_trips() {
        let (_d, s) = store();
        let data = pattern(CHUNK);
        let id = s.put(&data[..]).unwrap();
        assert_eq!(s.len(&id).unwrap(), CHUNK as u64);
        assert_eq!(s.read_range(&id, 0, CHUNK + 5).unwrap(), data);
    }

    #[test]
    fn file_on_disk_does_not_contain_the_plaintext() {
        let (d, s) = store();
        let canary = b"CANARY-PLAINTEXT-0123456789";
        let id = s.put(&canary[..]).unwrap();
        let raw = fs::read(d.path().join("media").join(&id)).unwrap();
        assert!(!raw.windows(canary.len()).any(|w| w == canary));
        assert_eq!(id.len(), 32);
    }

    #[test]
    fn tampered_blob_fails_to_read() {
        let (d, s) = store();
        let id = s.put(&pattern(1000)[..]).unwrap();
        let path = d.path().join("media").join(&id);
        let mut raw = fs::read(&path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        fs::write(&path, raw).unwrap();
        assert!(matches!(s.read_range(&id, 0, 10), Err(MediaError::Crypto(_))));
    }

    #[test]
    fn truncated_blob_fails_to_read() {
        let (d, s) = store();
        let id = s.put(&pattern(CHUNK * 2 + 123)[..]).unwrap();
        let path = d.path().join("media").join(&id);
        let raw = fs::read(&path).unwrap();
        let keep = 24 + 2 * (CHUNK + 16);
        fs::write(&path, &raw[..keep]).unwrap();
        let from = (CHUNK + 1) as u64;
        assert!(matches!(s.read_range(&id, from, 10), Err(MediaError::Crypto(_))));
    }

    #[test]
    fn ids_that_are_not_32_hex_are_rejected() {
        let (_d, s) = store();
        assert!(matches!(s.read_range("../header.json", 0, 1), Err(MediaError::BadId)));
        assert!(matches!(s.len("abc"), Err(MediaError::BadId)));
        assert!(matches!(s.delete("..\\x"), Err(MediaError::BadId)));
    }

    #[test]
    fn delete_removes_the_blob() {
        let (d, s) = store();
        let id = s.put(&b"x"[..]).unwrap();
        s.delete(&id).unwrap();
        assert!(!d.path().join("media").join(&id).exists());
        assert!(matches!(s.len(&id), Err(MediaError::Io(_))));
    }
}
```

Add `pub mod media;` to `src-tauri/src/lib.rs` after `pub mod crypto;`.

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml media::`
Expect: compile errors, "cannot find type `MediaStore`".

- [ ] **Step 3: Implement**

Insert above the `tests` module in `src-tauri/src/media.rs`:

```rust
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use zeroize::Zeroizing;

use crate::crypto::{self, CryptoError, Key, PREFIX_LEN, TAG_LEN};

pub const CHUNK: usize = 64 * 1024;
const MAGIC: &[u8; 8] = b"SLATEM01";
const HEADER_LEN: u64 = (MAGIC.len() + PREFIX_LEN) as u64;
const SEALED: u64 = (CHUNK + TAG_LEN) as u64;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("crypto: {0}")]
    Crypto(#[from] CryptoError),
    #[error("invalid blob id")]
    BadId,
    #[error("corrupt blob")]
    Corrupt,
}

pub struct MediaStore {
    dir: PathBuf,
    key: Key,
}

/// Fills `buf` as far as the source allows. Returns fewer bytes than `buf.len()` only at EOF.
fn read_full(src: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match src.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// From the encrypted body length, returns (number of chunks, plaintext length).
fn layout(body: u64) -> Result<(u64, u64), MediaError> {
    if body < TAG_LEN as u64 {
        return Err(MediaError::Corrupt);
    }
    let chunks = body.div_ceil(SEALED);
    let last_sealed = body - (chunks - 1) * SEALED;
    if last_sealed < TAG_LEN as u64 {
        return Err(MediaError::Corrupt);
    }
    Ok((chunks, body - chunks * TAG_LEN as u64))
}

impl MediaStore {
    pub fn new(dir: PathBuf, key: Key) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir, key })
    }

    fn path(&self, id: &str) -> Result<PathBuf, MediaError> {
        if id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()) {
            Ok(self.dir.join(id))
        } else {
            Err(MediaError::BadId)
        }
    }

    /// Opens a blob and returns (file, prefix, chunk count, plaintext length, body length).
    fn open(&self, id: &str) -> Result<(File, [u8; PREFIX_LEN], u64, u64, u64), MediaError> {
        let mut file = File::open(self.path(id)?)?;
        let file_len = file.metadata()?.len();
        if file_len < HEADER_LEN {
            return Err(MediaError::Corrupt);
        }
        let mut magic = [0u8; 8];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(MediaError::Corrupt);
        }
        let mut prefix = [0u8; PREFIX_LEN];
        file.read_exact(&mut prefix)?;
        let body = file_len - HEADER_LEN;
        let (chunks, plain_len) = layout(body)?;
        Ok((file, prefix, chunks, plain_len, body))
    }

    pub fn put(&self, mut src: impl Read) -> Result<String, MediaError> {
        let id = hex::encode(crypto::random_bytes::<16>());
        let prefix = crypto::random_bytes::<PREFIX_LEN>();
        let tmp = self.dir.join(format!("{id}.part"));
        let mut out = File::create(&tmp)?;
        out.write_all(MAGIC)?;
        out.write_all(&prefix)?;

        let mut cur = Zeroizing::new(vec![0u8; CHUNK]);
        let mut next = Zeroizing::new(vec![0u8; CHUNK]);
        let mut cur_len = read_full(&mut src, &mut cur)?;
        let mut index: u32 = 0;
        loop {
            // Read one chunk ahead so the final chunk can be sealed with last = true.
            let next_len = if cur_len == CHUNK { read_full(&mut src, &mut next)? } else { 0 };
            let last = next_len == 0;
            out.write_all(&crypto::seal_chunk(&self.key, &prefix, index, last, &cur[..cur_len]))?;
            if last {
                break;
            }
            std::mem::swap(&mut cur, &mut next);
            cur_len = next_len;
            index = index.checked_add(1).ok_or(MediaError::Corrupt)?;
        }
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, self.dir.join(&id))?;
        Ok(id)
    }

    pub fn len(&self, id: &str) -> Result<u64, MediaError> {
        let (_file, _prefix, _chunks, plain_len, _body) = self.open(id)?;
        Ok(plain_len)
    }

    pub fn read_range(&self, id: &str, offset: u64, len: usize) -> Result<Vec<u8>, MediaError> {
        let (mut file, prefix, chunks, plain_len, body) = self.open(id)?;
        if len == 0 || offset >= plain_len {
            return Ok(Vec::new());
        }
        let end = plain_len.min(offset + len as u64);
        let chunk = CHUNK as u64;
        let first = offset / chunk;
        let last = (end - 1) / chunk;
        let mut out = Vec::with_capacity((end - offset) as usize);
        for i in first..=last {
            let is_last = i == chunks - 1;
            let sealed_len = if is_last { body - i * SEALED } else { SEALED };
            let mut sealed = vec![0u8; sealed_len as usize];
            file.seek(SeekFrom::Start(HEADER_LEN + i * SEALED))?;
            file.read_exact(&mut sealed)?;
            let index = u32::try_from(i).map_err(|_| MediaError::Corrupt)?;
            let plain =
                Zeroizing::new(crypto::open_chunk(&self.key, &prefix, index, is_last, &sealed)?);
            let from = if i == first { (offset - i * chunk) as usize } else { 0 };
            let to = (chunk.min(end - i * chunk) as usize).min(plain.len());
            if from > to {
                return Err(MediaError::Corrupt);
            }
            out.extend_from_slice(&plain[from..to]);
        }
        Ok(out)
    }

    pub fn delete(&self, id: &str) -> Result<(), MediaError> {
        fs::remove_file(self.path(id)?)?;
        Ok(())
    }
}
```

- [ ] **Step 4: Run, confirm it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml media::`
Expect: 9 passed.

- [ ] **Step 5: Commit**

```powershell
git add -A; git commit -m "Add media store: chunk-encrypted blobs with range reads"
```

---

### Task 5: `db`, `names`, `session` — an unlocked profile, and proof nothing leaks to disk

**Files:**
- Create: `src-tauri/src/db.rs`, `src-tauri/src/names.rs`, `src-tauri/src/session.rs`
- Create: `src-tauri/tests/no_plaintext.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod db; pub mod names; pub mod session;`)
- Test: inline in each new module, plus `src-tauri/tests/no_plaintext.rs`

**Interfaces:**
- Consumes: `crypto::{Key, subkey}`; `vault::{Vault, Unlocked}`; `media::{MediaStore, MediaError}`.
- Produces:
  - `db::open(path: &Path, key: &Key) -> rusqlite::Result<rusqlite::Connection>` (creates the
    `meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)` table)
  - `db::get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>>`
  - `db::set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()>`
  - `names::NAMES: [&str; 12]`, `names::generate() -> String`
  - `session::MAX_NAME_LEN: usize = 40`
  - `session::SessionError { Db(rusqlite::Error), Io(io::Error), InvalidName }`
  - `session::ProfileInfo { pub id: String, pub name: String, pub ephemeral: bool }` deriving
    `Clone, Debug, PartialEq, Serialize`
  - `session::Session` with `open(unlocked: Unlocked) -> Result<Session, SessionError>`,
    `id(&self) -> &str`, `is_ephemeral(&self) -> bool`, `info(&self) -> Result<ProfileInfo, SessionError>`,
    `rename(&self, name: &str) -> Result<(), SessionError>`, `db(&self) -> &Connection`,
    `media(&self) -> &MediaStore`, `subkey(&self, info: &str) -> Key`
- Files inside a profile folder: `library.db`, `media/`.

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/src/db.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::random_key;

    #[test]
    fn values_survive_reopening_with_the_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let key = random_key();
        {
            let conn = open(&path, &key).unwrap();
            assert_eq!(get_meta(&conn, "name").unwrap(), None);
            set_meta(&conn, "name", "first").unwrap();
            set_meta(&conn, "name", "second").unwrap();
        }
        let conn = open(&path, &key).unwrap();
        assert_eq!(get_meta(&conn, "name").unwrap(), Some("second".to_string()));
    }

    #[test]
    fn a_different_key_cannot_open_the_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        {
            let conn = open(&path, &random_key()).unwrap();
            set_meta(&conn, "name", "x").unwrap();
        }
        assert!(open(&path, &random_key()).is_err());
    }

    #[test]
    fn the_database_file_does_not_contain_stored_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let canary = "CANARY-DB-VALUE-0123456789";
        {
            let conn = open(&path, &random_key()).unwrap();
            set_meta(&conn, "canary", canary).unwrap();
        }
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(canary.len()).any(|w| w == canary.as_bytes()));
        assert!(!raw.starts_with(b"SQLite format 3"));
    }
}
```

Create `src-tauri/src/names.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_names_come_from_the_neutral_list() {
        for _ in 0..50 {
            assert!(NAMES.contains(&generate().as_str()));
        }
    }
}
```

Create `src-tauri/src/session.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::KdfParams;
    use crate::names::NAMES;
    use crate::vault::Vault;

    fn vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::new(dir.path().to_path_buf(), KdfParams::TEST);
        (dir, vault)
    }

    #[test]
    fn a_new_profile_gets_a_neutral_name_that_persists() {
        let (_d, v) = vault();
        let first = Session::open(v.create_profile("1234").unwrap()).unwrap();
        let info = first.info().unwrap();
        assert!(NAMES.contains(&info.name.as_str()));
        assert!(!info.ephemeral);
        assert_eq!(info.id, first.id());
        drop(first);
        let again = Session::open(v.unlock("1234").unwrap()).unwrap();
        assert_eq!(again.info().unwrap(), info);
    }

    #[test]
    fn rename_trims_and_persists() {
        let (_d, v) = vault();
        let s = Session::open(v.create_profile("1234").unwrap()).unwrap();
        s.rename("  Reading list  ").unwrap();
        drop(s);
        let s = Session::open(v.unlock("1234").unwrap()).unwrap();
        assert_eq!(s.info().unwrap().name, "Reading list");
    }

    #[test]
    fn rename_rejects_empty_and_overlong_names() {
        let (_d, v) = vault();
        let s = Session::open(v.create_profile("1234").unwrap()).unwrap();
        assert!(matches!(s.rename("   "), Err(SessionError::InvalidName)));
        assert!(matches!(s.rename(&"x".repeat(41)), Err(SessionError::InvalidName)));
        s.rename(&"x".repeat(40)).unwrap();
    }

    #[test]
    fn media_written_in_one_session_is_readable_in_the_next() {
        let (_d, v) = vault();
        let s = Session::open(v.create_profile("1234").unwrap()).unwrap();
        let id = s.media().put(&b"clip"[..]).unwrap();
        drop(s);
        let s = Session::open(v.unlock("1234").unwrap()).unwrap();
        assert_eq!(s.media().read_range(&id, 0, 10).unwrap(), b"clip");
    }

    #[test]
    fn ephemeral_sessions_work_and_report_ephemeral() {
        let (_d, v) = vault();
        let s = Session::open(v.start_ephemeral().unwrap()).unwrap();
        assert!(s.is_ephemeral());
        assert!(s.info().unwrap().ephemeral);
        let id = s.media().put(&b"clip"[..]).unwrap();
        assert_eq!(s.media().read_range(&id, 0, 10).unwrap(), b"clip");
    }
}
```

Create `src-tauri/tests/no_plaintext.rs`:

```rust
use std::fs;
use std::path::Path;

use slate_lib::crypto::KdfParams;
use slate_lib::db;
use slate_lib::session::Session;
use slate_lib::vault::Vault;

const NAME: &str = "CANARY-PROFILE-NAME-5d1c";
const VALUE: &str = "CANARY-DB-VALUE-8e2f";
const MEDIA: &[u8] = b"CANARY-MEDIA-BYTES-a94b";
const PASSCODE: &str = "CANARY-PASSCODE-77c0";

fn assert_clean(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let file_name = path.file_name().unwrap().to_string_lossy().to_string();
        assert!(!file_name.contains("CANARY"), "file name leaks: {file_name}");
        if path.is_dir() {
            assert_clean(&path);
            continue;
        }
        let raw = fs::read(&path).unwrap();
        for needle in [NAME.as_bytes(), VALUE.as_bytes(), MEDIA, PASSCODE.as_bytes()] {
            assert!(
                !raw.windows(needle.len()).any(|w| w == needle),
                "{} contains {}",
                path.display(),
                String::from_utf8_lossy(needle)
            );
        }
    }
}

#[test]
fn nothing_readable_is_left_on_disk_after_a_session_closes() {
    let root = tempfile::tempdir().unwrap();
    let vault = Vault::new(root.path().to_path_buf(), KdfParams::TEST);

    let session = Session::open(vault.create_profile(PASSCODE).unwrap()).unwrap();
    session.rename(NAME).unwrap();
    db::set_meta(session.db(), "note", VALUE).unwrap();
    let blob = session.media().put(MEDIA.repeat(5000).as_slice()).unwrap();
    drop(session);

    assert_clean(root.path());

    let session = Session::open(vault.unlock(PASSCODE).unwrap()).unwrap();
    assert_eq!(session.info().unwrap().name, NAME);
    assert_eq!(db::get_meta(session.db(), "note").unwrap().as_deref(), Some(VALUE));
    assert_eq!(session.media().read_range(&blob, 0, MEDIA.len()).unwrap(), MEDIA);
}
```

Add to `src-tauri/src/lib.rs`, keeping the module list alphabetical:

```rust
pub mod crypto;
pub mod db;
pub mod media;
pub mod names;
pub mod session;
pub mod vault;
```

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: compile errors, "cannot find function `open`", "cannot find type `Session`".

- [ ] **Step 3: Implement `db`**

Insert above the `tests` module in `src-tauri/src/db.rs`:

```rust
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::crypto::Key;

pub fn open(path: &Path, key: &Key) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    let hex_key = Zeroizing::new(hex::encode(&key[..]));
    let pragma = Zeroizing::new(format!("x'{}'", hex_key.as_str()));
    conn.pragma_update(None, "key", pragma.as_str())?;
    // Keep SQLite's temporary tables and indices out of plaintext temp files.
    conn.execute_batch("PRAGMA temp_store = MEMORY;")?;
    // Fails with NotADatabase here if the key is wrong.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;",
    )?;
    Ok(conn)
}

pub fn get_meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0))
        .optional()
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}
```

- [ ] **Step 4: Implement `names`**

Insert above the `tests` module in `src-tauri/src/names.rs`:

```rust
use rand::seq::SliceRandom;

pub const NAMES: [&str; 12] = [
    "Notes", "Archive", "Workspace", "Drafts", "Reference", "Projects",
    "Reading", "Research", "Personal", "Collection", "Library", "Clippings",
];

pub fn generate() -> String {
    NAMES
        .choose(&mut rand::thread_rng())
        .expect("NAMES is not empty")
        .to_string()
}
```

- [ ] **Step 5: Implement `session`**

Insert above the `tests` module in `src-tauri/src/session.rs`:

```rust
use std::io;

use rusqlite::Connection;
use serde::Serialize;

use crate::crypto::{self, Key};
use crate::db;
use crate::media::MediaStore;
use crate::names;
use crate::vault::Unlocked;

pub const MAX_NAME_LEN: usize = 40;
const DB_KEY_INFO: &str = "slate/db/v1";
const MEDIA_KEY_INFO: &str = "slate/media/v1";

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("invalid profile name")]
    InvalidName,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    pub ephemeral: bool,
}

/// An unlocked profile. Dropping it closes the database and wipes the keys from memory.
pub struct Session {
    id: String,
    ephemeral: bool,
    master: Key,
    db: Connection,
    media: MediaStore,
}

impl Session {
    pub fn open(unlocked: Unlocked) -> Result<Self, SessionError> {
        let db = db::open(
            &unlocked.dir.join("library.db"),
            &crypto::subkey(&unlocked.master, DB_KEY_INFO),
        )?;
        let media = MediaStore::new(
            unlocked.dir.join("media"),
            crypto::subkey(&unlocked.master, MEDIA_KEY_INFO),
        )?;
        if db::get_meta(&db, "name")?.is_none() {
            db::set_meta(&db, "name", &names::generate())?;
        }
        Ok(Self {
            id: unlocked.id,
            ephemeral: unlocked.ephemeral,
            master: unlocked.master,
            db,
            media,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn is_ephemeral(&self) -> bool {
        self.ephemeral
    }

    pub fn info(&self) -> Result<ProfileInfo, SessionError> {
        Ok(ProfileInfo {
            id: self.id.clone(),
            name: db::get_meta(&self.db, "name")?.unwrap_or_default(),
            ephemeral: self.ephemeral,
        })
    }

    pub fn rename(&self, name: &str) -> Result<(), SessionError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
            return Err(SessionError::InvalidName);
        }
        db::set_meta(&self.db, "name", name)?;
        Ok(())
    }

    pub fn db(&self) -> &Connection {
        &self.db
    }

    pub fn media(&self) -> &MediaStore {
        &self.media
    }

    /// For later pieces that need their own key (saved logins use "slate/cookies/v1").
    pub fn subkey(&self, info: &str) -> Key {
        crypto::subkey(&self.master, info)
    }
}
```

- [ ] **Step 6: Run, confirm everything passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: all tests pass, including `nothing_readable_is_left_on_disk_after_a_session_closes`.

- [ ] **Step 7: Prove the leak test can fail**

Temporarily add this line at the end of `Session::rename`, before `Ok(())`. It writes the
name in plaintext next to the database:

```rust
        std::fs::write(
            std::path::Path::new(self.db.path().unwrap()).with_file_name("leak.txt"),
            name,
        )
        .ok();
```

Run: `cargo test --manifest-path src-tauri/Cargo.toml --test no_plaintext`
Expect: FAIL, "leak.txt contains CANARY-PROFILE-NAME-5d1c".

Remove the line. Run the command again. Expect: 1 passed.

- [ ] **Step 8: Commit**

```powershell
git add -A; git commit -m "Add encrypted database, session, and on-disk plaintext leak test"
```

---

### Task 6: `settings`, `error`, `state` — the single current session

**Files:**
- Create: `src-tauri/src/settings.rs`, `src-tauri/src/error.rs`, `src-tauri/src/state.rs`
- Modify: `src-tauri/src/lib.rs` (add `pub mod error; pub mod settings; pub mod state;`)
- Test: inline in `settings.rs`, `error.rs`, `state.rs`

**Interfaces:**
- Consumes: `crypto::KdfParams`; `vault::{Vault, VaultError}`;
  `session::{Session, SessionError, ProfileInfo}`.
- Produces:
  - `settings::Settings { pub panic_hotkey: String, pub idle_lock_secs: u64, pub lock_on_minimize: bool, pub lock_on_os_lock: bool }`
    deriving `Clone, Debug, PartialEq, Serialize, Deserialize`; `Default` is
    `"Ctrl+Shift+F12"`, `300`, `true`, `true`. `idle_lock_secs == 0` disables idle lock.
  - `settings::load(path: &Path) -> Settings` (defaults on missing or unreadable file)
  - `settings::save(path: &Path, settings: &Settings) -> io::Result<()>`
  - `error::AppError { Locked, WrongPasscode, PasscodeInUse, PasscodeTooShort, InvalidName, Ephemeral, BadHotkey, Internal(String) }`
    with `pub fn code(&self) -> &'static str` returning `"locked"`, `"wrong_passcode"`,
    `"passcode_in_use"`, `"passcode_too_short"`, `"invalid_name"`, `"ephemeral"`,
    `"bad_hotkey"`, `"internal"`; `Serialize` writes the code string. `From` impls for
    `VaultError`, `SessionError`, `rusqlite::Error`, `std::io::Error`.
  - `state::AppState` with:
    - `pub fn new(data_root: PathBuf, kdf: KdfParams) -> io::Result<Self>` (vault root is
      `data_root/data`, settings file is `data_root/settings.json`; purges ephemeral folders)
    - `pub fn status(&self) -> Result<Option<ProfileInfo>, AppError>`
    - `pub fn unlock(&self, passcode: &str) -> Result<ProfileInfo, AppError>`
    - `pub fn start_ephemeral(&self) -> Result<ProfileInfo, AppError>`
    - `pub fn lock(&self) -> bool` (true if a session was open)
    - `pub fn with_session<T>(&self, f: impl FnOnce(&Session) -> Result<T, AppError>) -> Result<T, AppError>`
    - `pub fn create_profile(&self, passcode: &str) -> Result<(), AppError>`
    - `pub fn change_passcode(&self, old: &str, new: &str) -> Result<(), AppError>`
    - `pub fn delete_current_profile(&self, passcode: &str) -> Result<(), AppError>`
    - `pub fn reset_everything(&self) -> Result<(), AppError>`
    - `pub fn settings(&self) -> Settings`
    - `pub fn update_settings(&self, settings: Settings) -> Result<(), AppError>`
    - `pub fn failed_unlocks(&self) -> u32`

- [ ] **Step 1: Write the failing tests**

Create `src-tauri/src/settings.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_used_when_the_file_is_missing_or_broken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(load(&path), Settings::default());
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), Settings::default());
    }

    #[test]
    fn default_values() {
        let s = Settings::default();
        assert_eq!(s.panic_hotkey, "Ctrl+Shift+F12");
        assert_eq!(s.idle_lock_secs, 300);
        assert!(s.lock_on_minimize);
        assert!(s.lock_on_os_lock);
    }

    #[test]
    fn saved_settings_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let s = Settings {
            panic_hotkey: "Ctrl+Alt+K".into(),
            idle_lock_secs: 0,
            lock_on_minimize: false,
            lock_on_os_lock: true,
        };
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);
    }
}
```

Create `src-tauri/src/error.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionError;
    use crate::vault::VaultError;

    #[test]
    fn errors_serialise_to_their_code() {
        assert_eq!(serde_json::to_string(&AppError::Locked).unwrap(), "\"locked\"");
        assert_eq!(
            serde_json::to_string(&AppError::Internal("disk detail".into())).unwrap(),
            "\"internal\""
        );
    }

    #[test]
    fn vault_and_session_errors_map_to_codes() {
        assert_eq!(AppError::from(VaultError::WrongPasscode).code(), "wrong_passcode");
        assert_eq!(AppError::from(VaultError::PasscodeInUse).code(), "passcode_in_use");
        assert_eq!(AppError::from(VaultError::PasscodeTooShort).code(), "passcode_too_short");
        assert_eq!(AppError::from(SessionError::InvalidName).code(), "invalid_name");
        assert_eq!(AppError::Ephemeral.code(), "ephemeral");
        assert_eq!(AppError::BadHotkey.code(), "bad_hotkey");
    }
}
```

Create `src-tauri/src/state.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::KdfParams;

    fn state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::new(dir.path().to_path_buf(), KdfParams::TEST).unwrap();
        (dir, state)
    }

    /// Starts an ephemeral session, creates a profile with `passcode`, then locks.
    fn make_profile(state: &AppState, passcode: &str) {
        state.start_ephemeral().unwrap();
        state.create_profile(passcode).unwrap();
        state.lock();
    }

    #[test]
    fn starts_locked() {
        let (_d, s) = state();
        assert_eq!(s.status().unwrap(), None);
        assert!(matches!(s.with_session(|_| Ok(())), Err(AppError::Locked)));
        assert!(!s.lock());
    }

    #[test]
    fn creating_a_profile_needs_an_open_session() {
        let (_d, s) = state();
        assert!(matches!(s.create_profile("1234"), Err(AppError::Locked)));
    }

    #[test]
    fn unlock_opens_the_matching_profile_and_lock_closes_it() {
        let (_d, s) = state();
        make_profile(&s, "1234");
        let info = s.unlock("1234").unwrap();
        assert!(!info.ephemeral);
        assert_eq!(s.status().unwrap(), Some(info));
        assert!(s.lock());
        assert_eq!(s.status().unwrap(), None);
        assert!(matches!(s.with_session(|_| Ok(())), Err(AppError::Locked)));
    }

    #[test]
    fn wrong_passcodes_are_counted_and_reset_on_success() {
        let (_d, s) = state();
        make_profile(&s, "1234");
        assert!(matches!(s.unlock("0000"), Err(AppError::WrongPasscode)));
        assert!(matches!(s.unlock("1111"), Err(AppError::WrongPasscode)));
        assert_eq!(s.failed_unlocks(), 2);
        s.unlock("1234").unwrap();
        assert_eq!(s.failed_unlocks(), 0);
    }

    #[test]
    fn ephemeral_folder_is_removed_on_lock() {
        let (d, s) = state();
        let info = s.start_ephemeral().unwrap();
        assert!(info.ephemeral);
        let dir = d.path().join("data").join("ephemeral").join(&info.id);
        assert!(dir.is_dir());
        assert!(s.lock());
        assert!(!dir.exists());
    }

    #[test]
    fn leftover_ephemeral_folders_are_purged_at_startup() {
        let dir = tempfile::tempdir().unwrap();
        let leftover = dir.path().join("data").join("ephemeral").join("0".repeat(32));
        std::fs::create_dir_all(&leftover).unwrap();
        let _state = AppState::new(dir.path().to_path_buf(), KdfParams::TEST).unwrap();
        assert!(!leftover.exists());
    }

    #[test]
    fn unlocking_while_a_session_is_open_switches_profile() {
        let (_d, s) = state();
        make_profile(&s, "aaaa");
        make_profile(&s, "bbbb");
        let a = s.unlock("aaaa").unwrap();
        let b = s.unlock("bbbb").unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(s.status().unwrap().unwrap().id, b.id);
    }

    #[test]
    fn change_passcode_applies_to_the_open_profile() {
        let (_d, s) = state();
        make_profile(&s, "1234");
        let info = s.unlock("1234").unwrap();
        assert!(matches!(s.change_passcode("0000", "5678"), Err(AppError::WrongPasscode)));
        s.change_passcode("1234", "5678").unwrap();
        s.lock();
        assert!(matches!(s.unlock("1234"), Err(AppError::WrongPasscode)));
        assert_eq!(s.unlock("5678").unwrap().id, info.id);
    }

    #[test]
    fn ephemeral_sessions_cannot_change_passcode_or_be_deleted() {
        let (_d, s) = state();
        s.start_ephemeral().unwrap();
        assert!(matches!(s.change_passcode("1234", "5678"), Err(AppError::Ephemeral)));
        assert!(matches!(s.delete_current_profile("1234"), Err(AppError::Ephemeral)));
    }

    #[test]
    fn delete_current_profile_checks_the_passcode_then_locks_and_removes() {
        let (d, s) = state();
        make_profile(&s, "1234");
        let info = s.unlock("1234").unwrap();
        let dir = d.path().join("data").join("profiles").join(&info.id);
        assert!(matches!(s.delete_current_profile("0000"), Err(AppError::WrongPasscode)));
        assert!(s.status().unwrap().is_some());
        s.delete_current_profile("1234").unwrap();
        assert_eq!(s.status().unwrap(), None);
        assert!(!dir.exists());
    }

    #[test]
    fn reset_everything_locks_and_removes_all_profiles() {
        let (d, s) = state();
        make_profile(&s, "1234");
        s.unlock("1234").unwrap();
        s.reset_everything().unwrap();
        assert_eq!(s.status().unwrap(), None);
        assert!(!d.path().join("data").join("profiles").exists());
        assert!(matches!(s.unlock("1234"), Err(AppError::WrongPasscode)));
    }

    #[test]
    fn settings_update_is_saved_to_disk() {
        let (d, s) = state();
        let mut settings = s.settings();
        settings.idle_lock_secs = 60;
        s.update_settings(settings.clone()).unwrap();
        assert_eq!(s.settings(), settings);
        let reloaded = AppState::new(d.path().to_path_buf(), KdfParams::TEST).unwrap();
        assert_eq!(reloaded.settings().idle_lock_secs, 60);
    }
}
```

Set the module list in `src-tauri/src/lib.rs` to:

```rust
pub mod crypto;
pub mod db;
pub mod error;
pub mod media;
pub mod names;
pub mod session;
pub mod settings;
pub mod state;
pub mod vault;
```

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: compile errors, "cannot find type `AppState`", "cannot find type `Settings`".

- [ ] **Step 3: Implement `settings`**

Insert above the `tests` module in `src-tauri/src/settings.rs`:

```rust
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Stored unencrypted. Must never hold anything that reveals what the app is used for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub panic_hotkey: String,
    /// Seconds without keyboard or mouse input before locking. 0 disables idle lock.
    pub idle_lock_secs: u64,
    pub lock_on_minimize: bool,
    /// Lock when Windows locks, and after resume from sleep.
    pub lock_on_os_lock: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            panic_hotkey: "Ctrl+Shift+F12".to_string(),
            idle_lock_secs: 300,
            lock_on_minimize: true,
            lock_on_os_lock: true,
        }
    }
}

pub fn load(path: &Path) -> Settings {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}
```

- [ ] **Step 4: Implement `error`**

Insert above the `tests` module in `src-tauri/src/error.rs`:

```rust
use serde::{Serialize, Serializer};

use crate::session::SessionError;
use crate::vault::VaultError;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("no session is open")]
    Locked,
    #[error("wrong passcode")]
    WrongPasscode,
    #[error("passcode already in use")]
    PasscodeInUse,
    #[error("passcode too short")]
    PasscodeTooShort,
    #[error("invalid profile name")]
    InvalidName,
    #[error("not available in an ephemeral session")]
    Ephemeral,
    #[error("hotkey could not be registered")]
    BadHotkey,
    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    /// The only thing the UI ever sees. Internal detail stays in the backend.
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Locked => "locked",
            AppError::WrongPasscode => "wrong_passcode",
            AppError::PasscodeInUse => "passcode_in_use",
            AppError::PasscodeTooShort => "passcode_too_short",
            AppError::InvalidName => "invalid_name",
            AppError::Ephemeral => "ephemeral",
            AppError::BadHotkey => "bad_hotkey",
            AppError::Internal(_) => "internal",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl From<VaultError> for AppError {
    fn from(e: VaultError) -> Self {
        match e {
            VaultError::WrongPasscode => AppError::WrongPasscode,
            VaultError::PasscodeInUse => AppError::PasscodeInUse,
            VaultError::PasscodeTooShort => AppError::PasscodeTooShort,
            VaultError::Io(e) => AppError::Internal(e.to_string()),
            VaultError::Crypto(e) => AppError::Internal(e.to_string()),
        }
    }
}

impl From<SessionError> for AppError {
    fn from(e: SessionError) -> Self {
        match e {
            SessionError::InvalidName => AppError::InvalidName,
            SessionError::Db(e) => AppError::Internal(e.to_string()),
            SessionError::Io(e) => AppError::Internal(e.to_string()),
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}
```

- [ ] **Step 5: Implement `state`**

Insert above the `tests` module in `src-tauri/src/state.rs`:

```rust
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::crypto::KdfParams;
use crate::error::AppError;
use crate::session::{ProfileInfo, Session};
use crate::settings::{self, Settings};
use crate::vault::{Unlocked, Vault};

pub struct AppState {
    vault: Vault,
    session: Mutex<Option<Session>>,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    failed_unlocks: AtomicU32,
}

impl AppState {
    pub fn new(data_root: PathBuf, kdf: KdfParams) -> io::Result<Self> {
        let vault = Vault::new(data_root.join("data"), kdf);
        vault.purge_ephemeral()?;
        let settings_path = data_root.join("settings.json");
        let settings = settings::load(&settings_path);
        Ok(Self {
            vault,
            session: Mutex::new(None),
            settings: Mutex::new(settings),
            settings_path,
            failed_unlocks: AtomicU32::new(0),
        })
    }

    fn guard(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Closes whatever is open, then opens `unlocked` as the current session.
    fn install(&self, unlocked: Unlocked) -> Result<ProfileInfo, AppError> {
        self.lock();
        let session = Session::open(unlocked)?;
        let info = session.info()?;
        *self.guard() = Some(session);
        Ok(info)
    }

    pub fn status(&self) -> Result<Option<ProfileInfo>, AppError> {
        match self.guard().as_ref() {
            Some(session) => Ok(Some(session.info()?)),
            None => Ok(None),
        }
    }

    pub fn unlock(&self, passcode: &str) -> Result<ProfileInfo, AppError> {
        match self.vault.unlock(passcode) {
            Ok(unlocked) => {
                self.failed_unlocks.store(0, Ordering::Relaxed);
                self.install(unlocked)
            }
            Err(e) => {
                self.failed_unlocks.fetch_add(1, Ordering::Relaxed);
                Err(e.into())
            }
        }
    }

    pub fn start_ephemeral(&self) -> Result<ProfileInfo, AppError> {
        let unlocked = self.vault.start_ephemeral()?;
        self.install(unlocked)
    }

    /// Closes the current session. Returns true if one was open.
    pub fn lock(&self) -> bool {
        let Some(session) = self.guard().take() else {
            return false;
        };
        let ephemeral_id = session.is_ephemeral().then(|| session.id().to_string());
        // Drop first: Windows cannot delete a folder while the database file is open.
        drop(session);
        if let Some(id) = ephemeral_id {
            self.vault.end_ephemeral(&id);
        }
        true
    }

    pub fn with_session<T>(
        &self,
        f: impl FnOnce(&Session) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        match self.guard().as_ref() {
            Some(session) => f(session),
            None => Err(AppError::Locked),
        }
    }

    /// Id of the open profile, or an error if locked or ephemeral.
    fn persistent_id(&self) -> Result<String, AppError> {
        self.with_session(|session| {
            if session.is_ephemeral() {
                Err(AppError::Ephemeral)
            } else {
                Ok(session.id().to_string())
            }
        })
    }

    pub fn create_profile(&self, passcode: &str) -> Result<(), AppError> {
        self.with_session(|_| Ok(()))?;
        self.vault.create_profile(passcode)?;
        Ok(())
    }

    pub fn change_passcode(&self, old: &str, new: &str) -> Result<(), AppError> {
        let id = self.persistent_id()?;
        self.vault.change_passcode(&id, old, new)?;
        Ok(())
    }

    pub fn delete_current_profile(&self, passcode: &str) -> Result<(), AppError> {
        let id = self.persistent_id()?;
        if !self.vault.verify(&id, passcode) {
            return Err(AppError::WrongPasscode);
        }
        self.lock();
        self.vault.delete_profile(&id, passcode)?;
        Ok(())
    }

    pub fn reset_everything(&self) -> Result<(), AppError> {
        self.lock();
        self.vault.reset_everything()?;
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub fn update_settings(&self, settings: Settings) -> Result<(), AppError> {
        settings::save(&self.settings_path, &settings)?;
        *self.settings.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = settings;
        Ok(())
    }

    pub fn failed_unlocks(&self) -> u32 {
        self.failed_unlocks.load(Ordering::Relaxed)
    }
}
```

- [ ] **Step 6: Run, confirm it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: all tests pass (settings 3, error 2, state 12, plus earlier tasks).

- [ ] **Step 7: Commit**

```powershell
git add -A; git commit -m "Add settings, app errors, and AppState session management"
```

---

### Task 7: `lockwatch`, `commands`, and wiring into Tauri

**Files:**
- Create: `src-tauri/src/lockwatch.rs`, `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs` (replace whole file)
- Test: inline in `src-tauri/src/lockwatch.rs`; manual run for the wiring

**Interfaces:**
- Consumes: `state::AppState` (all methods from Task 6); `settings::Settings`;
  `error::AppError`; `session::ProfileInfo`; `crypto::KdfParams`.
- Produces:
  - `lockwatch::POLL_SECS: u64 = 5`, `lockwatch::RESUME_GAP_SECS: u64 = 30`
  - `lockwatch::LockReason { OsLocked, Resumed, Idle }`
  - `lockwatch::Probe { pub idle_secs: u64, pub tick_gap_secs: u64, pub os_locked: bool }`
  - `lockwatch::decide(probe: &Probe, settings: &Settings) -> Option<LockReason>`
  - `lockwatch::lock_app(app: &AppHandle, hide: bool)` — the one function every lock path
    calls; emits the `session-locked` event (no payload) when a session was actually closed
  - `lockwatch::toggle_panic(app: &AppHandle)`
  - `lockwatch::spawn(app: AppHandle)`
  - Tauri commands (JS names): `session_status`, `unlock`, `start_ephemeral`, `lock`,
    `create_profile`, `rename_profile`, `change_passcode`, `delete_current_profile`,
    `reset_everything`, `get_settings`, `set_settings`
  - Command argument names as seen from JS: `unlock({ passcode })`,
    `create_profile({ passcode })`, `rename_profile({ name })`,
    `change_passcode({ oldPasscode, newPasscode })`, `delete_current_profile({ passcode })`,
    `set_settings({ settings })`

- [ ] **Step 1: Write the failing tests for the lock decision**

Create `src-tauri/src/lockwatch.rs` containing only the tests:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn quiet() -> Probe {
        Probe { idle_secs: 0, tick_gap_secs: POLL_SECS, os_locked: false }
    }

    #[test]
    fn nothing_happening_means_no_lock() {
        assert_eq!(decide(&quiet(), &Settings::default()), None);
    }

    #[test]
    fn idle_locks_at_the_threshold_and_not_before() {
        let s = Settings::default();
        assert_eq!(decide(&Probe { idle_secs: 299, ..quiet() }, &s), None);
        assert_eq!(decide(&Probe { idle_secs: 300, ..quiet() }, &s), Some(LockReason::Idle));
    }

    #[test]
    fn idle_lock_can_be_disabled_with_zero() {
        let s = Settings { idle_lock_secs: 0, ..Settings::default() };
        assert_eq!(decide(&Probe { idle_secs: 99_999, ..quiet() }, &s), None);
    }

    #[test]
    fn windows_lock_and_resume_from_sleep_lock_the_app() {
        let s = Settings::default();
        assert_eq!(decide(&Probe { os_locked: true, ..quiet() }, &s), Some(LockReason::OsLocked));
        assert_eq!(
            decide(&Probe { tick_gap_secs: RESUME_GAP_SECS, ..quiet() }, &s),
            Some(LockReason::Resumed)
        );
    }

    #[test]
    fn os_lock_setting_off_ignores_windows_lock_and_resume() {
        let s = Settings { lock_on_os_lock: false, ..Settings::default() };
        assert_eq!(decide(&Probe { os_locked: true, ..quiet() }, &s), None);
        assert_eq!(decide(&Probe { tick_gap_secs: 3600, ..quiet() }, &s), None);
    }
}
```

Add `pub mod lockwatch;` to the module list in `src-tauri/src/lib.rs`, after `pub mod error;`.

- [ ] **Step 2: Run, confirm it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml lockwatch::`
Expect: compile errors, "cannot find function `decide`".

- [ ] **Step 3: Implement `lockwatch`**

Insert above the `tests` module in `src-tauri/src/lockwatch.rs`:

```rust
use std::thread;
use std::time::{Duration, SystemTime};

use tauri::{AppHandle, Emitter, Manager};

use crate::settings::Settings;
use crate::state::AppState;

pub const POLL_SECS: u64 = 5;
/// A gap this long between two polls means the machine was asleep.
pub const RESUME_GAP_SECS: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LockReason {
    OsLocked,
    Resumed,
    Idle,
}

pub struct Probe {
    pub idle_secs: u64,
    pub tick_gap_secs: u64,
    pub os_locked: bool,
}

pub fn decide(probe: &Probe, settings: &Settings) -> Option<LockReason> {
    if settings.lock_on_os_lock && probe.os_locked {
        return Some(LockReason::OsLocked);
    }
    if settings.lock_on_os_lock && probe.tick_gap_secs >= RESUME_GAP_SECS {
        return Some(LockReason::Resumed);
    }
    if settings.idle_lock_secs > 0 && probe.idle_secs >= settings.idle_lock_secs {
        return Some(LockReason::Idle);
    }
    None
}

/// The single path by which the app locks. Later pieces that must react to locking
/// (closing tabs, pausing downloads) listen for the `session-locked` event.
pub fn lock_app(app: &AppHandle, hide: bool) {
    if app.state::<AppState>().lock() {
        let _ = app.emit("session-locked", ());
    }
    if hide {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
    }
}

/// Panic key: visible window -> lock and hide. Hidden window -> show the launch screen.
pub fn toggle_panic(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(true) {
        lock_app(app, true);
    } else {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn spawn(app: AppHandle) {
    thread::spawn(move || {
        let mut last_tick = SystemTime::now();
        loop {
            thread::sleep(Duration::from_secs(POLL_SECS));
            let now = SystemTime::now();
            let tick_gap_secs = now.duration_since(last_tick).map(|d| d.as_secs()).unwrap_or(0);
            last_tick = now;
            let probe = Probe {
                idle_secs: os::idle_secs(),
                tick_gap_secs,
                os_locked: os::os_locked(),
            };
            let settings = app.state::<AppState>().settings();
            if decide(&probe, &settings).is_some() {
                lock_app(&app, false);
            }
        }
    });
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;

    use windows::core::PWSTR;
    use windows::Win32::System::RemoteDesktop::{
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW,
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
    };
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    /// Seconds since the last keyboard or mouse input anywhere in the Windows session.
    pub fn idle_secs() -> u64 {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        unsafe {
            if GetLastInputInfo(&mut info).as_bool() {
                (GetTickCount().wrapping_sub(info.dwTime) / 1000) as u64
            } else {
                0
            }
        }
    }

    /// True while the Windows session is locked (Win+L, lock screen).
    pub fn os_locked() -> bool {
        // WTS_SESSIONSTATE_LOCK is 0 on Windows 8 and later.
        const SESSION_LOCKED: i32 = 0;
        unsafe {
            let mut buffer = PWSTR::null();
            let mut bytes = 0u32;
            let ok = WTSQuerySessionInformationW(
                Some(WTS_CURRENT_SERVER_HANDLE),
                WTS_CURRENT_SESSION,
                WTSSessionInfoEx,
                &mut buffer,
                &mut bytes,
            )
            .is_ok();
            if !ok || buffer.is_null() {
                return false;
            }
            let info = buffer.0 as *const WTSINFOEXW;
            let locked =
                (*info).Level == 1 && (*info).Data.WTSInfoExLevel1.SessionFlags == SESSION_LOCKED;
            WTSFreeMemory(buffer.0 as *mut c_void);
            locked
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn idle_secs() -> u64 {
        0
    }

    pub fn os_locked() -> bool {
        false
    }
}
```

Note for the implementer: the `windows` crate changes parameter wrappers between versions
(for example `HANDLE` versus `Option<HANDLE>`). If the `os` module does not compile against the
pinned 0.61, check that version's docs on docs.rs and adjust the call shape only. The behaviour
to keep is stated in the two doc comments.

- [ ] **Step 4: Implement `commands`**

Create `src-tauri/src/commands.rs`:

```rust
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, State};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

use crate::error::AppError;
use crate::lockwatch;
use crate::session::ProfileInfo;
use crate::settings::Settings;
use crate::state::AppState;

type CmdResult<T> = Result<T, AppError>;

/// Longest delay added after a wrong passcode, in seconds.
const MAX_BACKOFF_SECS: u64 = 10;

#[tauri::command]
pub fn session_status(state: State<'_, AppState>) -> CmdResult<Option<ProfileInfo>> {
    state.status()
}

// `async` attribute: key derivation takes ~0.5 s per profile and must not block the UI thread.
#[tauri::command(async)]
pub fn unlock(state: State<'_, AppState>, passcode: String) -> CmdResult<ProfileInfo> {
    let result = state.unlock(&passcode);
    if matches!(result, Err(AppError::WrongPasscode)) {
        let delay = u64::from(state.failed_unlocks()).min(MAX_BACKOFF_SECS);
        thread::sleep(Duration::from_secs(delay));
    }
    result
}

#[tauri::command(async)]
pub fn start_ephemeral(state: State<'_, AppState>) -> CmdResult<ProfileInfo> {
    state.start_ephemeral()
}

#[tauri::command]
pub fn lock(app: AppHandle) {
    lockwatch::lock_app(&app, false);
}

#[tauri::command(async)]
pub fn create_profile(state: State<'_, AppState>, passcode: String) -> CmdResult<()> {
    state.create_profile(&passcode)
}

#[tauri::command]
pub fn rename_profile(state: State<'_, AppState>, name: String) -> CmdResult<ProfileInfo> {
    state.with_session(|session| {
        session.rename(&name)?;
        Ok(session.info()?)
    })
}

#[tauri::command(async)]
pub fn change_passcode(
    state: State<'_, AppState>,
    old_passcode: String,
    new_passcode: String,
) -> CmdResult<()> {
    state.change_passcode(&old_passcode, &new_passcode)
}

#[tauri::command(async)]
pub fn delete_current_profile(state: State<'_, AppState>, passcode: String) -> CmdResult<()> {
    state.delete_current_profile(&passcode)
}

#[tauri::command(async)]
pub fn reset_everything(state: State<'_, AppState>) -> CmdResult<()> {
    state.reset_everything()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings()
}

#[tauri::command]
pub fn set_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Settings,
) -> CmdResult<()> {
    let old_hotkey = state.settings().panic_hotkey;
    if settings.panic_hotkey != old_hotkey {
        let shortcuts = app.global_shortcut();
        shortcuts
            .unregister_all()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if shortcuts.register(settings.panic_hotkey.as_str()).is_err() {
            let _ = shortcuts.register(old_hotkey.as_str());
            return Err(AppError::BadHotkey);
        }
    }
    state.update_settings(settings)
}
```

`delete_current_profile` and `reset_everything` close the session inside `AppState` and do not
emit `session-locked`. The frontend (Task 8) returns to the launch screen when those commands
succeed: `Home` calls `onLocked` after a delete, and reset is only reachable from `Launch`.

Add `pub mod commands;` as the first line of the module list in `src-tauri/src/lib.rs`.

- [ ] **Step 5: Wire everything in `lib.rs`**

Replace `src-tauri/src/lib.rs` with:

```rust
pub mod commands;
pub mod crypto;
pub mod db;
pub mod error;
pub mod lockwatch;
pub mod media;
pub mod names;
pub mod session;
pub mod settings;
pub mod state;
pub mod vault;

use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::crypto::KdfParams;
use crate::state::AppState;

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        lockwatch::toggle_panic(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let data_root = app.path().app_local_data_dir()?;
            let state = AppState::new(data_root, KdfParams::PRODUCTION)?;
            let hotkey = state.settings().panic_hotkey;
            app.manage(state);
            // A hotkey already taken by another program must not stop the app starting.
            let _ = app.global_shortcut().register(hotkey.as_str());
            lockwatch::spawn(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Resized(_) = event {
                if window.is_minimized().unwrap_or(false) {
                    let app = window.app_handle();
                    if app.state::<AppState>().settings().lock_on_minimize {
                        lockwatch::lock_app(app, false);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::session_status,
            commands::unlock,
            commands::start_ephemeral,
            commands::lock,
            commands::create_profile,
            commands::rename_profile,
            commands::change_passcode,
            commands::delete_current_profile,
            commands::reset_everything,
            commands::get_settings,
            commands::set_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Slate");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Removes an ephemeral session's folder and wipes keys before the process ends.
            app.state::<AppState>().lock();
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn sqlcipher_is_linked() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let version: String = conn
            .query_row("PRAGMA cipher_version", [], |row| row.get(0))
            .unwrap();
        assert!(!version.is_empty());
    }
}
```

- [ ] **Step 6: Run all Rust tests**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expect: all pass, including 5 new `lockwatch::` tests.

- [ ] **Step 7: Confirm the app still starts and the panic key works**

Run: `pnpm tauri dev`
Expect: window opens. Press `Ctrl+Shift+F12`: window disappears from screen and taskbar.
Press it again: window returns. Close the app.

- [ ] **Step 8: Commit**

```powershell
git add -A; git commit -m "Wire lock watcher, panic hotkey, and commands into Tauri"
```

---

### Task 8: Frontend — launch screen, home screen, API layer

**Files:**
- Create: `src/api.ts`, `src/screens/Launch.tsx`, `src/screens/Home.tsx`
- Create: `src/screens/Launch.test.tsx`, `src/screens/Home.test.tsx`
- Modify: `src/App.tsx` (replace), `src/App.test.tsx` (replace)

**Interfaces:**
- Consumes: the Tauri commands and argument names from Task 7; the `session-locked` event;
  error codes `locked`, `wrong_passcode`, `passcode_in_use`, `passcode_too_short`,
  `invalid_name`, `ephemeral`, `bad_hotkey`, `internal`.
- Produces:
  - `api.ts`: `type ProfileInfo = { id: string; name: string; ephemeral: boolean }`,
    `type Settings = { panic_hotkey: string; idle_lock_secs: number; lock_on_minimize: boolean; lock_on_os_lock: boolean }`,
    `const api` with `sessionStatus`, `unlock`, `startEphemeral`, `lock`, `createProfile`,
    `renameProfile`, `changePasscode`, `deleteCurrentProfile`, `resetEverything`,
    `getSettings`, `setSettings`; `function errorMessage(e: unknown): string`
  - `Launch` props: `{ onUnlocked: (info: ProfileInfo) => void }`
  - `Home` props: `{ profile: ProfileInfo; onProfileChange: (info: ProfileInfo) => void; onLocked: () => void }`

- [ ] **Step 1: Write the API layer**

Create `src/api.ts`:

```ts
import { invoke } from "@tauri-apps/api/core";

export type ProfileInfo = { id: string; name: string; ephemeral: boolean };

export type Settings = {
  panic_hotkey: string;
  idle_lock_secs: number;
  lock_on_minimize: boolean;
  lock_on_os_lock: boolean;
};

export const api = {
  sessionStatus: () => invoke<ProfileInfo | null>("session_status"),
  unlock: (passcode: string) => invoke<ProfileInfo>("unlock", { passcode }),
  startEphemeral: () => invoke<ProfileInfo>("start_ephemeral"),
  lock: () => invoke<void>("lock"),
  createProfile: (passcode: string) => invoke<void>("create_profile", { passcode }),
  renameProfile: (name: string) => invoke<ProfileInfo>("rename_profile", { name }),
  changePasscode: (oldPasscode: string, newPasscode: string) =>
    invoke<void>("change_passcode", { oldPasscode, newPasscode }),
  deleteCurrentProfile: (passcode: string) =>
    invoke<void>("delete_current_profile", { passcode }),
  resetEverything: () => invoke<void>("reset_everything"),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<void>("set_settings", { settings }),
};

const MESSAGES: Record<string, string> = {
  locked: "The session is locked.",
  wrong_passcode: "Incorrect passcode.",
  passcode_in_use: "Choose a different passcode.",
  passcode_too_short: "Passcode must be at least 4 characters.",
  invalid_name: "Name must be 1 to 40 characters.",
  ephemeral: "Not available in an ephemeral session.",
  bad_hotkey: "That key combination could not be registered.",
  internal: "Something went wrong.",
};

export function errorMessage(e: unknown): string {
  return (typeof e === "string" && MESSAGES[e]) || MESSAGES.internal;
}
```

- [ ] **Step 2: Write the failing Launch tests**

Create `src/screens/Launch.test.tsx`:

```tsx
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Launch from "./Launch";
import { api } from "../api";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return {
    ...actual,
    api: {
      unlock: vi.fn(),
      startEphemeral: vi.fn(),
      resetEverything: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
});

test("shows only a passcode field and an ephemeral button, never a profile list", () => {
  render(<Launch onUnlocked={() => {}} />);
  expect(screen.getByLabelText("Passcode")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Unlock" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Ephemeral session" })).toBeInTheDocument();
  expect(screen.queryByRole("list")).not.toBeInTheDocument();
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
});

test("a correct passcode unlocks and reports the profile", async () => {
  mocked.unlock.mockResolvedValue(profile);
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  await userEvent.type(screen.getByLabelText("Passcode"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Unlock" }));
  expect(mocked.unlock).toHaveBeenCalledWith("1234");
  expect(onUnlocked).toHaveBeenCalledWith(profile);
});

test("a wrong passcode shows an error and clears the field", async () => {
  mocked.unlock.mockRejectedValue("wrong_passcode");
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  const field = screen.getByLabelText("Passcode");
  await userEvent.type(field, "0000");
  await userEvent.click(screen.getByRole("button", { name: "Unlock" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Incorrect passcode.");
  expect(field).toHaveValue("");
  expect(onUnlocked).not.toHaveBeenCalled();
});

test("unlock is disabled while the field is empty", () => {
  render(<Launch onUnlocked={() => {}} />);
  expect(screen.getByRole("button", { name: "Unlock" })).toBeDisabled();
});

test("ephemeral session starts without a passcode", async () => {
  const ephemeral = { id: "b".repeat(32), name: "Drafts", ephemeral: true };
  mocked.startEphemeral.mockResolvedValue(ephemeral);
  const onUnlocked = vi.fn();
  render(<Launch onUnlocked={onUnlocked} />);
  await userEvent.click(screen.getByRole("button", { name: "Ephemeral session" }));
  expect(onUnlocked).toHaveBeenCalledWith(ephemeral);
});

test("reset needs the word RESET typed before it runs", async () => {
  mocked.resetEverything.mockResolvedValue();
  render(<Launch onUnlocked={() => {}} />);
  await userEvent.click(screen.getByRole("button", { name: "Reset everything…" }));
  const confirm = screen.getByRole("button", { name: "Erase all profiles" });
  expect(confirm).toBeDisabled();
  await userEvent.type(screen.getByLabelText("Type RESET to confirm"), "RESET");
  expect(confirm).toBeEnabled();
  await userEvent.click(confirm);
  expect(mocked.resetEverything).toHaveBeenCalledTimes(1);
  expect(await screen.findByText("All profiles erased.")).toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: FAIL, "Failed to resolve import ./Launch".

- [ ] **Step 3: Implement Launch**

Create `src/screens/Launch.tsx`:

```tsx
import { useState, type FormEvent } from "react";
import { api, errorMessage, type ProfileInfo } from "../api";

type Props = { onUnlocked: (info: ProfileInfo) => void };

export default function Launch({ onUnlocked }: Props) {
  const [passcode, setPasscode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [resetOpen, setResetOpen] = useState(false);
  const [resetText, setResetText] = useState("");
  const [notice, setNotice] = useState("");

  async function run(action: () => Promise<ProfileInfo>) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      onUnlocked(await action());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setPasscode("");
      setBusy(false);
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    const entered = passcode;
    void run(() => api.unlock(entered));
  }

  async function reset() {
    setBusy(true);
    setError("");
    try {
      await api.resetEverything();
      setNotice("All profiles erased.");
      setResetOpen(false);
      setResetText("");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main>
      <h1>Slate</h1>
      <form onSubmit={submit}>
        <label htmlFor="passcode">Passcode</label>
        <input
          id="passcode"
          type="password"
          autoComplete="off"
          autoFocus
          value={passcode}
          onChange={(e) => setPasscode(e.target.value)}
        />
        <div className="row">
          <button className="primary" type="submit" disabled={busy || passcode.length === 0}>
            Unlock
          </button>
          <button type="button" disabled={busy} onClick={() => void run(api.startEphemeral)}>
            Ephemeral session
          </button>
        </div>
      </form>
      <p className="error" role="alert">{error}</p>
      {notice && <p className="note">{notice}</p>}

      {!resetOpen && (
        <button type="button" className="danger" onClick={() => setResetOpen(true)}>
          Reset everything…
        </button>
      )}
      {resetOpen && (
        <section>
          <p className="note">
            This permanently erases every profile and everything saved in them. It cannot be
            undone.
          </p>
          <label htmlFor="reset-confirm">Type RESET to confirm</label>
          <input
            id="reset-confirm"
            type="text"
            autoComplete="off"
            value={resetText}
            onChange={(e) => setResetText(e.target.value)}
          />
          <div className="row">
            <button
              type="button"
              className="danger"
              disabled={busy || resetText !== "RESET"}
              onClick={() => void reset()}
            >
              Erase all profiles
            </button>
            <button
              type="button"
              onClick={() => {
                setResetOpen(false);
                setResetText("");
              }}
            >
              Cancel
            </button>
          </div>
        </section>
      )}
    </main>
  );
}
```

Run: `pnpm test`
Expect: the 6 Launch tests pass.

- [ ] **Step 4: Write the failing Home tests**

Create `src/screens/Home.test.tsx`:

```tsx
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import Home from "./Home";
import { api, type Settings } from "../api";

vi.mock("../api", async () => {
  const actual = await vi.importActual<typeof import("../api")>("../api");
  return {
    ...actual,
    api: {
      lock: vi.fn(),
      createProfile: vi.fn(),
      renameProfile: vi.fn(),
      changePasscode: vi.fn(),
      deleteCurrentProfile: vi.fn(),
      getSettings: vi.fn(),
      setSettings: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };
const ephemeral = { id: "b".repeat(32), name: "Drafts", ephemeral: true };
const settings: Settings = {
  panic_hotkey: "Ctrl+Shift+F12",
  idle_lock_secs: 300,
  lock_on_minimize: true,
  lock_on_os_lock: true,
};

function renderHome(current = profile) {
  const onProfileChange = vi.fn();
  const onLocked = vi.fn();
  render(<Home profile={current} onProfileChange={onProfileChange} onLocked={onLocked} />);
  return { onProfileChange, onLocked };
}

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getSettings.mockResolvedValue(settings);
});

test("shows the profile name and locks on request", async () => {
  mocked.lock.mockResolvedValue();
  const { onLocked } = renderHome();
  expect(screen.getByRole("heading", { name: "Notes" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Lock" }));
  expect(mocked.lock).toHaveBeenCalledTimes(1);
  expect(onLocked).toHaveBeenCalledTimes(1);
});

test("creating a profile needs matching passcodes", async () => {
  mocked.createProfile.mockResolvedValue();
  renderHome();
  await userEvent.type(screen.getByLabelText("New profile passcode"), "5678");
  await userEvent.type(screen.getByLabelText("Repeat passcode"), "5670");
  await userEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect(mocked.createProfile).not.toHaveBeenCalled();
  expect(screen.getByText("Passcodes do not match.")).toBeInTheDocument();

  await userEvent.clear(screen.getByLabelText("Repeat passcode"));
  await userEvent.type(screen.getByLabelText("Repeat passcode"), "5678");
  await userEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect(mocked.createProfile).toHaveBeenCalledWith("5678");
  expect(
    await screen.findByText("Profile created. Lock, then enter its passcode to open it."),
  ).toBeInTheDocument();
  expect(screen.getByLabelText("New profile passcode")).toHaveValue("");
});

test("a passcode already in use is reported", async () => {
  mocked.createProfile.mockRejectedValue("passcode_in_use");
  renderHome();
  await userEvent.type(screen.getByLabelText("New profile passcode"), "1234");
  await userEvent.type(screen.getByLabelText("Repeat passcode"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Create profile" }));
  expect(await screen.findByText("Choose a different passcode.")).toBeInTheDocument();
});

test("renaming reports the new profile", async () => {
  const renamed = { ...profile, name: "Reading" };
  mocked.renameProfile.mockResolvedValue(renamed);
  const { onProfileChange } = renderHome();
  const field = screen.getByLabelText("Profile name");
  await userEvent.clear(field);
  await userEvent.type(field, "Reading");
  await userEvent.click(screen.getByRole("button", { name: "Rename" }));
  expect(mocked.renameProfile).toHaveBeenCalledWith("Reading");
  expect(onProfileChange).toHaveBeenCalledWith(renamed);
});

test("deleting the profile needs its passcode and returns to the launch screen", async () => {
  mocked.deleteCurrentProfile.mockResolvedValue();
  const { onLocked } = renderHome();
  await userEvent.type(screen.getByLabelText("Passcode to delete this profile"), "1234");
  await userEvent.click(screen.getByRole("button", { name: "Delete this profile" }));
  expect(mocked.deleteCurrentProfile).toHaveBeenCalledWith("1234");
  expect(onLocked).toHaveBeenCalledTimes(1);
});

test("an ephemeral session hides rename, passcode change and delete", () => {
  renderHome(ephemeral);
  expect(screen.getByText(/Nothing from this session is kept/)).toBeInTheDocument();
  expect(screen.queryByLabelText("Profile name")).not.toBeInTheDocument();
  expect(screen.queryByLabelText("Current passcode")).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Delete this profile" })).not.toBeInTheDocument();
  expect(screen.getByLabelText("New profile passcode")).toBeInTheDocument();
});

test("settings load, convert minutes to seconds, and save", async () => {
  mocked.setSettings.mockResolvedValue();
  renderHome();
  const minutes = await screen.findByLabelText("Lock after idle minutes (0 = never)");
  expect(minutes).toHaveValue(5);
  await userEvent.clear(minutes);
  await userEvent.type(minutes, "2");
  await userEvent.click(screen.getByLabelText("Lock when minimised"));
  await userEvent.click(screen.getByRole("button", { name: "Save settings" }));
  expect(mocked.setSettings).toHaveBeenCalledWith({
    ...settings,
    idle_lock_secs: 120,
    lock_on_minimize: false,
  });
  expect(await screen.findByText("Settings saved.")).toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: FAIL, "Failed to resolve import ./Home".

- [ ] **Step 5: Implement Home**

Create `src/screens/Home.tsx`:

```tsx
import { useEffect, useState, type FormEvent } from "react";
import { api, errorMessage, type ProfileInfo, type Settings } from "../api";

type Props = {
  profile: ProfileInfo;
  onProfileChange: (info: ProfileInfo) => void;
  onLocked: () => void;
};

type Status = { kind: "error" | "note"; text: string } | null;

function StatusLine({ status }: { status: Status }) {
  if (!status) return null;
  return (
    <p className={status.kind === "error" ? "error" : "note"} role="status">
      {status.text}
    </p>
  );
}

function CreateProfile() {
  const [passcode, setPasscode] = useState("");
  const [repeat, setRepeat] = useState("");
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (passcode !== repeat) {
      setStatus({ kind: "error", text: "Passcodes do not match." });
      return;
    }
    try {
      await api.createProfile(passcode);
      setStatus({
        kind: "note",
        text: "Profile created. Lock, then enter its passcode to open it.",
      });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    } finally {
      setPasscode("");
      setRepeat("");
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>New profile</h2>
      <label htmlFor="new-passcode">New profile passcode</label>
      <input
        id="new-passcode"
        type="password"
        autoComplete="off"
        value={passcode}
        onChange={(e) => setPasscode(e.target.value)}
      />
      <label htmlFor="new-passcode-repeat">Repeat passcode</label>
      <input
        id="new-passcode-repeat"
        type="password"
        autoComplete="off"
        value={repeat}
        onChange={(e) => setRepeat(e.target.value)}
      />
      <button type="submit" disabled={passcode.length === 0}>
        Create profile
      </button>
      <StatusLine status={status} />
    </form>
  );
}

function RenameProfile({ profile, onProfileChange }: Pick<Props, "profile" | "onProfileChange">) {
  const [name, setName] = useState(profile.name);
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    try {
      onProfileChange(await api.renameProfile(name));
      setStatus({ kind: "note", text: "Renamed." });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Name</h2>
      <label htmlFor="profile-name">Profile name</label>
      <input
        id="profile-name"
        type="text"
        autoComplete="off"
        maxLength={40}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <button type="submit">Rename</button>
      <StatusLine status={status} />
    </form>
  );
}

function ChangePasscode() {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    try {
      await api.changePasscode(current, next);
      setStatus({ kind: "note", text: "Passcode changed." });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    } finally {
      setCurrent("");
      setNext("");
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Passcode</h2>
      <label htmlFor="current-passcode">Current passcode</label>
      <input
        id="current-passcode"
        type="password"
        autoComplete="off"
        value={current}
        onChange={(e) => setCurrent(e.target.value)}
      />
      <label htmlFor="next-passcode">New passcode</label>
      <input
        id="next-passcode"
        type="password"
        autoComplete="off"
        value={next}
        onChange={(e) => setNext(e.target.value)}
      />
      <button type="submit" disabled={current.length === 0 || next.length === 0}>
        Change passcode
      </button>
      <StatusLine status={status} />
    </form>
  );
}

function DeleteProfile({ onLocked }: Pick<Props, "onLocked">) {
  const [passcode, setPasscode] = useState("");
  const [status, setStatus] = useState<Status>(null);

  async function submit(event: FormEvent) {
    event.preventDefault();
    try {
      await api.deleteCurrentProfile(passcode);
      onLocked();
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
      setPasscode("");
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Delete</h2>
      <p className="note">Permanently erases this profile and everything saved in it.</p>
      <label htmlFor="delete-passcode">Passcode to delete this profile</label>
      <input
        id="delete-passcode"
        type="password"
        autoComplete="off"
        value={passcode}
        onChange={(e) => setPasscode(e.target.value)}
      />
      <button type="submit" className="danger" disabled={passcode.length === 0}>
        Delete this profile
      </button>
      <StatusLine status={status} />
    </form>
  );
}

function SettingsForm() {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [status, setStatus] = useState<Status>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .getSettings()
      .then((loaded) => {
        if (!cancelled) setSettings(loaded);
      })
      .catch((e) => {
        if (!cancelled) setStatus({ kind: "error", text: errorMessage(e) });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (!settings) return <StatusLine status={status} />;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!settings) return;
    try {
      await api.setSettings(settings);
      setStatus({ kind: "note", text: "Settings saved." });
    } catch (e) {
      setStatus({ kind: "error", text: errorMessage(e) });
    }
  }

  return (
    <form onSubmit={submit}>
      <h2>Locking</h2>
      <label htmlFor="panic-hotkey">Panic key</label>
      <input
        id="panic-hotkey"
        type="text"
        autoComplete="off"
        value={settings.panic_hotkey}
        onChange={(e) => setSettings({ ...settings, panic_hotkey: e.target.value })}
      />
      <label htmlFor="idle-minutes">Lock after idle minutes (0 = never)</label>
      <input
        id="idle-minutes"
        type="number"
        min={0}
        max={720}
        value={Math.round(settings.idle_lock_secs / 60)}
        onChange={(e) =>
          setSettings({
            ...settings,
            idle_lock_secs: Math.max(0, Math.round(Number(e.target.value) || 0)) * 60,
          })
        }
      />
      <label className="check">
        <input
          type="checkbox"
          checked={settings.lock_on_minimize}
          onChange={(e) => setSettings({ ...settings, lock_on_minimize: e.target.checked })}
        />
        Lock when minimised
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={settings.lock_on_os_lock}
          onChange={(e) => setSettings({ ...settings, lock_on_os_lock: e.target.checked })}
        />
        Lock when Windows locks or sleeps
      </label>
      <button type="submit">Save settings</button>
      <StatusLine status={status} />
    </form>
  );
}

export default function Home({ profile, onProfileChange, onLocked }: Props) {
  async function lock() {
    await api.lock();
    onLocked();
  }

  return (
    <main>
      <div className="row">
        <h1 style={{ flex: 1 }}>{profile.name}</h1>
        <button type="button" onClick={() => void lock()} style={{ marginTop: 0 }}>
          Lock
        </button>
      </div>
      {profile.ephemeral && (
        <p className="note">
          Ephemeral session. Nothing from this session is kept after you lock or close the app.
        </p>
      )}
      <CreateProfile />
      {!profile.ephemeral && (
        <>
          <RenameProfile profile={profile} onProfileChange={onProfileChange} />
          <ChangePasscode />
          <DeleteProfile onLocked={onLocked} />
        </>
      )}
      <SettingsForm />
    </main>
  );
}
```

Run: `pnpm test`
Expect: the 7 Home tests pass.

- [ ] **Step 6: Replace App and its test**

Replace `src/App.test.tsx`:

```tsx
import { act, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api } from "./api";

let lockedHandler: (() => void) | undefined;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_event: string, handler: () => void) => {
    lockedHandler = handler;
    return () => {};
  }),
}));

vi.mock("./api", async () => {
  const actual = await vi.importActual<typeof import("./api")>("./api");
  return {
    ...actual,
    api: {
      sessionStatus: vi.fn(),
      getSettings: vi.fn(),
    },
  };
});

const mocked = vi.mocked(api);
const profile = { id: "a".repeat(32), name: "Notes", ephemeral: false };

beforeEach(() => {
  vi.clearAllMocks();
  lockedHandler = undefined;
  mocked.getSettings.mockResolvedValue({
    panic_hotkey: "Ctrl+Shift+F12",
    idle_lock_secs: 300,
    lock_on_minimize: true,
    lock_on_os_lock: true,
  });
});

test("shows the launch screen when no session is open", async () => {
  mocked.sessionStatus.mockResolvedValue(null);
  render(<App />);
  expect(await screen.findByLabelText("Passcode")).toBeInTheDocument();
});

test("resumes an open session, then returns to launch when the backend locks", async () => {
  mocked.sessionStatus.mockResolvedValue(profile);
  render(<App />);
  expect(await screen.findByRole("heading", { name: "Notes" })).toBeInTheDocument();
  act(() => lockedHandler?.());
  expect(await screen.findByLabelText("Passcode")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Notes" })).not.toBeInTheDocument();
});
```

Run: `pnpm test`
Expect: the 2 App tests FAIL (App still renders the placeholder heading only).

Replace `src/App.tsx`:

```tsx
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, type ProfileInfo } from "./api";
import Launch from "./screens/Launch";
import Home from "./screens/Home";

export default function App() {
  const [ready, setReady] = useState(false);
  const [profile, setProfile] = useState<ProfileInfo | null>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .sessionStatus()
      .then((info) => {
        if (!cancelled) setProfile(info);
      })
      .catch(() => {
        if (!cancelled) setProfile(null);
      })
      .finally(() => {
        if (!cancelled) setReady(true);
      });
    const unlisten = listen("session-locked", () => setProfile(null));
    return () => {
      cancelled = true;
      void unlisten.then((stop) => stop());
    };
  }, []);

  if (!ready) return null;
  if (!profile) return <Launch onUnlocked={setProfile} />;
  return (
    <Home
      key={profile.id}
      profile={profile}
      onProfileChange={setProfile}
      onLocked={() => setProfile(null)}
    />
  );
}
```

- [ ] **Step 7: Run all frontend tests and the type check**

Run: `pnpm test`
Expect: 15 passed (Launch 6, Home 7, App 2).

Run: `pnpm build`
Expect: no TypeScript errors; `dist/` is produced.

- [ ] **Step 8: Commit**

```powershell
git add -A; git commit -m "Add launch and home screens with profile and lock settings"
```

---

### Task 9: End-to-end verification on the real app

**Files:**
- Create: `docs/verification/2026-12-02-vault-core.md` (the filled-in checklist below)

**Interfaces:**
- Consumes: everything above. Produces: a release build and a recorded result per check.

- [ ] **Step 1: Run every automated test**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Run: `pnpm test`
Expect: all pass. Record the counts.

- [ ] **Step 2: Build the release app**

Run: `pnpm tauri build`
Expect: an installer under `src-tauri/target/release/bundle/nsis/` and
`src-tauri/target/release/slate.exe`. Run `slate.exe` directly for the checks below.

- [ ] **Step 3: Walk the checklist and record pass/fail for each line**

Create `docs/verification/2026-12-02-vault-core.md` with one line per check and its result:

1. First launch shows a passcode field, "Ephemeral session", and "Reset everything…" only.
2. Any passcode on first launch is rejected with "Incorrect passcode."; the second wrong
   attempt takes visibly longer than the first.
3. "Ephemeral session" opens Home with the ephemeral note; rename, passcode and delete
   sections are absent.
4. Create a profile with passcode `test-one`, lock, enter `test-one`: Home shows a name from
   the neutral list. Unlock takes under two seconds.
5. Create a second profile `test-two`. Each passcode opens its own profile; neither screen
   mentions the other profile.
6. Creating a third profile with `test-one` reports "Choose a different passcode."
7. Rename the profile, lock, unlock: the new name is shown.
8. Change passcode: the old one is rejected, the new one opens the same profile.
9. Panic key `Ctrl+Shift+F12` from Home: window vanishes from screen and taskbar. Press again:
   window returns on the launch screen.
10. Minimise from Home, restore: launch screen.
11. Set idle to 1 minute, save, leave the machine untouched for 70 seconds: launch screen.
12. `Win+L`, sign back in: launch screen.
13. Snipping Tool capture of the window (`Win+Shift+S`): the Slate window area is black.
14. Right-click the taskbar icon: no recent items or jump list entries.
15. In `%LOCALAPPDATA%\app.slate.desktop\data\profiles\`, folder names are 32 hex characters.
    Open `library.db` in a text editor: no readable text, and it does not start with
    `SQLite format 3`. `header.json` contains only `version`, `salt`, `kdf`, `nonce`,
    `wrapped_key`.
16. Start an ephemeral session, confirm a folder appears under `data\ephemeral\`, close the
    app with the window X: the folder is gone.
17. Delete a profile with its passcode: back on launch; its folder is gone; its passcode is
    rejected.
18. "Reset everything…" then typing `RESET`: `data\profiles` is gone; all passcodes rejected.
19. Task Manager, app idle on the launch screen: record total memory of `slate.exe` plus its
    `msedgewebview2.exe` children.

- [ ] **Step 4: Fix anything that failed**

For each failed check, use the `systematic-debugging` skill, add a failing automated test
where one is possible, fix, and re-run that check. Do not mark the task done with a failed
check; report it instead.

- [ ] **Step 5: Commit**

```powershell
git add -A; git commit -m "Record vault core verification results"
```

---

## Deferred to later pieces (deliberately not in this plan)

- **Idle lock during video playback.** Idle is measured as "no keyboard or mouse input", so a
  long video would trigger it. Piece 2 must add an idle-lock inhibit while media is playing.
- **Closing browser tabs and pausing downloads on lock.** Pieces 2 and 3 subscribe to the
  `session-locked` event emitted by `lockwatch::lock_app`.
- **Saved logins.** Piece 2 uses `Session::subkey("slate/cookies/v1")`.
- **Library tables.** Piece 4 adds its tables to the same `library.db`.

## Open questions for the user

1. **Panic key default** is `Ctrl+Shift+F12`. Changeable in settings; say if you want a
   different default.
2. **Locking an ephemeral session ends it.** The panic key, idle lock and minimise all discard
   an ephemeral session, because keeping it would mean keeping its key in memory while locked.
   If you would rather ephemeral sessions ignore auto-lock and only end on close, that is a
   small change in `lockwatch::lock_app`.
