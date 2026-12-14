//! Configuration and events between [`super::CodexPane`] and `KynexApp` (`src/app/codex_chat.rs`).

use std::path::PathBuf;

use kynex_core::agent_panes::AgentState;

pub use crate::chat_ui::{SettingsPage, SharedHistory};

/// What a [`super::CodexPane`] starts with.
#[derive(Clone, Debug)]
pub struct CodexChatConfig {
    pub workspace: PathBuf,
    pub model: Option<String>,
    pub resume_session_id: Option<String>,
    pub fork_from: Option<String>,
    pub title: Option<String>,
    pub given_name: Option<String>,
    pub history: SharedHistory,
    pub extra_env: Vec<(String, String)>,
}

/// Events a [`super::CodexPane`] emits to `KynexApp`.
#[derive(Clone, Debug)]
pub enum CodexChatEvent {
    StatusChanged { state: AgentState, detail: String },
    SessionId(String),
    TitleChanged(String),
    Rename(String),
    TurnFinished,
    SubagentsChanged,
    ForkRequested { from_session_id: String },
    RunInTerminal { command: String, shell: Option<kynex_core::terminal::ShellKind> },
    OpenFileChanges { cwd: PathBuf, path: PathBuf },
    Toast(kynex_core::toasts::Toast),
    NewSession,
    ShowSessions,
    OpenSettings(SettingsPage),
    ProjectSettingsChanged(PathBuf),
    ModelPinned(Option<String>),
    LimitsReported(kynex_core::claude::usage::Limits),
}
