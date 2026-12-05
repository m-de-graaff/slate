//! Extensions: `.slate` packages that add to the app, kept in the profile's encrypted
//! database so that a locked profile shows nothing of what is installed.
//!
//! A package is a zip with a `manifest.json`, the pages it adds and their files. This module
//! reads and checks packages, keeps them, and answers what an extension may do. It runs
//! nothing: pages run in a sandboxed frame of the app's window, and every request they make is
//! checked here against the permissions the user approved. See
//! `docs/plans/2026-12-04-extensions.md`.

use std::collections::BTreeSet;
use std::io::{Cursor, Read};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The manifest format this version reads.
pub const MANIFEST_VERSION: u32 = 1;
/// The most a package may weigh, zipped.
pub const MAX_PACKAGE: usize = 32 * 1024 * 1024;
/// The most its files may weigh unzipped, all together.
const MAX_UNZIPPED: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 400;
/// The most one stored value may weigh, and all of one extension's.
const MAX_VALUE: usize = 8 * 1024 * 1024;
const MAX_STORED: i64 = 64 * 1024 * 1024;
const MAX_KEY: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum ExtError {
    #[error("not an extension package")]
    NotAPackage,
    #[error("the package is too large")]
    TooLarge,
    #[error("bad manifest: {0}")]
    BadManifest(String),
    #[error("made for a newer version of the app")]
    Newer,
    #[error("needs extension {0}")]
    Missing(String),
    #[error("extension {0} needs it")]
    Needed(String),
    #[error("not installed")]
    NotInstalled,
    #[error("not allowed: {0}")]
    NotAllowed(String),
    #[error("the extension's storage is full")]
    Full,
    #[error("db: {0}")]
    Db(#[from] rusqlite::Error),
}

/// One thing an extension may do, as its manifest writes it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    /// `net:<host>`: fetch from that site, through the app's proxy.
    Net(String),
    /// `cookies:<host>`: send requests with the sign-in the app's browser holds there.
    Cookies(String),
    /// `storage`: its own encrypted storage.
    Storage,
    /// `bluetooth`: find and talk to Bluetooth devices near this computer.
    Bluetooth,
    /// `video-clock`: which video is playing in front, and where in it.
    VideoClock,
    /// `local-socket`: talk to a program on this computer over a web socket.
    LocalSocket,
    /// `stored-scripts`: the scripts this profile keeps for its videos and pages.
    StoredScripts,
    /// `files:<ext>`: read files of that kind in folders the user names.
    Files(String),
}

impl Permission {
    pub fn parse(text: &str) -> Option<Self> {
        match text.split_once(':') {
            None if text == "storage" => Some(Self::Storage),
            None if text == "bluetooth" => Some(Self::Bluetooth),
            None if text == "video-clock" => Some(Self::VideoClock),
            None if text == "local-socket" => Some(Self::LocalSocket),
            None if text == "stored-scripts" => Some(Self::StoredScripts),
            Some(("files", ext)) if !ext.is_empty() && ext.len() <= 16 && ext.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) => Some(Self::Files(ext.to_string())),
            Some(("net", host)) if is_host(host) => Some(Self::Net(host.to_string())),
            Some(("cookies", host)) if is_host(host) => Some(Self::Cookies(host.to_string())),
            _ => None,
        }
    }

    /// What the install screen says it allows.
    pub fn describe(&self) -> String {
        match self {
            Self::Net(host) => format!("Connect to {host}"),
            Self::Cookies(host) => format!("Act as you on {host}, with your sign-in there"),
            Self::Storage => "Keep its own data in this profile".to_string(),
            Self::Bluetooth => "Find and control Bluetooth devices near this computer".to_string(),
            Self::VideoClock => "See which video you are watching, on which page, and where in it you are".to_string(),
            Self::LocalSocket => "Talk to other programs running on this computer".to_string(),
            Self::StoredScripts => "Read and change the scripts kept for your videos and pages".to_string(),
            Self::Files(ext) => format!("Read .{ext} files in folders you name in its settings"),
        }
    }
}

/// A site's name as a permission may write it: lower case, with a dot, never an address made
/// of numbers (so nothing on the user's own network).
pub fn is_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        && labels.last().is_some_and(|top| top.chars().any(|c| c.is_ascii_lowercase()))
        && !host.ends_with(".localhost")
}

/// Where a page of an extension runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum On {
    Desktop,
    Mobile,
    Both,
}

impl On {
    pub fn desktop(self) -> bool {
        self != On::Mobile
    }

    pub fn mobile(self) -> bool {
        self != On::Desktop
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// An HTML file in the package.
    pub file: String,
    pub on: On,
}

/// The pages an extension adds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entries {
    /// Runs unseen for as long as the profile is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Entry>,
    /// Opened from the Extensions area of the sidebar, in place of the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<Entry>,
    /// Shown under the extension in Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Entry>,
    /// A bar under the toolbar, opened by a button the toolbar gets for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<Entry>,
    /// A strip under the video in the app's own player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// The manifest format; see `MANIFEST_VERSION`.
    pub manifest: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// An SVG or PNG file in the package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Extensions that must be installed first, and whose offers this one may call.
    #[serde(default)]
    pub needs: Vec<String>,
    /// What it offers to the app, by kind: "scripts".
    #[serde(default)]
    pub provides: Vec<String>,
    /// The kinds of offer it may ask every extension that provides them for: "scripts".
    #[serde(default)]
    pub uses: Vec<String>,
    #[serde(default)]
    pub entries: Entries,
}

impl Manifest {
    pub fn permissions(&self) -> BTreeSet<Permission> {
        self.permissions.iter().filter_map(|p| Permission::parse(p)).collect()
    }

    pub fn allows(&self, permission: &Permission) -> bool {
        self.permissions().contains(permission)
    }

    fn entry_files(&self) -> impl Iterator<Item = &Entry> {
        [&self.entries.background, &self.entries.view, &self.entries.settings, &self.entries.bar, &self.entries.player].into_iter().flatten()
    }
}

/// An extension's id: what its files are served under and what others name it by.
pub fn is_id(id: &str) -> bool {
    (2..=40).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && !id.ends_with('-')
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A file's path inside a package: forward slashes, no way out of the package.
pub fn is_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 200
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })
}

fn bad(why: impl Into<String>) -> ExtError {
    ExtError::BadManifest(why.into())
}

/// Reads and checks a manifest. Unknown permissions are refused, not skipped: an extension
/// that asks for more than this version knows cannot be approved by what the screen shows.
pub fn parse_manifest(json: &str) -> Result<Manifest, ExtError> {
    #[derive(Deserialize)]
    struct Version {
        manifest: u32,
    }
    let version: Version = serde_json::from_str(json).map_err(|e| bad(e.to_string()))?;
    if version.manifest > MANIFEST_VERSION {
        return Err(ExtError::Newer);
    }
    if version.manifest == 0 {
        return Err(bad("manifest version"));
    }
    let manifest: Manifest = serde_json::from_str(json).map_err(|e| bad(e.to_string()))?;
    if !is_id(&manifest.id) {
        return Err(bad("id"));
    }
    let shown = |text: &str, max: usize| !text.trim().is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control);
    if !shown(&manifest.name, 40) {
        return Err(bad("name"));
    }
    if manifest.version.is_empty() || manifest.version.len() > 20 || !manifest.version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
        return Err(bad("version"));
    }
    if manifest.description.chars().count() > 200 || manifest.description.chars().any(char::is_control) {
        return Err(bad("description"));
    }
    if manifest.permissions.len() > 50 {
        return Err(bad("permissions"));
    }
    if let Some(unknown) = manifest.permissions.iter().find(|p| Permission::parse(p).is_none()) {
        return Err(bad(format!("permission {unknown}")));
    }
    if manifest.needs.len() > 20 || manifest.needs.iter().any(|id| !is_id(id) || *id == manifest.id) {
        return Err(bad("needs"));
    }
    let kind = |k: &String| (1..=40).contains(&k.len()) && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if manifest.uses.len() > 20 || !manifest.uses.iter().all(kind) {
        return Err(bad("uses"));
    }
    if manifest.provides.len() > 20 || !manifest.provides.iter().all(kind) {
        return Err(bad("provides"));
    }
    if manifest.entry_files().any(|entry| !is_path(&entry.file) || !entry.file.ends_with(".html")) {
        return Err(bad("entries"));
    }
    if manifest.icon.as_deref().is_some_and(|icon| !is_path(icon) || !(icon.ends_with(".svg") || icon.ends_with(".png"))) {
        return Err(bad("icon"));
    }
    Ok(manifest)
}

/// A package read and checked, not yet installed.
#[derive(Clone, Debug)]
pub struct Package {
    pub manifest: Manifest,
    /// Every file but the manifest, by path.
    pub files: Vec<(String, Vec<u8>)>,
    /// Of the package as it was given, in hex.
    pub sha256: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The files of a zip, by path, within the limits. Folders are skipped; a path that could
/// leave the package refuses the lot.
fn unzip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ExtError> {
    if bytes.len() > MAX_PACKAGE {
        return Err(ExtError::TooLarge);
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| ExtError::NotAPackage)?;
    if archive.len() > MAX_FILES {
        return Err(ExtError::TooLarge);
    }
    let mut files = Vec::new();
    let mut left = MAX_UNZIPPED;
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(|_| ExtError::NotAPackage)?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_string();
        if !is_path(&name) || files.iter().any(|(known, _)| *known == name) {
            return Err(ExtError::NotAPackage);
        }
        // The size a zip claims is not to be believed: read no more than is left.
        let mut body = Vec::new();
        file.take(left + 1).read_to_end(&mut body).map_err(|_| ExtError::NotAPackage)?;
        if body.len() as u64 > left {
            return Err(ExtError::TooLarge);
        }
        left -= body.len() as u64;
        files.push((name, body));
    }
    Ok(files)
}

/// Reads a `.slate` package.
pub fn read_package(bytes: &[u8]) -> Result<Package, ExtError> {
    let mut files = unzip(bytes)?;
    let at = files.iter().position(|(name, _)| name == "manifest.json").ok_or(ExtError::NotAPackage)?;
    let (_, manifest) = files.remove(at);
    let manifest = parse_manifest(std::str::from_utf8(&manifest).map_err(|_| bad("not text"))?)?;
    let has = |path: &str| files.iter().any(|(name, _)| name == path);
    if let Some(missing) = manifest.entry_files().map(|e| e.file.as_str()).chain(manifest.icon.as_deref()).find(|path| !has(path)) {
        return Err(bad(format!("{missing} is not in the package")));
    }
    Ok(Package { manifest, files, sha256: sha256_hex(bytes) })
}

#[derive(Deserialize)]
struct MarketList {
    marketplace: u32,
    extensions: Vec<MarketItem>,
}

#[derive(Deserialize)]
struct MarketItem {
    id: String,
    file: String,
    sha256: String,
}

/// Reads a `marketplace.slate`: several packages and a list of them with their hashes. A
/// package whose hash or id is not what the list says refuses the lot. Ordered so that each
/// comes after the ones it needs, as far as they are in the list.
pub fn read_marketplace(bytes: &[u8]) -> Result<Vec<Package>, ExtError> {
    let files = unzip(bytes)?;
    let list = files.iter().find(|(name, _)| name == "marketplace.json").ok_or(ExtError::NotAPackage)?;
    let list: MarketList = serde_json::from_slice(&list.1).map_err(|e| bad(e.to_string()))?;
    if list.marketplace > MANIFEST_VERSION {
        return Err(ExtError::Newer);
    }
    let mut packages = Vec::new();
    for item in &list.extensions {
        let (_, body) = files.iter().find(|(name, _)| *name == item.file).ok_or_else(|| bad(format!("{} is not in the marketplace", item.file)))?;
        let package = read_package(body)?;
        if package.sha256 != item.sha256.to_ascii_lowercase() || package.manifest.id != item.id {
            return Err(bad(format!("{} is not what the list says", item.file)));
        }
        if packages.iter().any(|known: &Package| known.manifest.id == package.manifest.id) {
            return Err(bad(format!("{} is listed twice", item.id)));
        }
        packages.push(package);
    }
    // Needed ones first. A cycle leaves the rest in the order given; installing then says
    // which is missing.
    let mut ordered: Vec<Package> = Vec::new();
    while !packages.is_empty() {
        let ready = packages.iter().position(|p| p.manifest.needs.iter().all(|need| !packages.iter().any(|other| other.manifest.id == *need)));
        match ready {
            Some(at) => ordered.push(packages.remove(at)),
            None => {
                ordered.append(&mut packages);
            }
        }
    }
    Ok(ordered)
}

/// True if `bytes` is a marketplace, not a single extension.
pub fn is_marketplace(bytes: &[u8]) -> bool {
    zip::ZipArchive::new(Cursor::new(bytes)).is_ok_and(|archive| archive.file_names().any(|name| name == "marketplace.json"))
}

pub fn init(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS extensions (
            id TEXT PRIMARY KEY,
            manifest TEXT NOT NULL,
            enabled INTEGER NOT NULL,
            source TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            installed_at INTEGER NOT NULL
        ) STRICT;
        CREATE TABLE IF NOT EXISTS extension_files (
            extension TEXT NOT NULL,
            path TEXT NOT NULL,
            body BLOB NOT NULL,
            PRIMARY KEY (extension, path)
        ) STRICT;
        CREATE TABLE IF NOT EXISTS extension_data (
            extension TEXT NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (extension, key)
        ) STRICT;",
    )
}

/// An installed extension.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Installed {
    pub manifest: Manifest,
    pub enabled: bool,
    /// Where it came from: "file", or the address it was fetched from.
    pub source: String,
    pub sha256: String,
    pub installed_at: i64,
}

fn installed(row: &rusqlite::Row) -> rusqlite::Result<Option<Installed>> {
    let manifest: String = row.get(0)?;
    // One kept by a later version of the app, which this one cannot read, is left alone.
    let Ok(manifest) = parse_manifest(&manifest) else { return Ok(None) };
    Ok(Some(Installed { manifest, enabled: row.get::<_, i64>(1)? != 0, source: row.get(2)?, sha256: row.get(3)?, installed_at: row.get(4)? }))
}

const COLUMNS: &str = "manifest, enabled, source, sha256, installed_at";

/// Every installed extension, oldest first.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Installed>> {
    let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM extensions ORDER BY installed_at, id"))?;
    let rows = statement.query_map([], installed)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().flatten().collect())
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<Installed>> {
    Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM extensions WHERE id = ?1"), [id], installed).optional()?.flatten())
}

/// The extension `id` if it is installed and switched on.
pub fn running(conn: &Connection, id: &str) -> Result<Installed, ExtError> {
    get(conn, id)?.filter(|ext| ext.enabled).ok_or(ExtError::NotInstalled)
}

/// What installing `package` would change, for the user to approve.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    /// The version installed now, if it is.
    pub from: Option<String>,
    /// Permissions it asks for, in words; `added` marks those the installed version lacks.
    pub permissions: Vec<Asked>,
    /// Extensions it needs that are not installed.
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Asked {
    pub permission: String,
    pub says: String,
    pub added: bool,
}

pub fn change(conn: &Connection, manifest: &Manifest) -> rusqlite::Result<Change> {
    let current = get(conn, &manifest.id)?;
    let held = current.as_ref().map(|ext| ext.manifest.permissions()).unwrap_or_default();
    let permissions = manifest
        .permissions()
        .into_iter()
        .map(|p| Asked {
            permission: match &p {
                Permission::Net(host) => format!("net:{host}"),
                Permission::Cookies(host) => format!("cookies:{host}"),
                Permission::Storage => "storage".to_string(),
                Permission::Bluetooth => "bluetooth".to_string(),
                Permission::VideoClock => "video-clock".to_string(),
                Permission::LocalSocket => "local-socket".to_string(),
                Permission::StoredScripts => "stored-scripts".to_string(),
                Permission::Files(ext) => format!("files:{ext}"),
            },
            says: p.describe(),
            added: current.is_some() && !held.contains(&p),
        })
        .collect();
    let mut missing = Vec::new();
    for need in &manifest.needs {
        if get(conn, need)?.is_none() {
            missing.push(need.clone());
        }
    }
    Ok(Change { from: current.map(|ext| ext.manifest.version), permissions, missing })
}

/// Installs `package`, or replaces the version installed. What the extension stored is kept,
/// and so is whether it was switched on.
pub fn install(conn: &Connection, package: &Package, source: &str, now: i64) -> Result<Installed, ExtError> {
    let id = &package.manifest.id;
    for need in &package.manifest.needs {
        if get(conn, need)?.is_none() {
            return Err(ExtError::Missing(need.clone()));
        }
    }
    let manifest = serde_json::to_string(&package.manifest).map_err(|e| bad(e.to_string()))?;
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO extensions (id, manifest, enabled, source, sha256, installed_at) VALUES (?1, ?2, 1, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET manifest = excluded.manifest, source = excluded.source, sha256 = excluded.sha256",
        params![id, manifest, source, package.sha256, now],
    )?;
    tx.execute("DELETE FROM extension_files WHERE extension = ?1", [id])?;
    for (path, body) in &package.files {
        tx.execute("INSERT INTO extension_files (extension, path, body) VALUES (?1, ?2, ?3)", params![id, path, body])?;
    }
    tx.commit()?;
    get(conn, id)?.ok_or(ExtError::NotInstalled)
}

/// Removes an extension and everything it stored. Refused while another needs it.
pub fn remove(conn: &Connection, id: &str) -> Result<(), ExtError> {
    if let Some(by) = list(conn)?.into_iter().find(|ext| ext.manifest.needs.iter().any(|need| need == id)) {
        return Err(ExtError::Needed(by.manifest.id));
    }
    let tx = conn.unchecked_transaction()?;
    let removed = tx.execute("DELETE FROM extensions WHERE id = ?1", [id])?;
    tx.execute("DELETE FROM extension_files WHERE extension = ?1", [id])?;
    tx.execute("DELETE FROM extension_data WHERE extension = ?1", [id])?;
    tx.commit()?;
    if removed == 0 {
        return Err(ExtError::NotInstalled);
    }
    Ok(())
}

pub fn set_enabled(conn: &Connection, id: &str, enabled: bool) -> Result<(), ExtError> {
    match conn.execute("UPDATE extensions SET enabled = ?2 WHERE id = ?1", params![id, enabled as i64])? {
        0 => Err(ExtError::NotInstalled),
        _ => Ok(()),
    }
}

/// A file of extension `id`.
pub fn file(conn: &Connection, id: &str, path: &str) -> rusqlite::Result<Option<Vec<u8>>> {
    conn.query_row("SELECT body FROM extension_files WHERE extension = ?1 AND path = ?2", [id, path], |row| row.get(0)).optional()
}

/// What a file is served as, by its name. Anything unknown is served as bytes to download,
/// never as something a frame would run.
pub fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn storing(conn: &Connection, id: &str) -> Result<(), ExtError> {
    let ext = running(conn, id)?;
    if !ext.manifest.allows(&Permission::Storage) {
        return Err(ExtError::NotAllowed("storage".to_string()));
    }
    Ok(())
}

pub fn data_get(conn: &Connection, id: &str, key: &str) -> Result<Option<String>, ExtError> {
    storing(conn, id)?;
    Ok(conn.query_row("SELECT value FROM extension_data WHERE extension = ?1 AND key = ?2", [id, key], |row| row.get(0)).optional()?)
}

pub fn data_set(conn: &Connection, id: &str, key: &str, value: &str) -> Result<(), ExtError> {
    storing(conn, id)?;
    if key.is_empty() || key.len() > MAX_KEY || value.len() > MAX_VALUE {
        return Err(ExtError::Full);
    }
    let others: i64 = conn.query_row("SELECT COALESCE(SUM(LENGTH(value)), 0) FROM extension_data WHERE extension = ?1 AND key != ?2", [id, key], |row| row.get(0))?;
    if others + value.len() as i64 > MAX_STORED {
        return Err(ExtError::Full);
    }
    conn.execute(
        "INSERT INTO extension_data (extension, key, value) VALUES (?1, ?2, ?3)
         ON CONFLICT(extension, key) DO UPDATE SET value = excluded.value",
        [id, key, value],
    )?;
    Ok(())
}

pub fn data_remove(conn: &Connection, id: &str, key: &str) -> Result<(), ExtError> {
    storing(conn, id)?;
    conn.execute("DELETE FROM extension_data WHERE extension = ?1 AND key = ?2", [id, key])?;
    Ok(())
}

pub fn data_keys(conn: &Connection, id: &str) -> Result<Vec<String>, ExtError> {
    storing(conn, id)?;
    let mut statement = conn.prepare("SELECT key FROM extension_data WHERE extension = ?1 ORDER BY key")?;
    let keys = statement.query_map([id], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(keys)
}

/// The host of an https address an extension asked for, if it may reach it: it holds
/// `net:<host>` for exactly that host. Anything but https on the usual port is refused.
pub fn net_host(manifest: &Manifest, url: &str) -> Result<String, ExtError> {
    let refused = || ExtError::NotAllowed(format!("net: {}", url.chars().take(80).collect::<String>()));
    let rest = url.strip_prefix("https://").ok_or_else(refused)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // No user names, no ports, no upper case to slip past the comparison.
    if !is_host(authority) || !manifest.allows(&Permission::Net(authority.to_string())) {
        return Err(refused());
    }
    Ok(authority.to_string())
}

/// Builds a package, for tests here and in the app.
pub fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in files {
        let _ = writer.start_file(*name, zip::write::SimpleFileOptions::default());
        let _ = writer.write_all(body);
    }
    writer.finish().map(Cursor::into_inner).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        conn
    }

    fn manifest(id: &str, permissions: &[&str], needs: &[&str]) -> String {
        serde_json::json!({
            "manifest": 1, "id": id, "name": "Test", "version": "1.0.0",
            "permissions": permissions, "needs": needs,
            "entries": { "background": { "file": "background.html", "on": "desktop" } }
        })
        .to_string()
    }

    fn package(id: &str, permissions: &[&str], needs: &[&str]) -> Package {
        let manifest = manifest(id, permissions, needs);
        read_package(&pack(&[("manifest.json", manifest.as_bytes()), ("background.html", b"<p>hi</p>"), ("lib/a.js", b"1")])).unwrap()
    }

    #[test]
    fn permissions_are_read_strictly() {
        assert_eq!(Permission::parse("storage"), Some(Permission::Storage));
        assert_eq!(Permission::parse("net:faptap.net"), Some(Permission::Net("faptap.net".into())));
        assert_eq!(Permission::parse("cookies:discuss.eroscripts.com"), Some(Permission::Cookies("discuss.eroscripts.com".into())));
        for refused in ["net:", "net:*", "net:*.example.com", "net:Example.com", "net:localhost", "net:192.168.1.1", "net:a.localhost", "net:example.com:8080", "net:example.com/path", "net:user@example.com", "files", "storage:all", "page-script:example.com"] {
            assert_eq!(Permission::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_manifest_with_a_permission_this_version_does_not_know_is_refused() {
        assert!(parse_manifest(&manifest("probe", &["storage"], &[])).is_ok());
        assert!(parse_manifest(&manifest("probe", &["bluetooth", "video-clock", "local-socket", "stored-scripts", "files:funscript"], &[])).is_ok());
        assert!(matches!(parse_manifest(&manifest("probe", &["storage", "telepathy"], &[])), Err(ExtError::BadManifest(_))));
        assert!(matches!(parse_manifest(&manifest("probe", &["files:../x"], &[])), Err(ExtError::BadManifest(_))));
    }

    #[test]
    fn a_manifest_from_a_newer_format_says_so() {
        let newer = r#"{ "manifest": 2, "id": "probe", "name": "x", "version": "1", "future": true }"#;
        assert!(matches!(parse_manifest(newer), Err(ExtError::Newer)));
    }

    #[test]
    fn ids_and_paths_cannot_leave_their_place() {
        for id in ["a", "_slate", "Probe", "../x", "probe-", "9lives", "a b"] {
            assert!(!is_id(id), "{id}");
        }
        assert!(is_id("script-finder"));
        for path in ["../a.js", "a/../b.js", "/a.js", "a//b.js", "a\\b.js", "", "a/./b", "c:/x"] {
            assert!(!is_path(path), "{path}");
        }
        assert!(is_path("lib/a-b_c.min.js"));
    }

    #[test]
    fn a_package_must_hold_what_its_manifest_names() {
        let m = manifest("probe", &[], &[]);
        assert!(matches!(read_package(&pack(&[("manifest.json", m.as_bytes())])), Err(ExtError::BadManifest(_))));
        assert!(matches!(read_package(&pack(&[("background.html", b"x")])), Err(ExtError::NotAPackage)));
        assert!(matches!(read_package(b"not a zip"), Err(ExtError::NotAPackage)));
        let escaping = pack(&[("manifest.json", m.as_bytes()), ("background.html", b"x"), ("../evil.js", b"x")]);
        assert!(matches!(read_package(&escaping), Err(ExtError::NotAPackage)));
    }

    #[test]
    fn installing_keeps_files_and_updating_replaces_them_but_not_the_data() {
        let conn = conn();
        let first = package("probe", &["storage"], &[]);
        install(&conn, &first, "file", 10).unwrap();
        assert_eq!(file(&conn, "probe", "lib/a.js").unwrap(), Some(b"1".to_vec()));
        data_set(&conn, "probe", "k", "v").unwrap();
        set_enabled(&conn, "probe", false).unwrap();

        let m = manifest("probe", &["storage", "net:example.com"], &[]);
        let second = read_package(&pack(&[("manifest.json", m.as_bytes()), ("background.html", b"new")])).unwrap();
        let change = change(&conn, &second.manifest).unwrap();
        assert_eq!(change.from.as_deref(), Some("1.0.0"));
        let added: Vec<&str> = change.permissions.iter().filter(|p| p.added).map(|p| p.permission.as_str()).collect();
        assert_eq!(added, ["net:example.com"]);
        let now = install(&conn, &second, "file", 20).unwrap();
        assert!(!now.enabled, "an update does not switch a stopped extension back on");
        assert_eq!(now.installed_at, 10);
        assert_eq!(file(&conn, "probe", "lib/a.js").unwrap(), None);
        assert_eq!(file(&conn, "probe", "background.html").unwrap(), Some(b"new".to_vec()));
        set_enabled(&conn, "probe", true).unwrap();
        assert_eq!(data_get(&conn, "probe", "k").unwrap().as_deref(), Some("v"));
    }

    #[test]
    fn storage_needs_the_permission_and_a_running_extension() {
        let conn = conn();
        install(&conn, &package("plain", &[], &[]), "file", 1).unwrap();
        assert!(matches!(data_set(&conn, "plain", "k", "v"), Err(ExtError::NotAllowed(_))));
        assert!(matches!(data_get(&conn, "plain", "k"), Err(ExtError::NotAllowed(_))));
        assert!(matches!(data_get(&conn, "absent", "k"), Err(ExtError::NotInstalled)));

        install(&conn, &package("probe", &["storage"], &[]), "file", 1).unwrap();
        data_set(&conn, "probe", "b", "2").unwrap();
        data_set(&conn, "probe", "a", "1").unwrap();
        assert_eq!(data_keys(&conn, "probe").unwrap(), ["a", "b"]);
        data_remove(&conn, "probe", "a").unwrap();
        assert_eq!(data_get(&conn, "probe", "a").unwrap(), None);
        set_enabled(&conn, "probe", false).unwrap();
        assert!(matches!(data_get(&conn, "probe", "b"), Err(ExtError::NotInstalled)));
    }

    #[test]
    fn one_extension_cannot_read_what_another_stored() {
        let conn = conn();
        install(&conn, &package("one", &["storage"], &[]), "file", 1).unwrap();
        install(&conn, &package("two", &["storage"], &[]), "file", 1).unwrap();
        data_set(&conn, "one", "secret", "1").unwrap();
        assert_eq!(data_get(&conn, "two", "secret").unwrap(), None);
        assert!(data_keys(&conn, "two").unwrap().is_empty());
    }

    #[test]
    fn storage_has_a_ceiling() {
        let conn = conn();
        install(&conn, &package("probe", &["storage"], &[]), "file", 1).unwrap();
        let big = "x".repeat(MAX_VALUE);
        for n in 0..8 {
            data_set(&conn, "probe", &format!("k{n}"), &big).unwrap();
        }
        assert!(matches!(data_set(&conn, "probe", "k8", "x"), Err(ExtError::Full)));
        // Replacing a value counts the new one, not both.
        data_set(&conn, "probe", "k0", "small").unwrap();
        assert!(matches!(data_set(&conn, "probe", "k", &"x".repeat(MAX_VALUE + 1)), Err(ExtError::Full)));
    }

    #[test]
    fn needs_are_installed_first_and_removed_last() {
        let conn = conn();
        let finder = package("finder", &[], &["sync"]);
        assert!(matches!(install(&conn, &finder, "file", 1), Err(ExtError::Missing(id)) if id == "sync"));
        assert_eq!(change(&conn, &finder.manifest).unwrap().missing, ["sync"]);
        install(&conn, &package("sync", &[], &[]), "file", 1).unwrap();
        install(&conn, &finder, "file", 2).unwrap();
        assert!(matches!(remove(&conn, "sync"), Err(ExtError::Needed(by)) if by == "finder"));
        remove(&conn, "finder").unwrap();
        remove(&conn, "sync").unwrap();
        assert!(list(&conn).unwrap().is_empty());
    }

    #[test]
    fn removing_takes_the_files_and_the_data_too() {
        let conn = conn();
        install(&conn, &package("probe", &["storage"], &[]), "file", 1).unwrap();
        data_set(&conn, "probe", "k", "v").unwrap();
        remove(&conn, "probe").unwrap();
        let left: i64 = conn.query_row("SELECT (SELECT COUNT(*) FROM extension_files) + (SELECT COUNT(*) FROM extension_data)", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        assert!(matches!(remove(&conn, "probe"), Err(ExtError::NotInstalled)));
    }

    #[test]
    fn only_https_on_a_permitted_host_may_be_fetched() {
        let m = parse_manifest(&manifest("probe", &["net:example.com"], &[])).unwrap();
        assert_eq!(net_host(&m, "https://example.com/a?b=1").unwrap(), "example.com");
        for refused in [
            "http://example.com/",
            "https://evil.com/",
            "https://example.com.evil.com/",
            "https://sub.example.com/",
            "https://example.com:8443/",
            "https://user@example.com/",
            "https://example.com@evil.com/",
            "https://EXAMPLE.com/",
            "https://127.0.0.1/",
            "file:///c:/x",
            "https://",
        ] {
            assert!(matches!(net_host(&m, refused), Err(ExtError::NotAllowed(_))), "{refused}");
        }
    }

    #[test]
    fn a_marketplace_is_its_packages_checked_against_its_list() {
        let sync = pack(&[("manifest.json", manifest("sync", &[], &[]).as_bytes()), ("background.html", b"x")]);
        let finder = pack(&[("manifest.json", manifest("finder", &[], &["sync"]).as_bytes()), ("background.html", b"x")]);
        let list = |finder_hash: &str| {
            serde_json::json!({ "marketplace": 1, "extensions": [
                { "id": "finder", "name": "F", "version": "1", "file": "finder.slate", "sha256": finder_hash },
                { "id": "sync", "name": "S", "version": "1", "file": "sync.slate", "sha256": sha256_hex(&sync) },
            ]})
            .to_string()
        };
        let good = pack(&[("marketplace.json", list(&sha256_hex(&finder)).as_bytes()), ("finder.slate", &finder), ("sync.slate", &sync)]);
        assert!(is_marketplace(&good));
        assert!(!is_marketplace(&sync));
        let ids: Vec<String> = read_marketplace(&good).unwrap().into_iter().map(|p| p.manifest.id).collect();
        assert_eq!(ids, ["sync", "finder"], "needed ones first");
        let tampered = pack(&[("marketplace.json", list(&"0".repeat(64)).as_bytes()), ("finder.slate", &finder), ("sync.slate", &sync)]);
        assert!(matches!(read_marketplace(&tampered), Err(ExtError::BadManifest(_))));
    }

    /// The packages `pnpm run pack` builds in the `extensions` folder, where that folder is
    /// checked out and built. It is its own repository, so elsewhere this checks nothing.
    #[test]
    fn the_packages_built_from_the_extensions_folder_are_accepted() {
        let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/dist");
        let Ok(market) = std::fs::read(dist.join("marketplace.slate")) else { return };
        let packages = read_marketplace(&market).unwrap();
        assert!(!packages.is_empty());
        let conn = conn();
        for package in &packages {
            let alone = std::fs::read(dist.join(format!("{}.slate", package.manifest.id))).unwrap();
            assert_eq!(read_package(&alone).unwrap().sha256, package.sha256);
            install(&conn, package, "file", 1).unwrap();
        }
        let finder = get(&conn, "script-finder").unwrap().expect("Script Finder is in the marketplace");
        assert!(finder.manifest.provides.iter().any(|kind| kind == "scripts"));
        assert!(file(&conn, "script-finder", "background.js").unwrap().is_some());
    }

    #[test]
    fn files_are_never_served_as_something_unexpected() {
        assert_eq!(content_type("a/b.HTML"), "text/html; charset=utf-8");
        assert_eq!(content_type("x.js"), "text/javascript; charset=utf-8");
        assert_eq!(content_type("x.exe"), "application/octet-stream");
        assert_eq!(content_type("noext"), "application/octet-stream");
    }
}
