# Auto-updates for the desktop app

Status: built and switched off. Slate makes no request for updates until they are turned on.

## What is in place

- **The installer.** `pnpm tauri build` makes `Slate_<version>_x64-setup.exe` (NSIS, installs for
  the current user, no admin prompt). Installing over an older version keeps the profiles: they
  live in the app's local data folder, which the installer does not touch.
- **Release workflow.** `.github/workflows/release.yml` runs on a `v*` tag. It checks the tag
  matches `version` in `src-tauri/tauri.conf.json`, builds the installer on Windows and attaches
  it to a draft pre-release for that tag.
- **The updater.** `tauri-plugin-updater` is in the desktop build. `src-tauri/src/updates.rs` has
  `update_status`, `update_check` and `update_install`, all behind `ENABLED = false`. Install
  downloads the new installer, checks its signature, locks the vault, then runs the installer
  (passive mode: a progress bar, no questions) and Slate opens again.
- **Settings → About** shows the version. With updates on it has Check for updates and
  Install <version>.
- **The signing key.** Made on 2026-12-04, kept outside the repository:
  - private: `C:\Users\Mark\.tauri\slate-updater.key` (no password)
  - public: `C:\Users\Mark\.tauri\slate-updater.key.pub`, also in `tauri.conf.json`
    → `plugins.updater.pubkey`

  Every update must be signed with this key, or installed apps refuse it. **Back up the private
  key.** If it is lost, apps already installed can never update again; everyone would have to
  install a new version by hand. If it leaks, anyone could sign an update installed apps accept.

## Why it is off

The repository is private. An installed app cannot download from a private repository's
releases without a GitHub token, and a token inside the app would be readable by anyone who has
a copy. Updates need a public place to fetch from.

The planned place is a public repository holding only releases,
`m-de-graaff/slate-releases`: the code stays private, the installers are public. The endpoint
in `tauri.conf.json` already points there:
`https://github.com/m-de-graaff/slate-releases/releases/latest/download/latest.json`.

## Turning updates on

1. Make the public repository `m-de-graaff/slate-releases` (empty, with a README is fine).
2. Add the signing key to this repository's secrets:

   ```powershell
   Get-Content -Raw "$env:USERPROFILE\.tauri\slate-updater.key" | gh secret set TAURI_SIGNING_PRIVATE_KEY --repo m-de-graaff/slate
   ```

   With it, the release workflow signs the installer and attaches `latest.json`.
3. Let the workflow publish to the releases repository: make a fine-grained token with
   Contents: read and write on `slate-releases` only, save it as the secret
   `RELEASES_TOKEN`, and in `release.yml` give `tauri-action` `owner: m-de-graaff`,
   `repo: slate-releases` and `GITHUB_TOKEN: ${{ secrets.RELEASES_TOKEN }}`.
4. Set `ENABLED = true` in `src-tauri/src/updates.rs`.
5. Bump `version` in `src-tauri/tauri.conf.json` and `package.json`, commit, tag `v<version>`,
   push the tag. Look over the draft release and publish it: only a published release is
   "latest", so only then do apps see it.

Versions installed before step 4 have no updater switched on. They update once by hand
(run the new installer); from then on they update themselves.

## Later, if wanted

- Check on start (once a day at most) and show a quiet note in the sidebar, instead of only
  from Settings. Still a request to GitHub each time, so it should be a setting.
- Sign the installer itself (Authenticode) so Windows SmartScreen stops warning. Needs a
  code-signing certificate, which costs money.
