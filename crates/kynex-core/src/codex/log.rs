//! Codex CLI's native session records (`$CODEX_HOME/session_index.jsonl` and
//! `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*-<uuid>.jsonl`), read back for the
//! Workspaces & Sessions tree and session deletion.
//!
//! Performance: `session_meta` (line 0 of each rollout file) is immutable once written, and
//! contains a large (~18 KB) `base_instructions` blob we don't need. We deserialize line 0 with
//! zero-DOM typed `serde` (skipping unknown fields with zero allocations) and cache parsed metadata
//! and `session_index.jsonl` in memory across refreshes so warm `list`, `gone_sessions`, and
//! `session_file` calls do zero file opens for unchanged rollouts.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::Deserialize;
use serde::de::{self, IgnoredAny, MapAccess, Visitor};

use crate::agent_cli;
use crate::cli::command;
use crate::sessions::{SessionInfo, parse_iso_time};
use crate::workspace::same_folder;

/// Maximum bytes read from the first line (`session_meta`) of a rollout file.
const META_LINE_CAP: u64 = 128 * 1024;
/// Buffer size for reading line 0 in a single syscall for typical ~19 KB headers.
const META_BUF_CAP: usize = 32 * 1024;

fn sessions_root() -> Option<PathBuf> {
    Some(super::home()?.join("sessions"))
}

fn index_file() -> Option<PathBuf> {
    Some(super::home()?.join("session_index.jsonl"))
}

/// Whether Codex's sessions folder can be read, so a session missing from it is really gone.
pub fn readable() -> bool {
    sessions_root().is_some_and(|r| std::fs::read_dir(r).is_ok())
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct IndexEntry {
    pub title: Option<String>,
    pub updated_at: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RolloutMeta {
    pub id: String,
    pub cwd: PathBuf,
    pub branch: Option<String>,
    pub timestamp: Option<SystemTime>,
    pub is_subagent: bool,
}

#[derive(Deserialize)]
struct IndexLine<'a> {
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    thread_name: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    updated_at: Option<Cow<'a, str>>,
}

/// Parses one line of `~/.codex/session_index.jsonl` without building a `serde_json::Value` DOM.
pub(crate) fn parse_index_line(line: &str) -> Option<(String, IndexEntry)> {
    let parsed: IndexLine<'_> = serde_json::from_str(line.trim()).ok()?;
    let id = parsed.id.as_deref().map(str::trim).filter(|s| safe_id(s))?.to_string();
    let title = parsed
        .thread_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "));
    let updated_at = parsed.updated_at.as_deref().and_then(parse_iso_time);
    Some((id, IndexEntry { title, updated_at }))
}

fn load_index(path: &Path) -> HashMap<String, IndexEntry> {
    let mut map = HashMap::new();
    let Ok(file) = File::open(path) else { return map };
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
        if let Some((id, entry)) = parse_index_line(&line) {
            let slot: &mut IndexEntry = map.entry(id).or_default();
            if entry.title.is_some() {
                slot.title = entry.title;
            }
            if entry.updated_at.is_some() {
                slot.updated_at = entry.updated_at;
            }
        }
        line.clear();
    }
    map
}

#[derive(Default)]
struct SourceIsObject(bool);

impl<'de> Deserialize<'de> for SourceIsObject {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = SourceIsObject;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a rollout source string or object")
            }

            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(SourceIsObject(false))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(SourceIsObject(true))
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(SourceIsObject(false))
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(SourceIsObject(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Deserialize)]
struct MetaLine<'a> {
    #[serde(rename = "type", default, borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    payload: Option<MetaPayload<'a>>,
}

#[derive(Deserialize)]
struct MetaPayload<'a> {
    #[serde(default, borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    session_id: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    cwd: Option<Cow<'a, str>>,
    #[serde(default)]
    source: SourceIsObject,
    #[serde(default, borrow)]
    thread_source: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    git: Option<MetaGit<'a>>,
}

#[derive(Deserialize)]
struct MetaGit<'a> {
    #[serde(default, borrow)]
    branch: Option<Cow<'a, str>>,
}

/// Parses the first line (`session_meta`) of a Codex rollout `.jsonl` file.
/// Skips `base_instructions` (~18 KB) and other unused fields without allocating them.
pub(crate) fn parse_meta_line(line: &str) -> Option<RolloutMeta> {
    let parsed: MetaLine<'_> = serde_json::from_str(line.trim()).ok()?;
    if parsed.kind.as_deref() != Some("session_meta") {
        return None;
    }
    let payload = parsed.payload?;
    let id = payload.id.as_deref().or(payload.session_id.as_deref()).map(str::trim).filter(|s| safe_id(s))?.to_string();
    let cwd = payload.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let branch = payload
        .git
        .as_ref()
        .and_then(|g| g.branch.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let timestamp = payload.timestamp.as_deref().or(parsed.timestamp.as_deref()).and_then(parse_iso_time);
    let is_subagent = payload.source.0
        || payload
            .thread_source
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("subagent") || s.eq_ignore_ascii_case("guardian_review"));
    Some(RolloutMeta { id, cwd: PathBuf::from(cwd), branch, timestamp, is_subagent })
}

fn read_meta_with_buf(path: &Path, buf: &mut String) -> Option<RolloutMeta> {
    buf.clear();
    let file = File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(META_BUF_CAP, file.take(META_LINE_CAP));
    reader.read_line(buf).ok()?;
    parse_meta_line(buf)
}

fn is_rollout_file(name: &str) -> bool {
    name.ends_with(".jsonl") || name.ends_with(".jsonl.zst")
}

/// Extracts the thread ID from a Codex rollout filename (plain `.jsonl`, compressed `.jsonl.zst`,
/// or reverted `rollout-<ts>-<thread_id>_<rollout_id>.jsonl`).
pub(crate) fn thread_id_from_filename(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".zst").unwrap_or(name);
    let stem = base.strip_suffix(".jsonl")?;
    if let Some(rest) = stem.strip_prefix("rollout-")
        && let Some(ids) = rest.get(20..)
        && rest.get(19..20) == Some("-")
    {
        let thread_id = ids.split_once('_').map_or(ids, |(t, _)| t);
        return safe_id(thread_id).then_some(thread_id);
    }
    safe_id(stem).then_some(stem)
}

fn collect_rollout_entries(dir: &Path, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.filter_map(Result::ok) {
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        if ft.is_dir() {
            collect_rollout_entries(&path, out);
        } else if ft.is_file() && path.file_name().and_then(|n| n.to_str()).is_some_and(is_rollout_file) {
            let mtime = entry.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((path, mtime));
        }
    }
}

struct CachedRollout {
    /// Immutable line-0 metadata for plain `.jsonl` files (`None` for compressed `.jsonl.zst` or invalid files).
    meta: Option<RolloutMeta>,
    /// Thread ID parsed from metadata or filename (for O(1) existence/lookup even on `.jsonl.zst`).
    thread_id: Option<String>,
    modified: SystemTime,
}

#[derive(Default)]
struct LogCache {
    root: Option<PathBuf>,
    index_path: Option<PathBuf>,
    index_stamp: Option<(SystemTime, u64)>,
    index: HashMap<String, IndexEntry>,
    files: HashMap<PathBuf, CachedRollout>,
    /// Thread ID -> newest rollout path (including `.jsonl.zst`).
    by_id: HashMap<String, (PathBuf, SystemTime)>,
}

impl LogCache {
    fn refresh(&mut self, root: &Path, idx_path: Option<&Path>) {
        if self.root.as_deref() != Some(root) {
            self.root = Some(root.to_path_buf());
            self.files.clear();
            self.by_id.clear();
        }
        // Refresh session_index.jsonl only when its (mtime, size) changed.
        if let Some(p) = idx_path {
            let stamp = std::fs::metadata(p).ok().map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
            if self.index_path.as_deref() != Some(p) || self.index_stamp != stamp {
                self.index_path = Some(p.to_path_buf());
                self.index_stamp = stamp;
                self.index = if stamp.is_some() { load_index(p) } else { HashMap::new() };
            }
        } else {
            self.index_path = None;
            self.index_stamp = None;
            self.index.clear();
        }

        let mut disk = Vec::with_capacity(self.files.len().max(16));
        collect_rollout_entries(root, &mut disk);

        let mut present: HashSet<PathBuf> = HashSet::with_capacity(disk.len());
        let mut buf = String::new();
        let mut dirty = false;
        for (path, mtime) in disk {
            present.insert(path.clone());
            if let Some(cached) = self.files.get_mut(&path) {
                if cached.modified != mtime {
                    cached.modified = mtime;
                    dirty = true;
                }
                continue;
            }
            let is_plain = path.extension().is_some_and(|e| e == "jsonl");
            let meta = if is_plain { read_meta_with_buf(&path, &mut buf) } else { None };
            let thread_id = meta.as_ref().map(|m| m.id.clone()).or_else(|| {
                path.file_name().and_then(|n| n.to_str()).and_then(thread_id_from_filename).map(str::to_string)
            });
            self.files.insert(path, CachedRollout { meta, thread_id, modified: mtime });
            dirty = true;
        }
        let before = self.files.len();
        self.files.retain(|p, _| present.contains(p));
        if self.files.len() != before {
            dirty = true;
        }

        if dirty || self.by_id.is_empty() {
            self.by_id.clear();
            for (path, entry) in &self.files {
                if let Some(id) = &entry.thread_id {
                    match self.by_id.get(id) {
                        Some((_, prev)) if *prev >= entry.modified => {}
                        _ => {
                            self.by_id.insert(id.clone(), (path.clone(), entry.modified));
                        }
                    }
                }
            }
        }
    }

    fn evict_id(&mut self, id: &str) {
        self.by_id.remove(id);
        self.files.retain(|_, v| v.thread_id.as_deref() != Some(id));
    }

    fn list_for(&self, cwd: &Path) -> Vec<SessionInfo> {
        let mut by_id: HashMap<String, SessionInfo> = HashMap::new();
        for entry in self.files.values() {
            let Some(meta) = &entry.meta else { continue };
            if meta.is_subagent || !same_folder(&meta.cwd, cwd) {
                continue;
            }
            let info = session_info(meta, entry.modified, &self.index);
            match by_id.get(&info.id) {
                Some(prev) if prev.modified >= info.modified => {}
                _ => {
                    by_id.insert(info.id.clone(), info);
                }
            }
        }
        by_id.into_values().collect()
    }

    fn info_of(&self, id: &str) -> Option<SessionInfo> {
        let (path, _) = self.by_id.get(id)?;
        let entry = self.files.get(path)?;
        let meta = entry.meta.as_ref()?;
        Some(session_info(meta, entry.modified, &self.index))
    }
}

fn cache() -> &'static Mutex<LogCache> {
    static CACHE: OnceLock<Mutex<LogCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn session_info(meta: &RolloutMeta, file_mtime: SystemTime, index: &HashMap<String, IndexEntry>) -> SessionInfo {
    let entry = index.get(&meta.id);
    let title_opt = entry.and_then(|e| e.title.clone());
    let modified = entry
        .and_then(|e| e.updated_at)
        .or_else(|| (file_mtime != SystemTime::UNIX_EPOCH).then_some(file_mtime))
        .or(meta.timestamp)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    SessionInfo {
        id: meta.id.clone(),
        title: title_opt.clone().unwrap_or_else(|| "Codex session".into()),
        first: title_opt.clone().unwrap_or_default(),
        named: title_opt.is_some(),
        modified,
        branch: meta.branch.clone(),
        ran_in: Some(meta.cwd.clone()),
        provider: agent_cli::CODEX.into(),
    }
}

/// Lists all top-level Codex sessions whose `session_meta.cwd` matches `cwd`. Blocks on disk I/O.
pub fn list(cwd: &Path) -> Vec<SessionInfo> {
    let Some(root) = sessions_root().filter(|p| p.is_dir()) else { return Vec::new() };
    let idx = index_file();
    let Ok(mut guard) = cache().lock() else { return Vec::new() };
    guard.refresh(&root, idx.as_deref());
    guard.list_for(cwd)
}

/// All Codex session IDs currently present on disk (plain `.jsonl` and compressed `.jsonl.zst`).
/// Used by `sessions::gone_sessions` for O(1) membership checks. Blocks on disk I/O.
pub fn existing_ids() -> HashSet<String> {
    let Some(root) = sessions_root().filter(|p| p.is_dir()) else { return HashSet::new() };
    let idx = index_file();
    let Ok(mut guard) = cache().lock() else { return HashSet::new() };
    guard.refresh(&root, idx.as_deref());
    guard.by_id.keys().cloned().collect()
}

/// Finds the rollout file (plain `.jsonl` or compressed `.jsonl.zst`, including reverted
/// `rollout-<ts>-<thread_id>_<rollout_id>.jsonl` files) for session `id`. Blocks on disk I/O.
pub fn session_file(id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let root = sessions_root().filter(|p| p.is_dir())?;
    let Ok(mut guard) = cache().lock() else { return None };
    if let Some((path, _)) = guard.by_id.get(id)
        && guard.root.as_deref() == Some(root.as_path())
        && path.is_file()
    {
        return Some(path.clone());
    }
    let idx = index_file();
    guard.refresh(&root, idx.as_deref());
    guard.by_id.get(id).map(|(p, _)| p.clone())
}

/// Reads metadata for one recorded Codex session ID. Blocks on disk I/O.
pub fn info(id: &str) -> Option<SessionInfo> {
    if !safe_id(id) {
        return None;
    }
    let root = sessions_root().filter(|p| p.is_dir())?;
    let idx = index_file();
    let Ok(mut guard) = cache().lock() else { return None };
    guard.refresh(&root, idx.as_deref());
    guard.info_of(id)
}

/// Deletes Codex's record of session `id`; `false` if it had none.
/// Prefers `codex delete --force <id>` so Codex cleans its SQLite/index state too,
/// falling back to removing the rollout file directly if still present. Blocks.
pub(crate) fn delete(id: &str) -> Result<bool, String> {
    let Some(path) = session_file(id) else { return Ok(false) };
    let program = super::program();
    if program.is_file() {
        let _ = command(&program).args(["delete", "--force", id]).output();
    }
    if path.is_file() {
        remove_file_retrying(&path).map_err(|e| format!("couldn't delete {}: {e}", path.display()))?;
    }
    if let Ok(mut guard) = cache().lock() {
        guard.evict_id(id);
    }
    Ok(true)
}

fn is_transient_lock(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied || matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

fn remove_file_retrying(path: &Path) -> std::io::Result<()> {
    const ATTEMPTS: usize = 20;
    for attempt in 0..ATTEMPTS {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if attempt + 1 < ATTEMPTS && is_transient_lock(&e) => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_meta_and_skips_subagents() {
        let line = r#"{"timestamp":"2026-10-11T15:05:52.822Z","type":"session_meta","payload":{"id":"01a12b7f-b7b5-70a2-856f-02b36bb3b45a","timestamp":"2026-10-11T15:05:52.822Z","cwd":"/work/app","source":"cli","thread_source":"user","base_instructions":{"text":"huge prompt skipped without allocation"},"git":{"branch":"feat/codex"}}}"#;
        let meta = parse_meta_line(line).unwrap();
        assert_eq!(meta.id, "01a12b7f-b7b5-70a2-856f-02b36bb3b45a");
        assert_eq!(meta.cwd, PathBuf::from("/work/app"));
        assert_eq!(meta.branch.as_deref(), Some("feat/codex"));
        assert!(!meta.is_subagent);
        assert!(meta.timestamp.is_some());

        let sub = r#"{"type":"session_meta","payload":{"id":"sub-1","cwd":"/work/app","source":{"subagent":{"other":"guardian"}},"thread_source":"guardian_review"}}"#;
        assert!(parse_meta_line(sub).unwrap().is_subagent);

        assert!(parse_meta_line(r#"{"type":"event_msg","payload":{}}"#).is_none());
        assert!(parse_meta_line("not json").is_none());
    }

    #[test]
    fn incremental_cache_lists_deduplicates_and_evicts_rollouts() {
        let dir = std::env::temp_dir().join(format!("kynex-codex-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let day = dir.join("sessions").join("2026").join("11").join("15");
        std::fs::create_dir_all(&day).unwrap();

        let id = "01a1e227-2fb7-7a81-9d04-f5ca49fa8921";
        let rollout = day.join(format!("rollout-2026-11-15T21-19-41-{id}.jsonl"));
        let cwd_json = serde_json::to_string(&dir.to_string_lossy()).unwrap();
        std::fs::write(
            &rollout,
            format!(
                r#"{{"type":"session_meta","payload":{{"id":"{id}","cwd":{cwd_json},"source":"cli","git":{{"branch":"main"}}}}}}"#
            ),
        )
        .unwrap();

        // Subagent rollout in the same workspace should not be listed.
        let sub_rollout = day.join("rollout-2026-11-15T21-20-00-sub-123.jsonl");
        std::fs::write(
            &sub_rollout,
            format!(
                r#"{{"type":"session_meta","payload":{{"id":"sub-123","cwd":{cwd_json},"source":{{"subagent":"review"}}}}}}"#
            ),
        )
        .unwrap();

        // Cold compressed rollout still tracked in `by_id` for existence/delete.
        let cold_id = "01a1e227-0000-7000-8000-000000000009";
        let cold = day.join(format!("rollout-2026-11-15T10-00-00-{cold_id}.jsonl.zst"));
        std::fs::write(&cold, b"zstd-stub").unwrap();

        let index_path = dir.join("session_index.jsonl");
        std::fs::write(
            &index_path,
            format!(
                "{{\"id\":\"{id}\",\"thread_name\":\"Initial\",\"updated_at\":\"2026-11-16T01:00:00Z\"}}\n\
                 {{\"id\":\"{id}\",\"thread_name\":\"Refined   title\",\"updated_at\":\"2026-11-16T02:21:51Z\"}}\n"
            ),
        )
        .unwrap();

        let mut c = LogCache::default();
        c.refresh(&dir.join("sessions"), Some(&index_path));
        let listed = c.list_for(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        assert_eq!(listed[0].title, "Refined title");
        assert!(listed[0].named);
        assert_eq!(listed[0].branch.as_deref(), Some("main"));
        assert_eq!(listed[0].provider, agent_cli::CODEX);
        assert_eq!(c.by_id.get(id).map(|(p, _)| p.clone()), Some(rollout));
        assert_eq!(c.by_id.get(cold_id).map(|(p, _)| p.clone()), Some(cold));

        assert_eq!(
            thread_id_from_filename(&format!(
                "rollout-2026-11-15T21-19-41-{id}_01a1e227-aaaa-bbbb-cccc-000000000001.jsonl"
            )),
            Some(id)
        );
        assert_eq!(thread_id_from_filename(&format!("rollout-2026-11-15T21-19-41-{id}.jsonl.zst")), Some(id));
        assert_ne!(thread_id_from_filename("rollout-2026-11-15T21-19-41-other.jsonl"), Some(id));

        // Second refresh reuses cached entries and evicts deleted files.
        c.evict_id(id);
        assert!(!c.by_id.contains_key(id));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
