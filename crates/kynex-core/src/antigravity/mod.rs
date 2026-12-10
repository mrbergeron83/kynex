//! Google's Antigravity CLI (`agy`): finding the binary, OpenRouter gateway environment
//! variables (preserving `agy`'s own auto-updater), conversation storage lookups, and setup.

pub mod setup;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

/// OpenRouter's OpenAI-compatible API, for `agy`'s gateway override.
pub const GATEWAY_URL: &str = "https://openrouter.ai/api/v1";

fn exe() -> &'static str {
    if cfg!(windows) { "agy.exe" } else { "agy" }
}

fn install_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        dirs::data_local_dir().map(|d| d.join("agy").join("bin"))
    } else {
        dirs::home_dir().map(|h| h.join(".local").join("bin"))
    }
}

/// Where the `agy` binary is: on `PATH`, else where the installer puts it.
pub fn program() -> PathBuf {
    let exe = exe();
    on_path(exe).unwrap_or_else(|| {
        install_dir().map(|d| d.join(exe)).filter(|p| p.is_file()).unwrap_or_else(|| PathBuf::from(exe))
    })
}

/// Whether an `agy` binary was found. Looked for once, and again after [`recheck`].
pub fn installed() -> bool {
    match FOUND.load(Ordering::Relaxed) {
        0 => {
            let found = program().is_file();
            FOUND.store(if found { 2 } else { 1 }, Ordering::Relaxed);
            found
        }
        n => n == 2,
    }
}

static FOUND: AtomicU8 = AtomicU8::new(0);

/// Looks for `agy` again on the next [`installed`]: after an install.
pub fn recheck() {
    FOUND.store(0, Ordering::Relaxed);
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file())
}

/// The variables that put `agy` on OpenRouter with `key`, keeping `agy`'s own auto-updater intact.
pub fn gateway_env(key: &str) -> [(&'static str, String); 4] {
    [
        ("AGY_LLM_GATEWAY_URL", GATEWAY_URL.to_string()),
        ("AGY_LLM_GATEWAY_WIRE_PROTOCOL", "openai".to_string()),
        ("AGY_LLM_GATEWAY_API_KEY", key.trim().to_string()),
        ("AGY_ACP_ENABLE_GATEWAY_AUTH", "1".to_string()),
    ]
}

/// `agy`'s own folder: `~/.gemini/antigravity-cli`.
fn home() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".gemini").join("antigravity-cli"))
}

/// The file `agy` keeps conversation `id` in (`conversations/<id>.db`), if it's there.
/// Blocks on a file system lookup.
pub fn conversation_file(id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains(['/', '\\', '.']) {
        return None;
    }
    home().map(|h| h.join("conversations").join(format!("{id}.db"))).filter(|p| p.is_file())
}

/// Whether `agy`'s conversations folder can be read, so a missing file means a conversation is gone.
pub fn readable() -> bool {
    home().is_some_and(|h| std::fs::read_dir(h.join("conversations")).is_ok())
}

/// Deletes conversation `id` from `agy`'s records, with its working folder. `false` when none.
pub fn delete(id: &str) -> Result<bool, String> {
    let Some(h) = home() else { return Ok(false) };
    delete_in(&h, id)
}

fn delete_in(home: &std::path::Path, id: &str) -> Result<bool, String> {
    if id.is_empty() || id.contains(['/', '\\', '.']) {
        return Ok(false);
    }
    let db = home.join("conversations").join(format!("{id}.db"));
    if !db.is_file() {
        return Ok(false);
    }
    remove_file_retrying(&db).map_err(|e| format!("couldn't delete {}: {e}", db.display()))?;
    for extra in ["db-shm", "db-wal"] {
        let _ = remove_file_retrying(&db.with_extension(extra));
    }
    let brain = home.join("brain").join(id);
    if brain.exists() {
        let _ = remove_dir_retrying(&brain);
    }
    Ok(true)
}

fn is_transient_lock(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::PermissionDenied || matches!(err.raw_os_error(), Some(5 | 32 | 33))
}

fn remove_file_retrying(path: &std::path::Path) -> std::io::Result<()> {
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

fn remove_dir_retrying(path: &std::path::Path) -> std::io::Result<()> {
    const ATTEMPTS: usize = 10;
    for attempt in 0..ATTEMPTS {
        match std::fs::remove_dir_all(path) {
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
    fn gateway_env_points_to_openrouter_without_disabling_auto_update() {
        let env = gateway_env(" sk-or-test \n");
        assert!(env.iter().any(|(k, v)| *k == "AGY_LLM_GATEWAY_URL" && v == GATEWAY_URL));
        assert!(env.iter().any(|(k, v)| *k == "AGY_LLM_GATEWAY_WIRE_PROTOCOL" && v == "openai"));
        assert!(env.iter().any(|(k, v)| *k == "AGY_LLM_GATEWAY_API_KEY" && v == "sk-or-test"));
        assert!(!env.iter().any(|(k, _)| *k == "AGY_CLI_DISABLE_AUTO_UPDATE"));
    }

    #[test]
    fn delete_removes_db_sidecars_and_brain_dir_even_after_brief_lock() {
        let dir = std::env::temp_dir().join(format!("kynex-agy-delete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let convs = dir.join("conversations");
        let brain = dir.join("brain").join("conv-1");
        std::fs::create_dir_all(&convs).unwrap();
        std::fs::create_dir_all(&brain).unwrap();
        let db = convs.join("conv-1.db");
        std::fs::write(&db, b"sqlite").unwrap();
        std::fs::write(convs.join("conv-1.db-wal"), b"wal").unwrap();
        std::fs::write(convs.join("conv-1.db-shm"), b"shm").unwrap();
        std::fs::write(brain.join("note.md"), b"hi").unwrap();

        // Hold the file briefly on another thread (simulating agy.exe shutting down on Windows).
        let locked = std::fs::File::open(&db).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(120));
            drop(locked);
        });

        assert!(delete_in(&dir, "conv-1").unwrap());
        releaser.join().unwrap();
        assert!(!db.exists());
        assert!(!convs.join("conv-1.db-wal").exists());
        assert!(!convs.join("conv-1.db-shm").exists());
        assert!(!brain.exists());
        assert!(!delete_in(&dir, "conv-1").unwrap());
        assert!(!delete_in(&dir, "../escape").unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
