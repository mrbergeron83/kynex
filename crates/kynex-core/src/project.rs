//! Per-project data kept in Kynex's own data dir rather than inside the repo:
//!
//! ```text
//! <data dir>/projects/<name>-<hash>/
//!     project.json        which folder this is
//!     permissions.json    allow / deny rules Kynex hands to every Claude session
//!     claude.json         how sessions start: permission mode, effort, extra directories
//!     sessions.json       session groups, archive, pins, custom names, providers
//!     workspaces.json     workspaces, saved pane layouts, layout history
//!     appearance.json     the project's colour
//!     worktrees.json      where new worktrees go, if not the app-wide folder
//! ```

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::paths::data_dir;

mod claude_settings;

pub use claude_settings::{
    ClaudeSettings, EFFORTS, Launched, Mode, Permissions, Update, bypass_allowed, set_bypass_allowed, suggested_rules,
};

/// The settings folder for a project, e.g. `projects/kynex-3f9a1c0d`.
pub fn dir(project: &Path) -> PathBuf {
    data_dir().join("projects").join(folder_name(project))
}

/// Readable but unique: the folder's name plus a hash of its full path, so two repos both
/// called `api` don't share settings.
pub(crate) fn folder_name(project: &Path) -> String {
    let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut slug: String =
        name.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c.to_ascii_lowercase() } else { '-' }
            })
            .take(40)
            .collect();
    if slug.trim_matches(['-', '.']).is_empty() {
        slug = "project".into();
    }
    format!("{slug}-{:08x}", fnv1a(normalize(project).as_bytes()) as u32)
}

/// One spelling per folder: no trailing separator, and on Windows one case and one kind of slash.
pub(crate) fn normalize(p: &Path) -> String {
    let s = p.to_string_lossy();
    let s = s.trim_end_matches(['/', '\\']);
    if cfg!(windows) { s.replace('/', "\\").to_lowercase() } else { s.to_string() }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

#[derive(Serialize, Deserialize)]
struct ProjectInfo {
    path: PathBuf,
}

pub(crate) fn load<T: DeserializeOwned + Default>(project: &Path, file: &str) -> T {
    crate::migrate::read(&dir(project).join(file)).0
}

/// Writes one section, creating the project's folder (and `project.json`) on first use.
pub(crate) fn save<T: Serialize>(project: &Path, file: &str, value: &T) -> Result<(), String> {
    let dir = dir(project);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let info = dir.join("project.json");
    if !info.exists() {
        write_json(&info, &ProjectInfo { path: project.to_path_buf() })?;
    }
    let path = dir.join(file);
    let lock = path_lock(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(text) = std::fs::read_to_string(&path)
        && let crate::migrate::Loaded::Newer { found } = crate::migrate::migrate(&text)
    {
        return Err(format!("{} was saved by a newer Kynex (format v{found}); not overwriting it", path.display()));
    }
    write_json_locked(&path, value)
}

/// Atomic JSON write via a unique temp file + rename, serialized per target path and
/// retried briefly on transient OS file locks (e.g. Windows Defender or Search Indexer).
pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let lock = path_lock(path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    write_json_locked(path, value)
}

fn path_lock(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let table = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = table.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(normalize(path)).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
}

fn write_json_locked<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let s = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "data.json".into());
    let tmp = path.with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
    std::fs::write(&tmp, s).map_err(|e| format!("Couldn't save {}: {e}", path.display()))?;
    if let Err(e) = rename_with_retry(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Couldn't save {}: {e}", path.display()));
    }
    Ok(())
}

/// Renames `from` over `to`, retrying briefly when another process or AV scanner holds a transient lock.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    const BACKOFF_MS: [u64; 6] = [10, 20, 40, 80, 160, 320];
    let mut attempt = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if attempt < BACKOFF_MS.len() && is_transient_lock(&e) => {
                std::thread::sleep(Duration::from_millis(BACKOFF_MS[attempt]));
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

fn is_transient_lock(err: &std::io::Error) -> bool {
    if err.kind() == ErrorKind::PermissionDenied {
        return true;
    }
    // Windows ERROR_ACCESS_DENIED (5) and ERROR_SHARING_VIOLATION (32).
    #[cfg(windows)]
    if matches!(err.raw_os_error(), Some(5 | 32)) {
        return true;
    }
    false
}

/// The project colour names supported by the theme palette.
pub const COLOURS: [&str; 8] = ["red", "orange", "yellow", "green", "teal", "blue", "violet", "pink"];

/// A deterministic colour from [`COLOURS`] derived from `project`'s path.
pub fn auto_colour(project: &Path) -> &'static str {
    let h = fnv1a(normalize(project).as_bytes()) as usize;
    COLOURS[h % COLOURS.len()]
}

/// How a project's colour is chosen.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Colour {
    #[default]
    Auto,
    Off,
    #[serde(untagged)]
    Named(String),
}

/// The project's colour (title bar, tab, focused tile border).
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub colour: Colour,
}

impl Appearance {
    const FILE: &str = "appearance.json";

    pub fn load(project: &Path) -> Self {
        load(project, Self::FILE)
    }

    pub fn save(&self, project: &Path) -> Result<(), String> {
        save(project, Self::FILE, self)
    }

    pub fn colour(&self, project: &Path) -> Option<&str> {
        match &self.colour {
            Colour::Auto => Some(auto_colour(project)),
            Colour::Off => None,
            Colour::Named(s) if s.is_empty() => None,
            Colour::Named(s) => Some(s.as_str()),
        }
    }
}

/// Where new git worktrees for this project go, if not the app-wide folder.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
}

impl WorktreeSettings {
    const FILE: &str = "worktrees.json";

    pub fn load(project: &Path) -> Self {
        load(project, Self::FILE)
    }

    pub fn save(&self, project: &Path) -> Result<(), String> {
        save(project, Self::FILE, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_readable_and_unique() {
        let a = folder_name(Path::new("/work/api"));
        let b = folder_name(Path::new("/other/api"));
        assert!(a.starts_with("api-") && b.starts_with("api-"));
        assert_ne!(a, b);
    }

    #[test]
    fn appearance_and_worktree_settings_round_trip() {
        let a = Appearance { colour: Colour::Named("blue".into()) };
        let back: Appearance = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(back, a);

        let w = WorktreeSettings { root: Some(PathBuf::from("../trees")) };
        let back: WorktreeSettings = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
        assert_eq!(back, w);
    }

    #[test]
    fn concurrent_writes_to_same_file_never_collide() {
        let dir = std::env::temp_dir().join(format!("kynex-write-json-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("workspaces.json");

        std::thread::scope(|s| {
            for t in 0..8u32 {
                let target = target.clone();
                s.spawn(move || {
                    for i in 0..25u32 {
                        let val = Appearance { colour: Colour::Named(format!("t{t}-{i}")) };
                        write_json(&target, &val).unwrap();
                    }
                });
            }
        });

        // Final file is valid JSON and no temp files remain.
        let text = std::fs::read_to_string(&target).unwrap();
        let parsed: Appearance = serde_json::from_str(&text).unwrap();
        assert!(matches!(parsed.colour, Colour::Named(_)));
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
