//! OpenAI's Codex CLI (`codex`): finding the binary, reading its rollout logs and session
//! index for the sessions tree, building zero-trust `notify` overrides, and installing/updating it.
//! Runs directly in an `agent_cli` terminal pane with its native TUI, sandbox, and auto-updater.

pub mod app_server;
pub mod log;
pub mod session;
pub mod setup;

use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

fn standalone_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = dirs::data_local_dir() {
            paths.push(local.join("Programs").join("OpenAI").join("Codex").join("bin").join("codex.exe"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = dirs::home_dir() {
            paths.push(home.join(".local").join("bin").join("codex"));
        }
        #[cfg(target_os = "macos")]
        {
            paths.push(PathBuf::from("/opt/homebrew/bin/codex"));
            paths.push(PathBuf::from("/usr/local/bin/codex"));
        }
    }
    paths
}

fn resolve_program() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        on_path("codex.exe")
            .or_else(|| standalone_paths().into_iter().find(|p| p.is_file()))
            .or_else(|| on_path("codex.cmd"))
    }
    #[cfg(not(windows))]
    {
        on_path("codex").or_else(|| standalone_paths().into_iter().find(|p| p.is_file()))
    }
}

fn program_cache() -> &'static RwLock<Option<Option<PathBuf>>> {
    static CACHE: OnceLock<RwLock<Option<Option<PathBuf>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

fn cached_program() -> Option<PathBuf> {
    if let Ok(guard) = program_cache().read()
        && let Some(found) = guard.as_ref()
    {
        return found.clone();
    }
    let found = resolve_program();
    if let Ok(mut guard) = program_cache().write() {
        *guard = Some(found.clone());
    }
    found
}

/// Where the `codex` binary is: on `PATH`, else the official standalone installer's location.
/// Cached in memory until [`recheck`].
pub fn program() -> PathBuf {
    cached_program().unwrap_or_else(|| PathBuf::from("codex"))
}

/// Whether a `codex` binary was found. Looked for once, and again after [`recheck`].
pub fn installed() -> bool {
    cached_program().is_some()
}

/// Looks for `codex` again on the next [`program`] / [`installed`]: after an install or update.
pub fn recheck() {
    if let Ok(mut guard) = program_cache().write() {
        *guard = None;
    }
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// Codex's home folder (`$CODEX_HOME`, else `~/.codex`).
pub(crate) fn home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    Some(dirs::home_dir()?.join(".codex"))
}

/// Whether the user's `$CODEX_HOME/config.toml` already defines a top-level `notify` key.
/// When it does, Kynex leaves their notification command alone instead of overriding it via `-c`.
pub fn user_has_notify_config() -> bool {
    let Some(path) = home().map(|h| h.join("config.toml")) else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| has_top_level_notify(&text))
}

pub(crate) fn has_top_level_notify(toml: &str) -> bool {
    for line in toml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            return false;
        }
        if let Some(rest) = trimmed.strip_prefix("notify")
            && rest.trim_start().starts_with('=')
        {
            return true;
        }
    }
    false
}

/// Formats a TOML `-c` override (`notify=[...]`) that invokes `<hook_bin> hook codex agent-turn-complete`
/// on turn completion without modifying `~/.codex/config.toml` or bypassing hook trust.
pub fn notify_config_override(hook_bin: &Path) -> String {
    let bin = toml_string(&hook_bin.to_string_lossy());
    format!("notify=[{bin},'hook','codex','agent-turn-complete']")
}

fn toml_string(s: &str) -> String {
    if !s.contains('\'') && !s.contains('\n') && !s.contains('\r') {
        format!("'{s}'")
    } else {
        let escaped = s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
        format!("\"{escaped}\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_top_level_notify_only_before_tables() {
        assert!(has_top_level_notify("notify = [\"echo\"]\n[features]\nhooks = true\n"));
        assert!(has_top_level_notify("# comment\n  notify=[\"echo\"]\n"));
        assert!(!has_top_level_notify("[tui]\nnotify = [\"echo\"]\n"));
        assert!(!has_top_level_notify("notify_on_idle = true\n"));
        assert!(!has_top_level_notify("# notify = [\"echo\"]\nmodel = \"gpt-5\"\n"));
    }

    #[test]
    fn formats_toml_notify_override_safely() {
        let win = notify_config_override(Path::new(r"C:\Users\me\AppData\Local\Programs\kynex\kynex.exe"));
        assert_eq!(
            win,
            r"notify=['C:\Users\me\AppData\Local\Programs\kynex\kynex.exe','hook','codex','agent-turn-complete']"
        );

        let quoted = notify_config_override(Path::new(r"C:\Users\o'neil\kynex.exe"));
        assert_eq!(quoted, r#"notify=["C:\\Users\\o'neil\\kynex.exe",'hook','codex','agent-turn-complete']"#);
    }
}
