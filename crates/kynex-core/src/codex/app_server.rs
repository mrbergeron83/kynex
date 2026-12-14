//! OpenAI Codex `app-server` (JSON-RPC 2.0 over stdio) protocol adapter for Kynex's
//! native chat pane.
//!
//! Speaks the `codex app-server --stdio` v2 protocol: handshake, thread lifecycle
//! (`thread/start`, `thread/resume`, `thread/fork`, `thread/revert`, `thread/compact/start`,
//! `thread/name/set`), turn lifecycle (`turn/start`, `turn/steer`, `turn/interrupt`),
//! model/skill/MCP/rate-limit discovery, image pasting & local image linking, and
//! bidirectional approval & `requestUserInput` responses.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;

use serde_json::{Value, json};

use crate::claude::commands::SlashCommand;
use crate::claude::mcp;
use crate::claude::session::{Answer, Attachment, ModelInfo, Preview, make_preview_from_bytes};
use crate::claude::todos::{self, Todo};
use crate::claude::usage;
use crate::project::{self, Mode};

/// A pending Codex server-to-client JSON-RPC request awaiting a user decision in `PromptView`.
#[derive(Clone, Debug)]
pub struct PendingRequest {
    /// Original JSON-RPC `id` (number or string), echoed verbatim in our response.
    pub rpc_id: Value,
    pub kind: PendingKind,
}

#[derive(Clone, Debug)]
pub enum PendingKind {
    CommandExecution {
        execpolicy_amendment: Option<Vec<String>>,
        network_amendment: Option<Value>,
    },
    FileChange,
    Permissions {
        requested: Value,
    },
    UserInput {
        /// Maps displayed question text -> Codex question `id`.
        question_ids: Vec<(String, String)>,
    },
    McpElicitation,
}

/// A turn queued locally while `thread/start` / `thread/resume` / `thread/fork` is still in flight.
pub struct QueuedTurn {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub shell_blocks: Vec<String>,
}

/// What kind of JSON-RPC request we sent, so responses route cleanly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutgoingKind {
    Initialize,
    ModelList,
    SkillsList,
    McpStatus,
    McpReload,
    RateLimits,
    ThreadStart,
    ThreadResume,
    ThreadFork,
    ThreadItemsList,
    SubagentItems(String),
    TurnStart,
    TurnSteer,
    TurnInterrupt,
    ReviewStart,
    ApproveGuardian,
    ThreadCompact,
    ThreadRevert,
    ThreadSetName,
}

/// Target for Codex's native `review/start` code-review flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewTarget {
    UncommittedChanges,
    BaseBranch(String),
    Commit { sha: String, title: Option<String> },
    Custom(String),
}

impl ReviewTarget {
    pub fn to_json(&self) -> Value {
        match self {
            Self::UncommittedChanges => json!({ "type": "uncommittedChanges" }),
            Self::BaseBranch(branch) => json!({ "type": "baseBranch", "branch": branch }),
            Self::Commit { sha, title } => json!({ "type": "commit", "sha": sha, "title": title }),
            Self::Custom(instructions) => json!({ "type": "custom", "instructions": instructions }),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::UncommittedChanges => "Review uncommitted changes".into(),
            Self::BaseBranch(b) => format!("Review changes against {b}"),
            Self::Commit { sha, title } => match title.as_deref().filter(|t| !t.is_empty()) {
                Some(t) => format!("Review commit {} ({t})", &sha[..sha.len().min(8)]),
                None => format!("Review commit {}", &sha[..sha.len().min(8)]),
            },
            Self::Custom(s) => format!("Review: {s}"),
        }
    }
}

/// Aggregated diff summary from `turn/diff/updated`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnDiff {
    pub add: usize,
    pub del: usize,
    pub files: Vec<String>,
    pub raw: String,
}

/// A Guardian auto-review denial that the user can inspect or approve & retry.
#[derive(Clone, Debug)]
pub struct GuardianDenial {
    pub review_id: String,
    pub summary: String,
    pub rationale: String,
    pub risk_level: Option<String>,
    pub event: Option<Value>,
}

/// A non-blocking notice from `codex app-server` (reroute, warning, configWarning, deprecation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub warning: bool,
    pub text: String,
}

/// Per-session state for a live `codex app-server --stdio` connection.
pub struct CodexState {
    next_rpc_id: u64,
    pub outgoing: HashMap<u64, OutgoingKind>,
    pub thread_id: Option<String>,
    pub active_turn_id: Option<String>,
    pub turn_started: Option<Instant>,
    /// Server-to-client requests waiting on the user, keyed by `Item::Permission::request_id`.
    pub pending_requests: HashMap<String, PendingRequest>,
    /// Live `itemId` -> index into `Session::items` for streaming updates.
    pub live_items: HashMap<String, usize>,
    /// Live `itemId` -> accumulated command stdout/stderr deltas while running.
    pub live_cmd_output: HashMap<String, String>,
    /// Live `itemId` -> latest MCP tool progress status line while running.
    pub live_mcp_progress: HashMap<String, String>,
    /// Live `itemId` -> latest `fileChange` payload (so `fileChange/requestApproval` can show diffs!).
    pub live_file_changes: HashMap<String, Value>,
    /// Turns queued before `thread/start` / `resume` / `fork` completed.
    pub pending_turns: Vec<QueuedTurn>,
    /// Pending `review/start` target queued while `thread/start` is still in flight.
    pub pending_review: Option<ReviewTarget>,
    /// Skills returned by `skills/list`: skill name -> `SKILL.md` path.
    pub skills: HashMap<String, PathBuf>,
    /// Slash commands accumulated from `skills/list` (held until merged with `models`).
    pub init_commands: Vec<SlashCommand>,
    /// Models accumulated from `model/list`.
    pub init_models: Vec<ModelInfo>,
    /// Whether `init` has already been handed to `Session::init`.
    pub init_emitted: bool,
    /// Live plan steps from `turn/plan/updated`, surfaced through `Session::todos()`.
    pub plan_todos: Vec<Todo>,
    /// Recorded user turns (`turn_id`, prompt text) for native `thread/revert` rewind.
    pub turn_points: Vec<(String, String)>,
    /// Effort level selected for this Codex session (empty = model default).
    pub effort: String,
    /// Whether this session already hydrated history from `thread/resume` or `thread/fork`.
    pub hydrated: bool,
}

impl Default for CodexState {
    fn default() -> Self {
        Self {
            next_rpc_id: 1,
            outgoing: HashMap::new(),
            thread_id: None,
            active_turn_id: None,
            turn_started: None,
            pending_requests: HashMap::new(),
            live_items: HashMap::new(),
            live_cmd_output: HashMap::new(),
            live_mcp_progress: HashMap::new(),
            live_file_changes: HashMap::new(),
            pending_turns: Vec::new(),
            pending_review: None,
            skills: HashMap::new(),
            init_commands: Vec::new(),
            init_models: Vec::new(),
            init_emitted: false,
            plan_todos: Vec::new(),
            turn_points: Vec::new(),
            effort: String::new(),
            hydrated: false,
        }
    }
}

impl CodexState {
    pub fn alloc_id(&mut self, kind: OutgoingKind) -> u64 {
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        self.outgoing.insert(id, kind);
        id
    }

    pub fn reset_connection(&mut self) {
        self.outgoing.clear();
        self.active_turn_id = None;
        self.turn_started = None;
        self.pending_requests.clear();
        self.live_items.clear();
        self.live_cmd_output.clear();
        self.live_mcp_progress.clear();
        self.live_file_changes.clear();
        self.pending_turns.clear();
        self.pending_review = None;
    }
}

/// Maps Kynex's [`Mode`] to Codex `approvalPolicy`, `sandbox` (thread-level `SandboxMode`),
/// `sandboxPolicy` (turn-level `SandboxPolicy`), and `approvalsReviewer`.
pub fn mode_params(mode: Mode) -> (&'static str, &'static str, Value, &'static str) {
    match mode {
        Mode::Manual | Mode::AcceptEdits => {
            ("on-request", "workspace-write", json!({ "type": "workspaceWrite" }), "user")
        }
        Mode::Auto => ("on-request", "workspace-write", json!({ "type": "workspaceWrite" }), "auto_review"),
        Mode::Plan => ("on-request", "read-only", json!({ "type": "readOnly" }), "user"),
        Mode::Bypass => ("never", "danger-full-access", json!({ "type": "dangerFullAccess" }), "user"),
    }
}

pub fn initialize_request(id: u64) -> Value {
    json!({
        "id": id,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "kynex",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": {
                "experimentalApi": true,
            }
        }
    })
}

pub fn initialized_notification() -> Value {
    json!({ "method": "initialized", "params": {} })
}

pub fn thread_start_request(id: u64, cwd: &Path, model: &str, mode: Mode) -> Value {
    let (approval, sandbox, _, reviewer) = mode_params(mode);
    let mut params = json!({
        "cwd": cwd.to_string_lossy(),
        "approvalPolicy": approval,
        "sandbox": sandbox,
        "approvalsReviewer": reviewer,
        "developerInstructions": crate::control::agent::NOTE,
    });
    if !model.trim().is_empty() {
        params["model"] = json!(model.trim());
    }
    json!({ "id": id, "method": "thread/start", "params": params })
}

pub fn thread_resume_request(id: u64, thread_id: &str, cwd: &Path, model: &str, mode: Mode) -> Value {
    let (approval, sandbox, _, reviewer) = mode_params(mode);
    let mut params = json!({
        "threadId": thread_id,
        "cwd": cwd.to_string_lossy(),
        "approvalPolicy": approval,
        "sandbox": sandbox,
        "approvalsReviewer": reviewer,
        "developerInstructions": crate::control::agent::NOTE,
    });
    if !model.trim().is_empty() {
        params["model"] = json!(model.trim());
    }
    json!({ "id": id, "method": "thread/resume", "params": params })
}

pub fn thread_fork_request(id: u64, thread_id: &str, cwd: &Path, model: &str, mode: Mode) -> Value {
    let (approval, sandbox, _, reviewer) = mode_params(mode);
    let mut params = json!({
        "threadId": thread_id,
        "cwd": cwd.to_string_lossy(),
        "approvalPolicy": approval,
        "sandbox": sandbox,
        "approvalsReviewer": reviewer,
        "developerInstructions": crate::control::agent::NOTE,
    });
    if !model.trim().is_empty() {
        params["model"] = json!(model.trim());
    }
    json!({ "id": id, "method": "thread/fork", "params": params })
}

#[allow(clippy::too_many_arguments)]
pub fn turn_start_request(
    id: u64,
    thread_id: &str,
    cwd: &Path,
    input: Vec<Value>,
    model: &str,
    effort: &str,
    mode: Mode,
    fast: bool,
    summary: &str,
) -> Value {
    let (approval, _, sandbox_policy, reviewer) = mode_params(mode);
    let mut params = json!({
        "threadId": thread_id,
        "cwd": cwd.to_string_lossy(),
        "input": input,
        "approvalPolicy": approval,
        "sandboxPolicy": sandbox_policy,
        "approvalsReviewer": reviewer,
    });
    if !model.trim().is_empty() {
        params["model"] = json!(model.trim());
    }
    if !effort.trim().is_empty() {
        params["effort"] = json!(effort.trim());
    }
    if fast {
        params["serviceTier"] = json!("fast");
    }
    if !summary.trim().is_empty() {
        params["summary"] = json!(summary.trim());
    }
    json!({ "id": id, "method": "turn/start", "params": params })
}

pub fn review_start_request(id: u64, thread_id: &str, target: &ReviewTarget) -> Value {
    json!({
        "id": id,
        "method": "review/start",
        "params": {
            "threadId": thread_id,
            "delivery": "inline",
            "target": target.to_json(),
        }
    })
}

pub fn approve_guardian_request(id: u64, thread_id: &str, event: Value) -> Value {
    json!({
        "id": id,
        "method": "thread/approveGuardianDeniedAction",
        "params": {
            "threadId": thread_id,
            "event": event,
        }
    })
}

pub fn mcp_reload_request(id: u64) -> Value {
    json!({ "id": id, "method": "config/mcpServer/reload", "params": {} })
}

pub fn turn_steer_request(id: u64, thread_id: &str, turn_id: &str, input: Vec<Value>) -> Value {
    json!({
        "id": id,
        "method": "turn/steer",
        "params": {
            "threadId": thread_id,
            "expectedTurnId": turn_id,
            "input": input,
        }
    })
}

pub fn turn_interrupt_request(id: u64, thread_id: &str, turn_id: &str) -> Value {
    json!({
        "id": id,
        "method": "turn/interrupt",
        "params": {
            "threadId": thread_id,
            "turnId": turn_id,
        }
    })
}

pub fn thread_compact_request(id: u64, thread_id: &str) -> Value {
    json!({ "id": id, "method": "thread/compact/start", "params": { "threadId": thread_id } })
}

pub fn thread_set_name_request(id: u64, thread_id: &str, name: &str) -> Value {
    json!({ "id": id, "method": "thread/name/set", "params": { "threadId": thread_id, "name": name } })
}

pub fn thread_revert_request(id: u64, thread_id: &str, before_turn_id: &str) -> Value {
    json!({
        "id": id,
        "method": "thread/revert",
        "params": {
            "threadId": thread_id,
            "beforeTurnId": before_turn_id,
        }
    })
}

pub fn thread_items_list_request(id: u64, thread_id: &str, cursor: Option<&str>) -> Value {
    let mut params = json!({ "threadId": thread_id, "sortDirection": "asc", "limit": 200 });
    if let Some(c) = cursor {
        params["cursor"] = json!(c);
    }
    json!({ "id": id, "method": "thread/items/list", "params": params })
}

pub fn rpc_response(rpc_id: &Value, result: Value) -> Value {
    json!({ "id": rpc_id, "result": result })
}

pub fn rpc_error(rpc_id: &Value, code: i64, message: &str) -> Value {
    json!({ "id": rpc_id, "error": { "code": code, "message": message } })
}

/// Builds Codex `UserInput[]` and transcript image previews from a user's message:
/// - Pasted clipboard images go as inline `data:<mime>;base64,...` (`type: "image"`).
/// - Dropped/picked image files on disk go as `localImage` (`type: "localImage"`).
/// - `@path/to/image.png` mentions in `text` that resolve to existing image files are
///   automatically linked as `localImage` inputs AND rendered as clickable previews.
/// - Leading `/skill-name` matching a known Codex skill attaches a `skill` input item.
pub fn build_user_inputs(
    cwd: &Path,
    text: &str,
    attachments: Vec<Attachment>,
    shell_blocks: &[String],
    skills: &HashMap<String, PathBuf>,
) -> (Vec<Value>, Vec<Preview>) {
    let mut inputs = Vec::new();
    let mut previews = Vec::new();
    let mut attached_paths: Vec<PathBuf> = Vec::new();

    for a in attachments {
        if let Some(p) = a.path.filter(|p| p.is_file()) {
            attached_paths.push(p.clone());
            inputs.push(json!({ "type": "localImage", "path": p.to_string_lossy() }));
        } else {
            let url = format!("data:{};base64,{}", a.media_type, a.base64);
            inputs.push(json!({ "type": "image", "url": url }));
        }
        previews.push(a.preview);
    }

    // Auto-link image files mentioned with `@path/to/img.png` or `path/to/img.png` in the prompt.
    for path in linked_image_paths(cwd, text) {
        if attached_paths.iter().any(|p| crate::workspace::same_folder(p, &path)) {
            continue;
        }
        attached_paths.push(path.clone());
        inputs.push(json!({ "type": "localImage", "path": path.to_string_lossy() }));
        if let Some(preview) = load_image_preview(&path) {
            previews.push(preview);
        }
    }

    // Attach skill inputs for leading `/skill-name` and inline `$skill-name` mentions.
    let mut attached_skills: Vec<String> = Vec::new();
    if let Some((name, _)) = crate::claude::commands::parse(text)
        && let Some(skill_path) = skills.get(name)
    {
        attached_skills.push(name.to_string());
        inputs.push(json!({
            "type": "skill",
            "name": name,
            "path": skill_path.to_string_lossy(),
        }));
    }
    for name in mentioned_skill_names(text) {
        if attached_skills.iter().any(|s| s == name) {
            continue;
        }
        if let Some(skill_path) = skills.get(name) {
            attached_skills.push(name.to_string());
            inputs.push(json!({
                "type": "skill",
                "name": name,
                "path": skill_path.to_string_lossy(),
            }));
        }
    }

    let mut combined = String::new();
    for block in shell_blocks {
        combined.push_str(block);
        combined.push('\n');
    }
    if !text.is_empty() {
        combined.push_str(text);
    }
    if !combined.is_empty() {
        inputs.push(json!({ "type": "text", "text": combined }));
    }

    (inputs, previews)
}

/// Extracts existing local image files referenced via `@path/to/image.png` (or `@"path with spaces.png"`)
/// in a prompt so Codex receives them visually as `localImage` items.
pub fn linked_image_paths(cwd: &Path, text: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'(') {
            let start = i + 1;
            let (raw, next) = if bytes.get(start) == Some(&b'"') {
                let s = start + 1;
                match text[s..].find('"') {
                    Some(end) => (&text[s..s + end], s + end + 1),
                    None => (&text[s..], bytes.len()),
                }
            } else {
                let end = text[start..]
                    .find(|c: char| c.is_whitespace() || matches!(c, ')' | ',' | ';' | '>' | ']'))
                    .map_or(bytes.len(), |off| start + off);
                (&text[start..end], end)
            };
            let clean = raw.trim_end_matches(['.', ':', '!', '?']);
            if !clean.is_empty() {
                let candidate = crate::links::resolve(cwd, clean);
                if crate::claude::attach::is_image(&candidate)
                    && candidate.is_file()
                    && !out.iter().any(|p| crate::workspace::same_folder(p, &candidate))
                {
                    out.push(candidate);
                }
            }
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

/// Decodes an image file on disk into a UI [`Preview`] thumbnail (if the app registered a maker).
pub fn load_image_preview(path: &Path) -> Option<Preview> {
    let bytes = std::fs::read(path).ok()?;
    let prepared = crate::claude::attach::prepare_image(&bytes).ok()?;
    make_preview_from_bytes("image/png", prepared.bytes)
}

/// Decodes an inline `data:image/...;base64,...` URL into a UI [`Preview`] thumbnail.
pub fn preview_from_data_url(url: &str) -> Option<Preview> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    let media_type = meta.strip_suffix(";base64")?;
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    make_preview_from_bytes(media_type, bytes)
}

/// Parses Codex's `model/list` result into Kynex's [`ModelInfo`] list (with a leading `default` entry).
pub fn parse_models(result: &Value) -> Vec<ModelInfo> {
    let mut out = Vec::new();
    let Some(list) = result["data"].as_array() else { return out };
    let first_visible = list.iter().find(|m| !m["hidden"].as_bool().unwrap_or(false));
    if let Some(def) = first_visible {
        let name = def["displayName"].as_str().or(def["model"].as_str()).unwrap_or("Codex");
        let desc = def["description"].as_str().unwrap_or("");
        let efforts = extract_efforts(def);
        out.push(ModelInfo {
            value: "default".into(),
            name: "Default".into(),
            description: if desc.is_empty() { name.to_string() } else { format!("{name} · {desc}") },
            efforts,
        });
    }
    for m in list {
        if m["hidden"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(value) = m["model"].as_str().or(m["id"].as_str()) else { continue };
        let name = m["displayName"].as_str().unwrap_or(value).to_string();
        let description = m["description"].as_str().unwrap_or("").to_string();
        let efforts = extract_efforts(m);
        out.push(ModelInfo { value: value.to_string(), name, description, efforts });
    }
    out
}

fn extract_efforts(m: &Value) -> Vec<String> {
    m["supportedReasoningEfforts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_string))
        .collect()
}

/// Parses Codex's `skills/list` result into slash commands and `name -> path` map.
pub fn parse_skills(result: &Value) -> (Vec<SlashCommand>, HashMap<String, PathBuf>) {
    let mut commands = codex_builtin_commands();
    let mut paths = HashMap::new();
    for entry in result["data"].as_array().into_iter().flatten() {
        for skill in entry["skills"].as_array().into_iter().flatten() {
            if skill["enabled"].as_bool() == Some(false) {
                continue;
            }
            let Some(name) = skill["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else { continue };
            let description = skill["description"].as_str().unwrap_or("").lines().next().unwrap_or("").trim();
            let short_desc: String = if description.chars().count() > 100 {
                format!("{}…", description.chars().take(100).collect::<String>())
            } else {
                description.to_string()
            };
            if let Some(p) = skill["path"].as_str().filter(|s| !s.is_empty()) {
                paths.insert(name.to_string(), PathBuf::from(p));
            }
            if !commands.iter().any(|c| c.name == name) {
                commands.push(SlashCommand {
                    name: name.to_string(),
                    description: short_desc,
                    argument_hint: String::new(),
                    aliases: Vec::new(),
                });
            }
        }
    }
    (commands, paths)
}

fn codex_builtin_commands() -> Vec<SlashCommand> {
    [
        ("review", "Run Codex's built-in code review", "[uncommitted|branch <name>|commit <sha>|<instructions>]"),
        ("fast", "Toggle Codex Fast mode (serviceTier: fast)", "[on|off]"),
        ("compact", "Summarize conversation to free context window", ""),
        ("clear", "Start a fresh Codex conversation in this pane", ""),
        ("fork", "Fork this conversation into a new session", ""),
        ("rewind", "Rewind conversation to an earlier message", ""),
        ("resume", "Open the sessions list to resume a conversation", ""),
        ("model", "Switch Codex model", "[model]"),
        ("effort", "Switch reasoning effort level", "[low|medium|high|xhigh|max]"),
        ("mode", "Switch approval / sandbox mode", ""),
    ]
    .into_iter()
    .map(|(name, desc, hint)| SlashCommand {
        name: name.into(),
        description: desc.into(),
        argument_hint: hint.into(),
        aliases: Vec::new(),
    })
    .collect()
}

/// Extracts `$skill-name` mentions from a user prompt.
pub fn mentioned_skill_names(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && (i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'(') {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_' | b':'))
            {
                end += 1;
            }
            if end > start {
                let name = &text[start..end];
                if !out.contains(&name) {
                    out.push(name);
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Parses a unified diff from `turn/diff/updated` into line stats and changed file paths.
pub fn parse_turn_diff(diff: &str) -> TurnDiff {
    let mut add = 0usize;
    let mut del = 0usize;
    let mut files: Vec<String> = Vec::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            let path = rest.split('\t').next().unwrap_or(rest).trim();
            let path = path.strip_prefix("b/").unwrap_or(path);
            if !path.is_empty() && path != "/dev/null" && !files.iter().any(|f| f == path) {
                files.push(path.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(b) = rest.split_whitespace().nth(1) {
                let path = b.strip_prefix("b/").unwrap_or(b);
                if !path.is_empty() && !files.iter().any(|f| f == path) {
                    files.push(path.to_string());
                }
            }
        } else if line.starts_with('+') && !line.starts_with("+++") {
            add += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            del += 1;
        }
    }
    TurnDiff { add, del, files, raw: diff.to_string() }
}

/// Human-readable summary of a `GuardianApprovalReviewAction` JSON object.
pub fn format_guardian_action(action: &Value) -> String {
    match action["type"].as_str() {
        Some("command") => action["command"].as_str().unwrap_or("shell command").to_string(),
        Some("execve") => {
            let prog = action["program"].as_str().unwrap_or("command");
            let argv = action["argv"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            if argv.is_empty() { prog.to_string() } else { argv }
        }
        Some("applyPatch") => {
            let n = action["files"].as_array().map_or(0, Vec::len);
            if n == 1 {
                action["files"][0].as_str().map(short_file_name).unwrap_or("file patch").to_string()
            } else if n > 1 {
                format!("patch {n} files")
            } else {
                "apply file patch".into()
            }
        }
        Some("networkAccess") => {
            let target = action["target"].as_str().unwrap_or("network");
            format!("network access to {target}")
        }
        Some("mcpToolCall") => {
            let server = action["server"].as_str().unwrap_or("mcp");
            let tool = action["toolName"].as_str().unwrap_or("tool");
            format!("{server} / {tool}")
        }
        Some(other) => other.to_string(),
        None => "blocked action".into(),
    }
}

/// Parses Codex's `mcpServerStatus/list` result into Kynex's MCP server & tool lists.
pub fn parse_mcp_servers(result: &Value) -> (Vec<mcp::Server>, BTreeMap<String, Vec<String>>) {
    let mut servers = Vec::new();
    let mut tools = BTreeMap::new();
    for s in result["data"].as_array().into_iter().flatten() {
        let Some(name) = s["name"].as_str().filter(|n| !n.is_empty()) else { continue };
        let status = if s["toolsError"].is_string() {
            mcp::Status::Failed
        } else if s["authStatus"].as_str() == Some("notLoggedIn") {
            mcp::Status::NeedsAuth
        } else if s["runtimeStatus"].as_str() == Some("pending") {
            mcp::Status::Pending
        } else {
            mcp::Status::Connected
        };
        servers.push(mcp::Server { name: name.to_string(), status });
        if let Some(obj) = s["tools"].as_object() {
            let mut list: Vec<String> = obj.keys().cloned().collect();
            list.sort();
            if !list.is_empty() {
                tools.insert(name.to_string(), list);
            }
        }
    }
    (servers, tools)
}

/// Parses Codex's `account/rateLimits/read` or `account/rateLimits/updated` payload into Kynex's [`usage::Limits`].
/// Maps windows by `windowDurationMins` (`>= 1440` mins -> weekly `seven_day`, `< 1440` -> `five_hour`),
/// falling back to `primary` -> `five_hour` and `secondary` -> `seven_day` when duration is absent.
pub fn parse_rate_limits(v: &Value) -> Option<usage::Limits> {
    let snap = if v["rateLimits"].is_object() { &v["rateLimits"] } else { v };
    let parse_win = |w: &Value| {
        if !w.is_object() {
            return None;
        }
        let used = (w["usedPercent"].as_f64()? / 100.0).clamp(0.0, 1.0);
        let resets_at = w["resetsAt"].as_u64().unwrap_or(0);
        let duration_mins = w["windowDurationMins"].as_u64();
        Some((usage::Window { used, resets_at, limited: used >= 1.0 }, duration_mins))
    };
    let mut five_hour = None;
    let mut seven_day = None;
    for (is_secondary, slot) in [(false, &snap["primary"]), (true, &snap["secondary"])] {
        let Some((win, duration_mins)) = parse_win(slot) else { continue };
        let is_weekly = match duration_mins {
            Some(mins) => mins >= 1440,
            None => is_secondary,
        };
        if is_weekly {
            seven_day.get_or_insert(win);
        } else {
            five_hour.get_or_insert(win);
        }
    }
    let limits = usage::Limits {
        five_hour,
        seven_day,
        fable: None,
        overage: snap["credits"]["hasCredits"].as_bool().unwrap_or(false),
    };
    (limits.five_hour.is_some() || limits.seven_day.is_some()).then_some(limits)
}

/// Parses `turn/plan/updated` steps into Kynex's [`Todo`] strip.
pub fn parse_plan(params: &Value) -> Vec<Todo> {
    params["plan"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let step = s["step"].as_str()?.trim();
            if step.is_empty() {
                return None;
            }
            let status = match s["status"].as_str() {
                Some("inProgress" | "in_progress") => todos::Status::InProgress,
                Some("completed") => todos::Status::Done,
                _ => todos::Status::Pending,
            };
            Some(Todo { id: String::new(), content: step.to_string(), active_form: String::new(), status })
        })
        .collect()
}

/// Summarizes a Codex `fileChange` `changes` array into `(summary, tool_input, edited_files)`
/// compatible with Kynex's `Patch` diff viewer and turn recap.
pub fn format_file_changes(changes: &[Value]) -> (String, Value, Vec<String>) {
    let mut files = Vec::new();
    let mut normalized = Vec::new();
    for ch in changes {
        let Some(path) = ch["path"].as_str().filter(|p| !p.is_empty()) else { continue };
        files.push(path.to_string());
        let kind = ch["kind"]["type"].as_str().unwrap_or("update");
        let diff = ch["diff"].as_str().unwrap_or("");
        normalized.push(json!({ "path": path, "kind": kind, "diff": diff }));
    }
    let summary = match files.as_slice() {
        [] => "file changes".into(),
        [only] => short_file_name(only).to_string(),
        [first, rest @ ..] => format!("{} +{} more", short_file_name(first), rest.len()),
    };
    let mut input = json!({ "changes": normalized });
    if let Some(first) = files.first() {
        input["file_path"] = json!(first);
    }
    (summary, input, files)
}

fn short_file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).unwrap_or(path)
}

/// Builds the JSON-RPC `result` object answering a pending Codex server request.
pub fn approval_response(pending: &PendingRequest, answer: &Answer) -> Value {
    match &pending.kind {
        PendingKind::CommandExecution { execpolicy_amendment, network_amendment } => {
            let decision = match answer {
                Answer::Once | Answer::AllowRules(_) | Answer::Server | Answer::Plan(_) | Answer::Questions(_) => {
                    json!("accept")
                }
                Answer::Session => json!("acceptForSession"),
                Answer::Project => {
                    if let Some(amend) = execpolicy_amendment.as_ref().filter(|a| !a.is_empty()) {
                        json!({ "acceptWithExecpolicyAmendment": { "execpolicy_amendment": amend } })
                    } else if let Some(net) = network_amendment {
                        json!({ "applyNetworkPolicyAmendment": { "network_policy_amendment": net } })
                    } else {
                        json!("acceptForSession")
                    }
                }
                Answer::Deny(feedback) if feedback.trim().is_empty() => json!("cancel"),
                Answer::Deny(_) => json!("decline"),
            };
            json!({ "decision": decision })
        }
        PendingKind::FileChange => {
            let decision = match answer {
                Answer::Once | Answer::AllowRules(_) | Answer::Server | Answer::Plan(_) | Answer::Questions(_) => {
                    json!("accept")
                }
                Answer::Session | Answer::Project => json!("acceptForSession"),
                Answer::Deny(feedback) if feedback.trim().is_empty() => json!("cancel"),
                Answer::Deny(_) => json!("decline"),
            };
            json!({ "decision": decision })
        }
        PendingKind::Permissions { requested } => match answer {
            Answer::Deny(_) => json!({ "permissions": {} }),
            Answer::Session | Answer::Project => json!({ "permissions": requested, "scope": "session" }),
            _ => json!({ "permissions": requested, "scope": "turn" }),
        },
        PendingKind::UserInput { question_ids } => {
            let mut answers = serde_json::Map::new();
            if let Answer::Questions(chosen) = answer {
                for (q_text, q_id) in question_ids {
                    if let Some(val) = chosen.get(q_text).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                        // Codex questions are single-select. Commas belong to the answer.
                        answers.insert(q_id.clone(), json!({ "answers": [val] }));
                    }
                }
            }
            json!({ "answers": answers })
        }
        PendingKind::McpElicitation => match answer {
            Answer::Deny(feedback) if feedback.trim().is_empty() => json!({ "action": "cancel", "content": null }),
            Answer::Deny(_) => json!({ "action": "decline", "content": null }),
            _ => json!({ "action": "accept", "content": {} }),
        },
    }
}

/// Convert question requests and async agent messages into the shared question form.
/// Only requests have question IDs that need to be echoed in the response.
pub fn build_ask_user_input(params: &Value) -> (Value, Vec<(String, String)>) {
    let message = params["type"] == "agentMessage";
    let mut questions = Vec::new();
    let mut question_ids = Vec::new();
    for q in params["questions"].as_array().into_iter().flatten() {
        let field = if message { "title" } else { "question" };
        let Some(title) = q[field].as_str().map(str::trim).filter(|s| !s.is_empty()) else { continue };
        // The shared form keys answers by question text. Keep repeated titles distinct.
        let mut text = title.to_string();
        let mut n = 1;
        while questions.iter().any(|v: &Value| v["question"] == text) {
            n += 1;
            text = format!("{title} ({n})");
        }
        if !message {
            let Some(id) = q["id"].as_str() else { continue };
            question_ids.push((text.clone(), id.to_string()));
        }
        let options: Vec<Value> = q["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| {
                let label = o.as_str().or_else(|| o["label"].as_str()).filter(|s| !s.trim().is_empty())?;
                Some(json!({ "label": label, "description": o["description"].as_str().unwrap_or("") }))
            })
            .collect();
        questions.push(json!({
            "question": text,
            "header": q["header"].as_str().unwrap_or(""),
            "isSecret": q["isSecret"] == true && !message,
            "multiSelect": false,
            "options": options,
        }));
    }
    (json!({ "questions": questions }), question_ids)
}

/// One-shot `codex app-server --stdio` probe returning the account's Codex models.
/// Costs nothing; call off the UI thread when `saved_models()` is empty.
pub fn list_models() -> Result<Vec<ModelInfo>, String> {
    let program = super::program();
    if !program.is_file() {
        return Err("Codex CLI isn't installed.".into());
    }
    let mut cmd = crate::cli::command(&program);
    cmd.args(["app-server", "--stdio"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child =
        crate::process::dies_with_parent(&mut cmd).spawn().map_err(|e| format!("failed to start `codex`: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin on codex app-server")?;
    let stdout = child.stdout.take().ok_or("no stdout on codex app-server")?;
    let mut reader = BufReader::new(stdout);
    let _ = writeln!(stdin, "{}", initialize_request(1));
    let _ = stdin.flush();
    let mut line = String::new();
    let mut models = Vec::new();
    let mut initialized = false;
    while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if !initialized && v["id"] == 1 {
                initialized = true;
                let _ = writeln!(stdin, "{}", initialized_notification());
                let _ = writeln!(stdin, "{}", json!({ "id": 2, "method": "model/list", "params": {} }));
                let _ = stdin.flush();
            } else if v["id"] == 2 {
                models = parse_models(&v["result"]);
                break;
            }
        }
        line.clear();
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    if models.is_empty() {
        return Err("no models in Codex model/list response".into());
    }
    Ok(models)
}

/// The Codex models last reported by a session, saved to `codex_models.json`. Blocks on disk I/O.
pub fn saved_models() -> Vec<ModelInfo> {
    let path = crate::paths::data_dir().join("codex_models.json");
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Saves Codex models for [`saved_models`]. Blocks on disk I/O.
pub fn save_models(models: &[ModelInfo]) -> Result<(), String> {
    let dir = crate::paths::data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    project::write_json(&dir.join("codex_models.json"), &models)
}

/// One-shot `codex app-server --stdio` probe returning the account's Codex rate limits.
/// Costs zero tokens; call off the UI thread on startup or after a `Codex CLI` terminal turn.
pub fn read_rate_limits() -> Result<Option<usage::Limits>, String> {
    let program = super::program();
    if !program.is_file() {
        return Ok(None);
    }
    let mut cmd = crate::cli::command(&program);
    cmd.args(["app-server", "--stdio"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child =
        crate::process::dies_with_parent(&mut cmd).spawn().map_err(|e| format!("failed to start `codex`: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin on codex app-server")?;
    let stdout = child.stdout.take().ok_or("no stdout on codex app-server")?;
    let mut reader = BufReader::new(stdout);
    let _ = writeln!(stdin, "{}", initialize_request(1));
    let _ = stdin.flush();
    let mut line = String::new();
    let mut limits = None;
    let mut initialized = false;
    while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            if !initialized && v["id"] == 1 {
                initialized = true;
                let _ = writeln!(stdin, "{}", initialized_notification());
                let _ = writeln!(stdin, "{}", json!({ "id": 2, "method": "account/rateLimits/read", "params": {} }));
                let _ = stdin.flush();
            } else if v["id"] == 2 {
                if v.get("result").is_some_and(|r| !r.is_null()) {
                    limits = parse_rate_limits(&v["result"]);
                }
                break;
            }
        }
        line.clear();
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    Ok(limits)
}

/// The Codex rate limits last reported, saved to `codex_usage.json`. Blocks on disk I/O.
pub fn saved_rate_limits() -> Option<usage::Limits> {
    let path = crate::paths::data_dir().join("codex_usage.json");
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Saves Codex rate limits to `codex_usage.json` for the next launch. Blocks on disk I/O.
pub fn save_rate_limits(limits: &usage::Limits) {
    let dir = crate::paths::data_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = project::write_json(&dir.join("codex_usage.json"), limits);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_models_with_default_and_efforts() {
        let res = json!({
            "data": [
                {
                    "id": "gpt-6.3-astra",
                    "model": "gpt-6.3-astra",
                    "displayName": "GPT-6.3-Astra",
                    "description": "Most capable.",
                    "hidden": false,
                    "supportedReasoningEfforts": [
                        { "reasoningEffort": "low" },
                        { "reasoningEffort": "high" },
                        { "reasoningEffort": "xhigh" }
                    ]
                },
                {
                    "id": "hidden-model",
                    "model": "hidden-model",
                    "displayName": "Hidden",
                    "hidden": true
                }
            ]
        });
        let models = parse_models(&res);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].value, "default");
        assert_eq!(models[0].description, "GPT-6.3-Astra · Most capable.");
        assert_eq!(models[0].efforts, ["low", "high", "xhigh"]);
        assert_eq!(models[1].value, "gpt-6.3-astra");
        assert_eq!(models[1].name, "GPT-6.3-Astra");
    }

    #[test]
    fn parses_rate_limits_and_plan_steps() {
        let rl = json!({
            "rateLimits": {
                "primary": { "usedPercent": 42, "resetsAt": 1900000000 },
                "secondary": { "usedPercent": 100, "resetsAt": 1900500000 }
            }
        });
        let limits = parse_rate_limits(&rl).unwrap();
        assert!((limits.five_hour.unwrap().used - 0.42).abs() < 1e-6);
        assert!(limits.seven_day.unwrap().limited);

        // Weekly-only plan (e.g. prolite) reports 10080-minute window in `primary`.
        let weekly_only = json!({
            "rateLimits": {
                "primary": { "usedPercent": 4, "windowDurationMins": 10080, "resetsAt": 1900500000 },
                "secondary": null
            }
        });
        let limits = parse_rate_limits(&weekly_only).unwrap();
        assert!(limits.five_hour.is_none());
        assert!((limits.seven_day.unwrap().used - 0.04).abs() < 1e-6);

        let plan = parse_plan(&json!({
            "plan": [
                { "step": "Read files", "status": "completed" },
                { "step": "Write patch", "status": "inProgress" },
                { "step": "Run tests", "status": "pending" }
            ]
        }));
        assert_eq!(plan.len(), 3);
        assert_eq!(plan[0].status, todos::Status::Done);
        assert_eq!(plan[1].status, todos::Status::InProgress);
        assert_eq!(plan[2].status, todos::Status::Pending);
    }

    #[test]
    fn maps_approval_and_user_input_responses() {
        let cmd_req = PendingRequest {
            rpc_id: json!(7),
            kind: PendingKind::CommandExecution {
                execpolicy_amendment: Some(vec!["cargo".into(), "test".into()]),
                network_amendment: None,
            },
        };
        assert_eq!(approval_response(&cmd_req, &Answer::Once), json!({ "decision": "accept" }));
        assert_eq!(approval_response(&cmd_req, &Answer::Session), json!({ "decision": "acceptForSession" }));
        assert_eq!(
            approval_response(&cmd_req, &Answer::Project),
            json!({ "decision": { "acceptWithExecpolicyAmendment": { "execpolicy_amendment": ["cargo", "test"] } } })
        );
        assert_eq!(approval_response(&cmd_req, &Answer::Deny(String::new())), json!({ "decision": "cancel" }));
        assert_eq!(
            approval_response(&cmd_req, &Answer::Deny("use rg instead".into())),
            json!({ "decision": "decline" })
        );

        let (ask_in, ids) = build_ask_user_input(&json!({
            "questions": [{
                "id": "q1",
                "header": "Database",
                "question": "Which DB?",
                "options": [
                    { "label": "SQLite", "description": "Local file" },
                    { "label": "Postgres", "description": "Server" }
                ]
            }]
        }));
        assert_eq!(ask_in["questions"][0]["header"], "Database");
        let q_req = PendingRequest { rpc_id: json!("req-2"), kind: PendingKind::UserInput { question_ids: ids } };
        let mut answers = serde_json::Map::new();
        answers.insert("Which DB?".into(), json!("SQLite"));
        assert_eq!(
            approval_response(&q_req, &Answer::Questions(answers)),
            json!({ "answers": { "q1": { "answers": ["SQLite"] } } })
        );
    }

    #[test]
    fn links_at_mentioned_images_on_disk() {
        let dir = std::env::temp_dir().join(format!("kynex-codex-imglink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("shot.png");
        std::fs::write(&img, b"fake").unwrap();

        let found = linked_image_paths(&dir, "Look at @shot.png and @missing.png please.");
        assert_eq!(found, vec![img]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
