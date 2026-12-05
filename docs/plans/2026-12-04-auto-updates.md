# Auto-updates for the desktop app

Status: on since 0.2.0. Slate asks for a newer version only when Check for updates is pressed
in Settings → About, never on its own.

## What is in place

- **The installer.** `pnpm tauri build` makes `Slate_<version>_x64-setup.exe` (NSIS, installs for
  the current user, no admin prompt). Installing over an older version keeps the profiles: they
  live in the app's local data folder, which the installer does not touch.
- **Release workflow.** `.github/workflows/release.yml` runs on a `v*` tag. It checks the tag
  matches `version` in `src-tauri/tauri.conf.json`, builds the installer on Windows and attaches
  it to a draft release for that tag.
- **The updater.** `tauri-plugin-updater` is in the desktop build. `src-tauri/src/updates.rs` has
  `update_status`, `update_check` and `update_install`, behind `ENABLED`. Install
  downloads the new installer, checks its signature, locks the vault, then runs the installer
  (passive mode: a progress bar, no questions) and Slate opens again.
- **Settings → About** shows the version, Check for updates and, when there is one,
  Install <version>.
- **The signing key.** Made on 2026-12-04, kept outside the repository:
  - private: `C:\Users\Mark\.tauri\slate-updater.key` (no password)
  - public: `C:\Users\Mark\.tauri\slate-updater.key.pub`, also in `tauri.conf.json`
    → `plugins.updater.pubkey`

  Every update must be signed with this key, or installed apps refuse it. **Back up the private
  key.** If it is lost, apps already installed can never update again; everyone would have to
  install a new version by hand. If it leaks, anyone could sign an update installed apps accept.

## Where updates come from

The repository is public since 2026-12-05, so installed apps read its own releases. The
endpoint in `tauri.conf.json` is
`https://github.com/m-de-graaff/slate/releases/latest/download/latest.json`. "Latest" is the
newest release that is published and not a pre-release: a draft or a pre-release is never
offered to installed apps.

The signing key is the repository secret `TAURI_SIGNING_PRIVATE_KEY`, set from the key file:

```powershell
Get-Content -Raw "$env:USERPROFILE\.tauri\slate-updater.key" | gh secret set TAURI_SIGNING_PRIVATE_KEY --repo m-de-graaff/slate
```

## Making a release

1. Bump `version` in `src-tauri/tauri.conf.json`, `package.json` and `src-tauri/Cargo.toml`,
   and merge that to `main`.
2. Tag that commit `v<version>` and push the tag. The workflow builds the installer, signs it
   and makes a draft release with `Slate_<version>_x64-setup.exe`, its `.sig` and
   `latest.json`.
3. Look the draft over (all three files are there; `latest.json` names this version), then
   publish it. From then on Check for updates in an older Slate offers it.

Version 0.1.0 was built with updates off. It updates once by hand, by running a newer
installer; from 0.2.0 on Slate updates itself.

## Later, if wanted

- Check on start (once a day at most) and show a quiet note in the sidebar, instead of only
  from Settings. Still a request to GitHub each time, so it should be a setting.
- Sign the installer itself (Authenticode) so Windows SmartScreen stops warning. Needs a
  code-signing certificate, which costs money.
