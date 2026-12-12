//! Setting Codex CLI up from Kynex, so nobody needs a terminal: installing
//! `codex` with OpenAI's official script, checking login status, signing in/out,
//! checking npm releases, and running `codex update`.

use crate::cli::{Login, command, last_line};

/// npm registry endpoint for the newest `@openai/codex` release.
const NPM_LATEST_URL: &str = "https://registry.npmjs.org/@openai/codex/latest";

/// Where Codex stands on this machine.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// No `codex` found.
    Missing,
    /// Installed (this version), nobody signed in.
    SignedOut(String),
    /// Installed and signed in (ChatGPT/OpenAI login or `OPENAI_API_KEY`).
    Ready(String),
}

impl Status {
    /// In words, for Settings: "Codex CLI 0.153.4 · signed in".
    pub fn describe(&self) -> String {
        match self {
            Status::Missing => "Codex CLI isn't installed.".into(),
            Status::SignedOut(v) => format!("Codex CLI {v} · not signed in"),
            Status::Ready(v) => format!("Codex CLI {v} · signed in"),
        }
    }
}

/// Where Codex stands. Blocks on `codex --version` and `codex login status`.
pub fn status() -> Status {
    let program = super::program();
    if !program.is_file() {
        return Status::Missing;
    }
    let version = command(&program)
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| version_in(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_else(|| "(unknown version)".into());
    if is_signed_in(&program) { Status::Ready(version) } else { Status::SignedOut(version) }
}

fn is_signed_in(program: &std::path::Path) -> bool {
    if std::env::var_os("OPENAI_API_KEY").is_some_and(|k| !k.is_empty()) {
        return true;
    }
    // Fast path for file-backed auth (`~/.codex/auth.json`): avoids spawning a second subprocess.
    if super::home().map(|h| h.join("auth.json")).and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() > 2) {
        return true;
    }
    // Fall back to `codex login status` for OS keychain / keyring auth storage.
    command(program).args(["login", "status"]).output().is_ok_and(|out| out.status.success())
}

/// The version in `codex --version`'s output: "codex-cli 0.153.4".
pub(crate) fn version_in(text: &str) -> Option<String> {
    for word in text.split_whitespace() {
        let trimmed = word.trim_start_matches('v');
        if trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) && crate::cli::parse(trimmed).is_some() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Installs Codex CLI with OpenAI's official script (PowerShell on Windows, sh elsewhere).
/// Blocks until it's done.
pub fn install() -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut c = command("powershell");
        c.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "irm https://chatgpt.com/codex/install.ps1 | iex",
        ]);
        c
    } else {
        let mut c = command("sh");
        c.args(["-c", "curl -fsSL https://chatgpt.com/codex/install.sh | sh"]);
        c
    };
    let out =
        cmd.env("CODEX_NON_INTERACTIVE", "1").output().map_err(|e| format!("couldn't start the installer: {e}"))?;
    super::recheck();
    if !out.status.success() || !super::installed() {
        return Err(format!(
            "The Codex CLI installer failed: {}",
            last_line(&out.stderr).or(last_line(&out.stdout)).unwrap_or_default()
        ));
    }
    Ok(())
}

/// Starts `codex login` in the browser; watch it with [`Login::finished`].
pub fn login() -> Result<Login, String> {
    let mut cmd = command(super::program());
    cmd.arg("login");
    Login::run(cmd, "`codex login`")
}

/// Signs Codex out (`codex logout`). Blocks.
pub fn logout() -> Result<(), String> {
    let out = command(super::program()).arg("logout").output().map_err(|e| format!("failed to start `codex`: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!("Couldn't sign Codex out: {}", last_line(&out.stderr).or(last_line(&out.stdout)).unwrap_or_default()))
}

/// The installed Codex CLI version, from `codex --version`. Blocks.
pub fn installed_version() -> Result<String, String> {
    let program = super::program();
    if !program.is_file() {
        return Err("Codex CLI isn't installed.".into());
    }
    let out = command(&program).arg("--version").output().map_err(|e| format!("failed to start `codex`: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    version_in(&text).ok_or_else(|| format!("unexpected `codex --version` output: {}", text.trim()))
}

/// GitHub releases endpoint used by Codex's standalone updater (`rust-v<ver>` tags).
const GITHUB_LATEST_URL: &str = "https://api.github.com/repos/openai/codex/releases/latest";

pub(crate) fn parse_latest_version(json: &[u8]) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| format!("bad Codex release metadata: {e}"))?;
    let raw = v["version"]
        .as_str()
        .or_else(|| v["tag_name"].as_str().and_then(|t| t.strip_prefix("rust-v").or_else(|| t.strip_prefix('v'))))
        .map(str::trim)
        .filter(|s| crate::cli::parse(s).is_some())
        .ok_or_else(|| "no valid `version` in Codex release metadata".to_string())?;
    Ok(raw.to_string())
}

/// The newest Codex CLI release: queries npm (no rate limit), falling back to GitHub Releases
/// (`openai/codex`, matching Codex's own standalone updater). Uses `curl`, same as `cli.rs`.
pub fn latest_version() -> Result<String, String> {
    let fetch = |url: &str| {
        let out = command("curl")
            .args(["-fsSL", "--max-time", "15", "-H", "User-Agent: kynex", url])
            .output()
            .map_err(|e| format!("failed to start `curl`: {e}"))?;
        if !out.status.success() {
            return Err(format!("couldn't fetch Codex releases: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        parse_latest_version(&out.stdout)
    };
    fetch(NPM_LATEST_URL).or_else(|_| fetch(GITHUB_LATEST_URL))
}

/// The installed `codex` version and the newest published release. Blocks.
pub fn check() -> Result<(String, String), String> {
    Ok((installed_version()?, latest_version()?))
}

/// Runs `codex update` non-interactively and returns the version installed afterwards. Blocks.
pub fn update() -> Result<String, String> {
    let out = command(super::program())
        .arg("update")
        .env("CODEX_NON_INTERACTIVE", "1")
        .output()
        .map_err(|e| format!("failed to start `codex update`: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "`codex update` failed: {}",
            last_line(&out.stderr).or(last_line(&out.stdout)).unwrap_or_default()
        ));
    }
    super::recheck();
    match status() {
        Status::Ready(v) | Status::SignedOut(v) => Ok(v),
        Status::Missing => Err("Codex CLI wasn't found after updating.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_version() {
        assert_eq!(version_in("codex-cli 0.153.4\n").as_deref(), Some("0.153.4"));
        assert_eq!(version_in("codex 0.177.3").as_deref(), Some("0.177.3"));
        assert_eq!(version_in("v0.153.4").as_deref(), Some("0.153.4"));
        assert_eq!(version_in("error: nope"), None);
        assert_eq!(version_in(""), None);
    }

    #[test]
    fn says_where_it_stands() {
        assert_eq!(Status::Ready("0.153.4".into()).describe(), "Codex CLI 0.153.4 · signed in");
        assert!(Status::SignedOut("0.153.4".into()).describe().contains("not signed in"));
        assert!(Status::Missing.describe().contains("isn't installed"));
    }

    #[test]
    fn parses_npm_and_github_latest_json() {
        let meta = br#"{"name":"@openai/codex","version":"0.177.3"}"#;
        assert_eq!(parse_latest_version(meta), Ok("0.177.3".into()));
        let gh = br#"{"tag_name":"rust-v0.177.3"}"#;
        assert_eq!(parse_latest_version(gh), Ok("0.177.3".into()));
        assert!(parse_latest_version(br#"{"version":"not-a-version"}"#).is_err());
        assert!(parse_latest_version(b"not json").is_err());
    }
}
