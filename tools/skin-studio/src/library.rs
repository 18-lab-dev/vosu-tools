//! Skin sources: stable `Skins/` folders, folders and `.osk` files added by
//! path, and lazer skins read through the optional `lazer-library` tool.

use crate::{App, Failure, failure, uploads};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub const LAZER_TOOL: &str = "lazer-library";
const LAZER_PREFIX: &str = "lazer:";
pub const MAX_FILES: usize = 50_000;
/// Largest single file read out of an `.osk`.
const MAX_ENTRY: u64 = 128 * 1024 * 1024;

tokio::task_local! {
    pub(crate) static REQUEST_ROUTE: axum::extract::MatchedPath;
}

/// At most 16 distinct resolution failures per minute, once per route/key/state.
struct ResolutionFailures {
    since: Instant,
    seen: HashSet<(String, String, bool)>,
}
impl ResolutionFailures {
    fn allow(&mut self, route: &str, key: &str, listed: bool, now: Instant) -> bool {
        if now.duration_since(self.since) >= Duration::from_secs(60) {
            self.since = now;
            self.seen.clear();
        }
        if self.seen.len() >= 16
            || self
                .seen
                .iter()
                .any(|(r, k, l)| r == route && k == key && *l == listed)
        {
            return false;
        }
        self.seen.insert((route.to_owned(), key.to_owned(), listed))
    }
}
static RESOLUTION_FAILURES: LazyLock<Mutex<ResolutionFailures>> = LazyLock::new(|| {
    Mutex::new(ResolutionFailures {
        since: Instant::now(),
        seen: HashSet::new(),
    })
});

fn resolution_message(key: &str, skin: Option<&Skin>) -> (String, &'static str) {
    // Handle both host-native and persisted Windows paths without showing
    // a user's home directory in the UI.
    let basename = key
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    let kind = if key.starts_with(LAZER_PREFIX) {
        "lazer"
    } else if Path::new(basename)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("osk"))
    {
        ".osk"
    } else {
        "folder"
    };
    if let Some(skin) = skin.filter(|s| !s.name.is_empty()) {
        return (format!("Not in the library: {}", skin.name), kind);
    }
    let message = match key.strip_prefix(LAZER_PREFIX) {
        Some(id) => format!("Not in the library: lazer skin {id}"),
        None => format!("Not in the library: {kind} {basename}"),
    };
    (message, kind)
}

fn resolution_failure(key: &str, skin: Option<&Skin>) -> Failure {
    let (message, kind) = resolution_message(key, skin);
    let route = REQUEST_ROUTE
        .try_with(|route| route.as_str().to_owned())
        .unwrap_or_else(|_| "internal".into());
    if RESOLUTION_FAILURES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .allow(&route, key, skin.is_some(), Instant::now())
    {
        eprintln!(
            "skin-studio: route={route} requested_key={key:?} kind={kind} library={}",
            if skin.is_some() {
                "available=false"
            } else {
                "absent"
            }
        );
    }
    failure(message)
}

#[derive(Deserialize)]
struct Context {
    #[serde(default)]
    client: Option<String>,
    osu_dir: Option<PathBuf>,
    skin: Option<SkinContext>,
}
#[derive(Deserialize)]
pub struct SkinContext {
    #[serde(default)]
    name: Option<String>,
    folder: Option<PathBuf>,
    /// Lazer: whether vosu serves the current skin's files at `/files/skin/`.
    #[serde(default)]
    files: Option<bool>,
    /// Lazer: the built-in skin family when the current skin has no files.
    #[serde(default)]
    builtin: Option<String>,
}
#[derive(Serialize, Debug)]
pub struct CurrentSkin {
    name: Option<String>,
    files: bool,
    builtin: Option<String>,
}
impl From<SkinContext> for CurrentSkin {
    fn from(skin: SkinContext) -> Self {
        Self {
            name: skin.name,
            // Hosts without the `files` field only serve stable skin folders.
            files: skin.files.unwrap_or(skin.folder.is_some()),
            builtin: skin.builtin,
        }
    }
}

/// Effective `settings.json` values. Unknown ids (such as the removed
/// `export_dir` and `open_osk`) are ignored.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub stable_skins_dir: String,
    pub credits: bool,
    pub lazer_skins: bool,
    pub start_ruleset: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            stable_skins_dir: String::new(),
            credits: true,
            lazer_skins: true,
            start_ruleset: "follow".into(),
        }
    }
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Stable,
    Added,
    /// An `.osk` file added by path, read in place (never written).
    Osk,
    Lazer,
    /// Images dropped from the desktop (`uploads:`); never listed, read-only.
    Uploads,
}
#[derive(Serialize, Clone, Debug)]
pub struct Skin {
    /// Stable/added: the absolute folder; `.osk`: the absolute file. Lazer: `lazer:<id>`.
    pub key: String,
    pub name: String,
    pub content_hash: Option<String>,
    pub file_count: Option<usize>,
    pub origin: Origin,
    pub current: bool,
    /// False when an added folder vanished or no longer looks like a skin.
    pub available: bool,
    /// skin.ini can be saved in place (folders only).
    pub writable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub builtin: Option<String>,
}
#[derive(Serialize, Debug)]
pub struct LazerStatus {
    pub enabled: bool,
    pub available: bool,
    pub error: Option<String>,
}
#[derive(Serialize, Debug)]
pub struct UiSettings {
    pub start_ruleset: String,
    pub credits: bool,
}
#[derive(Serialize, Debug)]
pub struct Library {
    pub client: Option<String>,
    pub current: Option<CurrentSkin>,
    /// Where new stable skins are created; null when unknown.
    pub stable_dir: Option<String>,
    pub lazer: LazerStatus,
    pub settings: UiSettings,
    pub skins: Vec<Skin>,
}

/// One resolved, readable skin.
#[derive(Clone, Debug)]
pub enum Source {
    Folder(PathBuf),
    Osk(PathBuf),
    Lazer(String),
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
}

pub async fn settings(app: &App) -> Settings {
    app.client.settings().await.unwrap_or_default()
}

/// `Name:` from a skin.ini `[General]` section. lazer writes its skin.ini
/// files with a BOM (`SkinImporter.UpdateSkinIniMetadata`).
pub fn ini_name(text: &str) -> Option<String> {
    let mut general = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if let Some(header) = line.strip_prefix('[') {
            general = header.trim_end_matches(']').trim() == "General";
        } else if general
            && let Some((key, value)) = line.split_once(':')
            && key.trim() == "Name"
            && !value.trim().is_empty()
        {
            return Some(value.trim().to_owned());
        }
    }
    None
}
fn folder_ini_name(folder: &Path) -> Option<String> {
    let ini = crate::ini_path(folder).ok()?;
    let meta = fs::symlink_metadata(&ini).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    ini_name(&String::from_utf8_lossy(&fs::read(ini).ok()?))
}

/// Accepts only existing directories that contain a regular `skin.ini` or a
/// lazer `skininfo.json`, so writes can never target an arbitrary folder.
pub fn skin_folder(path: &Path) -> Result<PathBuf, Failure> {
    if !path.is_absolute() {
        return Err(failure("Use an absolute path"));
    }
    let folder = path
        .canonicalize()
        .map_err(|e| failure(format!("Cannot open {}: {e}", path.display())))?;
    if !folder.is_dir() {
        return Err(failure("Not a folder"));
    }
    let marker = |name: &str| {
        fs::symlink_metadata(folder.join(name))
            .map(|meta| meta.is_file())
            .unwrap_or(false)
    };
    let ini = crate::ini_path(&folder)?;
    let has_ini = fs::symlink_metadata(ini).is_ok_and(|meta| meta.is_file());
    if !has_ini && !marker("skininfo.json") {
        return Err(failure("No skin.ini or skininfo.json in that folder"));
    }
    Ok(folder)
}

/// Whether a path names an `.osk` file (by extension).
pub fn is_osk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("osk"))
}

/// Accepts an absolute folder that looks like a skin (see [`skin_folder`])
/// or an absolute `.osk` file that opens as a zip archive.
pub fn skin_source(path: &Path) -> Result<PathBuf, Failure> {
    if !is_osk(path) {
        return skin_folder(path);
    }
    if !path.is_absolute() {
        return Err(failure("Use an absolute path"));
    }
    let file = path
        .canonicalize()
        .map_err(|e| failure(format!("Cannot open {}: {e}", path.display())))?;
    if !file.is_file() {
        return Err(failure("Not a file"));
    }
    osk_entries(&file)?;
    Ok(file)
}

fn open_osk(file: &Path) -> Result<zip::ZipArchive<fs::File>, Failure> {
    let reader = fs::File::open(file).map_err(failure)?;
    zip::ZipArchive::new(reader).map_err(|e| failure(format!("Not a readable .osk: {e}")))
}

/// Entry name inside an archive as a skin-relative path (`/` separators), or
/// None for folders and names that would leave the skin.
fn osk_name(raw: &str) -> Option<String> {
    let name = raw.replace('\\', "/");
    if name.ends_with('/') {
        return None;
    }
    relative(&name).ok().map(|_| name)
}

/// Files of an `.osk` with their uncompressed sizes.
fn osk_entries(file: &Path) -> Result<Vec<FileEntry>, Failure> {
    let mut archive = open_osk(file)?;
    if archive.len() > MAX_FILES {
        return Err(failure("Skin file tree exceeds safe limits."));
    }
    let mut files = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(failure)?;
        if let Some(name) = osk_name(entry.name()) {
            files.push(FileEntry {
                name,
                size: entry.size(),
            });
        }
    }
    Ok(files)
}

/// One file of an `.osk` by skin-relative name (exact, else case-insensitive).
fn osk_read(file: &Path, name: &str) -> Result<Vec<u8>, Failure> {
    use std::io::Read;
    let mut archive = open_osk(file)?;
    let mut found = None;
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(failure)?;
        let Some(entry_name) = osk_name(entry.name()) else {
            continue;
        };
        if entry_name == name {
            found = Some(i);
            break;
        }
        if found.is_none() && entry_name.eq_ignore_ascii_case(name) {
            found = Some(i);
        }
    }
    let index = found.ok_or((StatusCode::NOT_FOUND, "No such skin file.".to_owned()))?;
    let entry = archive.by_index(index).map_err(failure)?;
    if entry.size() > MAX_ENTRY {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "Skin file exceeds 128 MiB.".into(),
        ));
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .take(MAX_ENTRY + 1)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    Ok(bytes)
}

fn osk_ini_name(file: &Path) -> Option<String> {
    let bytes = osk_read(file, "skin.ini").ok()?;
    (bytes.len() <= 4 * 1024 * 1024)
        .then(|| ini_name(&String::from_utf8_lossy(&bytes)))
        .flatten()
}

/// The stable Skins folder new skins are written to.
pub fn stable_dir(settings: &Settings, osu_dir: Option<&Path>) -> Option<PathBuf> {
    let configured = settings.stable_skins_dir.trim();
    let dir = if configured.is_empty() {
        osu_dir?.join("Skins")
    } else {
        PathBuf::from(configured)
    };
    dir.canonicalize().ok().filter(|d| d.is_dir())
}

#[derive(Deserialize)]
struct LazerSkins {
    skins: Vec<LazerSkin>,
}
#[derive(Deserialize)]
struct LazerSkin {
    id: serde_json::Value,
    name: String,
    #[serde(default, deserialize_with = "author")]
    creator: Option<String>,
    #[serde(default)]
    builtin: Option<String>,
    #[serde(default)]
    content_hash: Option<String>,
    #[serde(default)]
    files: Option<usize>,
}
/// No author when it is empty, as lazer 2026.1223 stores a skin without one.
fn author<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(value)?.filter(|author| !author.trim().is_empty()))
}
pub fn lazer_id(id: &serde_json::Value) -> String {
    match id {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// lazer-library is optional, so this tool does not list it in
/// `[[requires]]` (a missing dependency would block Skin studio). Its routes
/// are open read routes, which vosu refuses for undeclared tool tokens, so
/// they are requested like an overlay would: without this tool's token.
pub fn lazer_get(app: &App, path: &str) -> reqwest::RequestBuilder {
    app.http
        .get(app.client.url(&format!("/tools/{LAZER_TOOL}/api/{path}")))
}

async fn lazer_skins(app: &App) -> Result<Vec<LazerSkin>, String> {
    let response = lazer_get(app, "v1/skins")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    match response.status().as_u16() {
        200 => response
            .json::<LazerSkins>()
            .await
            .map(|s| s.skins)
            .map_err(|e| e.to_string()),
        404 => Err("lazer-library not installed".into()),
        // 503 comes from vosu (tool disabled, failed or untrusted) or from
        // lazer-library itself while its Realm snapshot is not readable.
        503 => {
            let body: serde_json::Value = response.json().await.unwrap_or_default();
            let status = lazer_get(app, "v1/status")
                .send()
                .await
                .ok()
                .filter(|r| r.status().is_success());
            let status: serde_json::Value = match status {
                Some(r) => r.json().await.unwrap_or_default(),
                None => serde_json::Value::Null,
            };
            Err(match (status["error"].as_str(), status.is_object()) {
                (Some(error), _) => format!("lazer-library: {error}"),
                (None, true) => "Reading lazer…".into(),
                (None, false) => format!(
                    "lazer-library {}",
                    body["error"].as_str().unwrap_or("unavailable")
                ),
            })
        }
        status => Err(format!("lazer-library error {status}")),
    }
}

pub async fn library(app: &App) -> Result<Library, Failure> {
    let context: Context = app.client.host("context").await.map_err(failure)?;
    let settings = settings(app).await;
    let current_folder = context
        .skin
        .as_ref()
        .and_then(|s| s.folder.as_ref())
        .and_then(|p| p.canonicalize().ok());
    let current_name = context.skin.as_ref().and_then(|s| s.name.clone());
    let stable = stable_dir(&settings, context.osu_dir.as_deref());
    let mut skins = Vec::new();
    if let Some(root) = &stable {
        for entry in fs::read_dir(root).map_err(failure)? {
            let entry = entry.map_err(failure)?;
            if !entry.file_type().map_err(failure)?.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // Skip our own staging folders and other hidden folders.
            if name.starts_with('.') {
                continue;
            }
            let Ok(folder) = entry.path().canonicalize() else {
                continue;
            };
            if folder.parent() != Some(root.as_path()) {
                continue;
            }
            skins.push(Skin {
                key: folder.to_string_lossy().into_owned(),
                current: current_folder.as_ref() == Some(&folder),
                name,
                origin: Origin::Stable,
                available: true,
                writable: true,
                creator: None,
                builtin: None,
                content_hash: None,
                file_count: None,
            });
        }
    }
    skins.sort_by_cached_key(|skin| skin.name.to_lowercase());
    for folder in app.added.lock().await.iter() {
        let key = folder.to_string_lossy().into_owned();
        if skins.iter().any(|s| s.key == key) {
            continue;
        }
        if is_osk(folder) {
            let available = folder.is_file();
            skins.push(Skin {
                name: available
                    .then(|| osk_ini_name(folder))
                    .flatten()
                    .or_else(|| folder.file_stem().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| key.clone()),
                current: false,
                key,
                origin: Origin::Osk,
                available,
                writable: false,
                creator: None,
                builtin: None,
                content_hash: None,
                file_count: None,
            });
            continue;
        }
        let available = skin_folder(folder).is_ok_and(|f| &f == folder);
        skins.push(Skin {
            name: folder_ini_name(folder)
                .or_else(|| folder.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| key.clone()),
            current: current_folder.as_ref() == Some(folder),
            key,
            origin: Origin::Added,
            available,
            writable: available,
            creator: None,
            builtin: None,
            content_hash: None,
            file_count: None,
        });
    }
    let mut lazer = LazerStatus {
        enabled: settings.lazer_skins,
        available: false,
        error: None,
    };
    if settings.lazer_skins {
        match lazer_skins(app).await {
            Ok(mut list) => {
                lazer.available = true;
                let lazer_client = context.client.as_deref() == Some("lazer");
                list.sort_by_cached_key(|s| (s.builtin.is_some(), s.name.to_lowercase()));
                for skin in list {
                    skins.push(Skin {
                        key: format!("{LAZER_PREFIX}{}", lazer_id(&skin.id)),
                        current: lazer_client && current_name.as_deref() == Some(&skin.name),
                        name: skin.name,
                        origin: Origin::Lazer,
                        // Built-in lazer skins have no files to browse or mix.
                        available: skin.builtin.is_none(),
                        writable: false,
                        creator: skin.creator,
                        builtin: skin.builtin,
                        content_hash: skin.content_hash,
                        file_count: skin.files,
                    });
                }
            }
            Err(error) => lazer.error = Some(error),
        }
    }
    *app.known.lock().await = Some((std::time::Instant::now(), skins.clone()));
    Ok(Library {
        client: context.client,
        current: context.skin.map(CurrentSkin::from),
        stable_dir: stable.map(|d| d.to_string_lossy().into_owned()),
        lazer,
        settings: UiSettings {
            start_ruleset: settings.start_ruleset,
            credits: settings.credits,
        },
        skins,
    })
}

/// Resolves a library key to a readable source; unknown keys are refused so
/// read routes can never browse arbitrary folders.
/// Asset requests arrive in bursts, so the key list is reused for a few
/// seconds instead of re-reading context, settings and lazer per file.
pub async fn resolve(app: &App, key: &str) -> Result<(Source, Skin), Failure> {
    if key == uploads::KEY {
        return Ok((
            Source::Folder(app.uploads.to_path_buf()),
            Skin {
                key: key.to_owned(),
                name: "Dropped files".into(),
                origin: Origin::Uploads,
                current: false,
                available: true,
                writable: false,
                creator: None,
                builtin: None,
                content_hash: None,
                file_count: None,
            },
        ));
    }
    let cached = app.known.lock().await.as_ref().and_then(|(at, skins)| {
        (at.elapsed() < std::time::Duration::from_secs(5))
            .then(|| skins.iter().find(|s| s.key == key).cloned())
    });
    let skin = match cached {
        Some(Some(skin)) => Some(skin),
        _ => library(app).await?.skins.into_iter().find(|s| s.key == key),
    };
    let skin = match skin {
        Some(skin) if skin.available => skin,
        other => return Err(resolution_failure(key, other.as_ref())),
    };
    let source = match (key.strip_prefix(LAZER_PREFIX), skin.origin) {
        (Some(id), _) => Source::Lazer(id.to_owned()),
        (None, Origin::Osk) => Source::Osk(PathBuf::from(key)),
        (None, _) => Source::Folder(PathBuf::from(key)),
    };
    Ok((source, skin))
}

/// A skin-relative path with only normal components (no root, `..`, or `.`).
pub fn relative(name: &str) -> Result<PathBuf, Failure> {
    let path = Path::new(name);
    if name.is_empty()
        || name.contains('\\')
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(failure(format!("Invalid skin file path: {name}")));
    }
    Ok(path.to_path_buf())
}

fn walk(folder: &Path, relative: &Path, files: &mut Vec<FileEntry>) -> Result<(), Failure> {
    if relative.components().count() > 16 || files.len() > MAX_FILES {
        return Err(failure("Skin file tree exceeds safe limits."));
    }
    for entry in fs::read_dir(folder.join(relative)).map_err(failure)? {
        let entry = entry.map_err(failure)?;
        let ty = entry.file_type().map_err(failure)?;
        let path = relative.join(entry.file_name());
        if ty.is_dir() {
            walk(folder, &path, files)?;
        } else if ty.is_file() {
            files.push(FileEntry {
                name: path.to_string_lossy().replace('\\', "/"),
                size: entry.metadata().map_err(failure)?.len(),
            });
        }
    }
    Ok(())
}

impl Source {
    pub async fn files(&self, app: &App) -> Result<Vec<FileEntry>, Failure> {
        let mut files = match self {
            Source::Folder(folder) => {
                let folder = folder.clone();
                tokio::task::spawn_blocking(move || {
                    let mut files = Vec::new();
                    walk(&folder, Path::new(""), &mut files).map(|_| files)
                })
                .await
                .map_err(failure)??
            }
            Source::Osk(file) => {
                let file = file.clone();
                tokio::task::spawn_blocking(move || osk_entries(&file))
                    .await
                    .map_err(failure)??
            }
            Source::Lazer(id) => {
                #[derive(Deserialize)]
                struct Files {
                    files: Vec<FileEntry>,
                }
                let response = lazer_get(app, &format!("v1/skins/{}/files", segment(id)))
                    .send()
                    .await
                    .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
                if !response.status().is_success() {
                    return Err((
                        StatusCode::BAD_GATEWAY,
                        format!("lazer-library answered {}", response.status()),
                    ));
                }
                response
                    .json::<Files>()
                    .await
                    .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?
                    .files
            }
        };
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(files)
    }

    pub async fn read(&self, app: &App, name: &str) -> Result<Vec<u8>, Failure> {
        let rel = relative(name)?;
        match self {
            Source::Folder(folder) => {
                let folder = folder.clone();
                tokio::task::spawn_blocking(move || {
                    let path = folder
                        .join(&rel)
                        .canonicalize()
                        .map_err(|_| (StatusCode::NOT_FOUND, "No such skin file.".to_owned()))?;
                    if !path.starts_with(&folder) || !path.is_file() {
                        return Err((StatusCode::NOT_FOUND, "No such skin file.".to_owned()));
                    }
                    fs::read(path).map_err(failure)
                })
                .await
                .map_err(failure)?
            }
            Source::Osk(file) => {
                let (file, name) = (file.clone(), name.to_owned());
                tokio::task::spawn_blocking(move || osk_read(&file, &name))
                    .await
                    .map_err(failure)?
            }
            Source::Lazer(id) => {
                let path = format!(
                    "v1/skins/{}/file/{}",
                    segment(id),
                    name.split('/').map(segment).collect::<Vec<_>>().join("/")
                );
                let response = lazer_get(app, &path)
                    .send()
                    .await
                    .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
                if response.status() == 404 {
                    return Err((StatusCode::NOT_FOUND, "No such skin file.".into()));
                }
                if !response.status().is_success() {
                    return Err((
                        StatusCode::BAD_GATEWAY,
                        format!("lazer-library answered {}", response.status()),
                    ));
                }
                Ok(response
                    .bytes()
                    .await
                    .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?
                    .to_vec())
            }
        }
    }

    /// skin.ini text, or empty when the skin has none.
    pub async fn ini(&self, app: &App) -> Result<Vec<u8>, Failure> {
        match self {
            Source::Folder(folder) => {
                let ini = crate::ini_path(folder)?;
                match fs::read(ini) {
                    Ok(bytes) => Ok(bytes),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                    Err(e) => Err(failure(e)),
                }
            }
            Source::Osk(_) | Source::Lazer(_) => match self.read(app, "skin.ini").await {
                Err((StatusCode::NOT_FOUND, _)) => Ok(Vec::new()),
                other => other,
            },
        }
    }
}

/// Percent-encodes one URL path segment.
pub fn segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_source_messages_hide_parent_paths_and_name_the_kind() {
        for (key, expected, kind) in [
            ("lazer:abc-123", "lazer skin abc-123", "lazer"),
            ("/home/private/Skins/My skin", "folder My skin", "folder"),
            (
                r"C:\Users\private\Skins\My skin",
                "folder My skin",
                "folder",
            ),
            (
                "/home/private/Downloads/Example.OSK",
                ".osk Example.OSK",
                ".osk",
            ),
        ] {
            assert_eq!(
                resolution_message(key, None),
                (format!("Not in the library: {expected}"), kind)
            );
        }
        let skin = Skin {
            key: "lazer:abc-123".into(),
            name: "Argon".into(),
            origin: Origin::Lazer,
            current: false,
            available: false,
            writable: false,
            creator: None,
            builtin: Some("argon".into()),
            content_hash: None,
            file_count: None,
        };
        assert_eq!(
            resolution_message(&skin.key, Some(&skin)),
            ("Not in the library: Argon".into(), "lazer")
        );
    }

    #[test]
    fn resolution_logs_dedupe_route_key_and_state_and_bound_new_keys() {
        let now = Instant::now();
        let mut log = ResolutionFailures {
            since: now,
            seen: HashSet::new(),
        };
        assert!(log.allow("/v1/rows", "lazer:a", false, now));
        assert!(!log.allow("/v1/rows", "lazer:a", false, now));
        assert!(log.allow("/v1/derive", "lazer:a", false, now));
        assert!(log.allow("/v1/rows", "lazer:a", true, now));
        for i in 0..13 {
            assert!(log.allow("/v1/rows", &i.to_string(), false, now));
        }
        assert!(!log.allow("/v1/rows", "overflow", false, now));
        assert!(log.allow("/v1/rows", "lazer:a", false, now + Duration::from_secs(60)));
        assert!(!log.allow("/v1/rows", "lazer:a", false, now + Duration::from_secs(61)));
    }

    #[test]
    fn added_folders_must_look_like_skins() {
        let dir = tempfile::tempdir().unwrap();
        assert!(skin_folder(Path::new("relative/skin")).is_err());
        assert!(skin_folder(dir.path()).is_err());
        assert!(skin_folder(&dir.path().join("missing")).is_err());
        fs::write(dir.path().join("skininfo.json"), "{}").unwrap();
        assert_eq!(
            skin_folder(dir.path()).unwrap(),
            dir.path().canonicalize().unwrap()
        );
    }
    #[test]
    fn added_folders_read_uppercase_ini() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("SKIN.INI"),
            "[General]\r\nName: Case Folder\r\n",
        )
        .unwrap();
        assert!(skin_folder(dir.path()).is_ok());
        assert_eq!(folder_ini_name(dir.path()).as_deref(), Some("Case Folder"));
    }
    #[cfg(unix)]
    #[test]
    fn added_folders_reject_symlinked_markers() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join("skin.ini")).unwrap();
        assert!(skin_folder(dir.path()).is_err());
    }
    #[test]
    fn osk_files_are_listed_and_read_in_place() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Proof.OSK");
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.add_directory("mania/", options).unwrap();
        for (name, body) in [
            ("Skin.ini", &b"[General]\r\nName: Proof\r\n"[..]),
            ("mania\\note1.png", b"png"),
            ("../escape.png", b"no"),
            ("hitcircle@2x.png", b"hd"),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
        assert!(skin_source(Path::new("Proof.osk")).is_err());
        let file = skin_source(&path).unwrap();
        let mut names: Vec<_> = osk_entries(&file)
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        names.sort();
        assert_eq!(names, ["Skin.ini", "hitcircle@2x.png", "mania/note1.png"]);
        assert_eq!(osk_read(&file, "mania/note1.png").unwrap(), b"png");
        assert_eq!(osk_read(&file, "HITCIRCLE@2X.png").unwrap(), b"hd");
        assert_eq!(osk_ini_name(&file).as_deref(), Some("Proof"));
        assert_eq!(
            osk_read(&file, "missing.png").unwrap_err().0,
            StatusCode::NOT_FOUND
        );
        fs::write(dir.path().join("bad.osk"), "not a zip").unwrap();
        assert!(skin_source(&dir.path().join("bad.osk")).is_err());
    }
    #[test]
    fn lazer_skins_without_an_author_have_no_creator() {
        let list: LazerSkins = serde_json::from_str(
            r#"{"skins":[{"id":"a","name":"A","creator":"c"},{"id":"b","name":"B","creator":""},{"id":"d","name":"D","creator":null},{"id":"e","name":"E"}]}"#,
        )
        .unwrap();
        let creators: Vec<_> = list.skins.iter().map(|s| s.creator.as_deref()).collect();
        assert_eq!(creators, [Some("c"), None, None, None]);
    }
    #[test]
    fn reads_general_name() {
        assert_eq!(
            ini_name(
                "// x\r\n[General]\r\nAuthor: a\r\nName:  Proof Skin \r\n[Colours]\r\nName: no\r\n"
            )
            .as_deref(),
            Some("Proof Skin")
        );
        // As lazer writes it.
        assert_eq!(
            ini_name("\u{feff}[General]\nName: No Ini\nAuthor: \nVersion: latest\n").as_deref(),
            Some("No Ini")
        );
        assert_eq!(ini_name("[Colours]\nName: x\n"), None);
    }
    #[test]
    fn current_skin_from_contexts() {
        let builtin: SkinContext = serde_json::from_str(
            r#"{"name":"argon","folder":null,"files":false,"builtin":"argon"}"#,
        )
        .unwrap();
        let skin = CurrentSkin::from(builtin);
        assert!(!skin.files);
        assert_eq!(skin.builtin.as_deref(), Some("argon"));
        let stable: SkinContext =
            serde_json::from_str(r#"{"name":"Arturia","folder":"/osu/Skins/Arturia"}"#).unwrap();
        assert!(CurrentSkin::from(stable).files);
    }
    #[test]
    fn relative_paths_stay_inside() {
        assert!(relative("mania/note1.png").is_ok());
        for bad in [
            "",
            "../x.png",
            "/etc/passwd",
            "a/../../b",
            "a\\b.png",
            "./x",
        ] {
            assert!(relative(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn settings_defaults_and_paths() {
        let s: Settings =
            serde_json::from_str(r#"{"export_dir":"/old","open_osk":false}"#).unwrap();
        assert!(s.credits && s.lazer_skins);
        let dir = tempfile::tempdir().unwrap();
        let skins = dir.path().join("Skins");
        fs::create_dir(&skins).unwrap();
        assert_eq!(
            stable_dir(&s, Some(dir.path())),
            Some(skins.canonicalize().unwrap())
        );
        assert_eq!(stable_dir(&s, None), None);
        let custom = Settings {
            stable_skins_dir: skins.to_string_lossy().into_owned(),
            ..s
        };
        assert_eq!(
            stable_dir(&custom, None),
            Some(skins.canonicalize().unwrap())
        );
        assert_eq!(segment("a b/é"), "a%20b%2F%C3%A9");
    }
}
