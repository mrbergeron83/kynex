//! Live native Codex chat hosting (`CodexPane`), parallel to `src/app/claude_chat.rs`.
//!
//! Spawns `CodexPane` instances and translates `CodexChatEvent` into Kynex app state
//! (pane headers, status lamps, Sessions tree, Agents pane, OS alerts, Keep Awake,
//! and separate Codex usage-limit meters).

use std::path::PathBuf;

use gpui::{AppContext, Context, Window};
use kynex_core::agent_cli;
use kynex_core::agent_panes::AgentState;
use kynex_core::control::agent as control_agent;
use kynex_core::layout::PaneId;
use kynex_core::tiling::AgentCliPane;
use kynex_core::workspace::same_folder;

use super::KynexApp;
use super::agent_cli::AgentId;
use super::claude_chat::{ChatView, LiveClaudeChat};
use crate::chat_ui::SettingsPage;
use crate::codex_pane::{CodexChatConfig, CodexChatEvent, CodexPane};

impl KynexApp {
    /// Launches a native [`CodexPane`] and mounts it in `pane` of workspace `ws`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn launch_codex_chat(
        &mut self,
        pane: PaneId,
        ws: PathBuf,
        resume_session: Option<String>,
        fork_from: Option<String>,
        model: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let provider_id = agent_cli::CODEX.to_string();
        let default_model = model.filter(|m| !m.trim().is_empty());

        self.detach_pane_agent(pane, cx);
        self.detach_pane_claude_chat(pane);

        let agent_id = self.alloc_agent_id();
        let mut extra_env = vec![
            (control_agent::PANE_VAR.to_string(), pane.to_string()),
            (control_agent::SESSION_VAR.to_string(), agent_id.to_string()),
            (control_agent::WORKSPACE_VAR.to_string(), ws.to_string_lossy().into_owned()),
            ("KYNEX_PROVIDER".to_string(), provider_id.clone()),
        ];
        if let Some(addr) = self.control.as_ref().map(|c| c.address().to_string()) {
            extra_env.push((control_agent::CONTROL_VAR.to_string(), addr));
        }

        let title = resume_session.as_ref().and_then(|sid| {
            let meta = self.tiles.get(&ws)?.agent(pane)?;
            meta.title.clone().filter(|_| meta.session_id.as_ref() == Some(sid))
        });
        let given_name = resume_session.as_deref().and_then(|sid| self.given_name(&ws, sid));
        let config = CodexChatConfig {
            workspace: ws.clone(),
            model: default_model.clone(),
            resume_session_id: resume_session.clone(),
            fork_from,
            title: title.clone(),
            given_name,
            history: self.claude_histories.entry(ws.clone()).or_default().clone(),
            extra_env,
        };
        let settings_dir = self.tile_projects.get(&ws).cloned().filter(|p| !same_folder(p, &ws));
        let column = self.saved.column;
        let view = cx.new(|cx| {
            let mut pane = CodexPane::new(config, window, cx);
            pane.column = column;
            if let Some(dir) = settings_dir {
                pane.set_settings_dir(dir);
            }
            pane
        });
        cx.subscribe_in(&view, window, move |this, _, ev: &CodexChatEvent, window, cx| {
            this.on_codex_chat_event(agent_id, ev, window, cx);
        })
        .detach();
        let view = ChatView::Codex(view);

        let meta = AgentCliPane {
            provider: Some(provider_id.clone()),
            session_id: resume_session.clone(),
            model: default_model,
            title,
        };
        self.claude_chats.insert(
            agent_id,
            LiveClaudeChat {
                id: agent_id,
                cwd: ws.clone(),
                meta: meta.clone(),
                view: view.clone(),
                state: AgentState::Idle,
                detail: String::new(),
                has_tasks: false,
                custom_title: None,
            },
        );
        self.pane_claude.insert(pane, agent_id);
        self.agent_pickers.remove(&pane);
        if let Some(t) = self.tiles.get_mut(&ws) {
            t.set_agent(pane, meta);
        }
        if let Some(sid) = &resume_session {
            self.edit_groups(&ws, |g| g.set_provider(sid, &provider_id));
        }
        let focused = self.tiles.get(&ws).is_some_and(|t| t.focus() == Some(pane));
        if focused {
            view.focus(window, cx);
        }
        self.save_layouts(cx);
        self.sync_awake();
        cx.notify();
    }

    fn on_codex_chat_event(
        &mut self,
        agent_id: AgentId,
        ev: &CodexChatEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            CodexChatEvent::SubagentsChanged => {
                if self.agents_pane_open() {
                    cx.notify();
                }
            }
            CodexChatEvent::StatusChanged { state, detail } => {
                let looking = self.is_looking_at(agent_id);
                let effective = if *state == AgentState::Done && looking { AgentState::Idle } else { *state };
                let Some((ws, was, meta_snapshot)) = self.claude_chats.get_mut(&agent_id).map(|chat| {
                    let was = chat.state;
                    chat.state = effective;
                    chat.detail = detail.clone();
                    (chat.cwd.clone(), was, chat.meta.clone())
                }) else {
                    return;
                };
                if effective != was {
                    let event_pane = self.pane_showing_agent(agent_id).unwrap_or(agent_id);
                    self.agent_event(event_pane, agent_cli::CODEX, was, effective);
                    let name = self.agent_title(&ws, &meta_snapshot);
                    self.sync_agent_alert(agent_id, &name, effective, cx);
                    self.finish_control_waits(cx);
                    self.sync_awake();
                }
                cx.notify();
            }
            CodexChatEvent::SessionId(sid) => {
                let Some((ws, meta_snapshot, changed, pending_name, view)) =
                    self.claude_chats.get_mut(&agent_id).map(|chat| {
                        let changed = chat.meta.session_id.as_deref() != Some(sid.as_str());
                        let mut pending_name = None;
                        if changed {
                            chat.meta.session_id = Some(sid.clone());
                            pending_name = chat.custom_title.take();
                        }
                        (chat.cwd.clone(), chat.meta.clone(), changed, pending_name, chat.view.clone())
                    })
                else {
                    return;
                };
                if changed {
                    if let Some(pane) = self.pane_showing_agent(agent_id)
                        && let Some(t) = self.tiles.get_mut(&ws)
                    {
                        t.set_agent(pane, meta_snapshot);
                        self.save_layouts(cx);
                    }
                    self.edit_groups(&ws, |g| g.set_provider(sid, agent_cli::CODEX));
                    if let Some(title) = pending_name {
                        self.apply_session_rename(&ws, sid, &title, cx);
                    } else {
                        let given = self.given_name(&ws, sid);
                        view.set_given_name(given, cx);
                        self.reread_sessions();
                        cx.notify();
                    }
                }
            }
            CodexChatEvent::TitleChanged(title) => {
                let Some((ws, meta_snapshot, changed)) = self.claude_chats.get_mut(&agent_id).map(|chat| {
                    if chat.custom_title.is_some() {
                        return (chat.cwd.clone(), chat.meta.clone(), false);
                    }
                    let changed = chat.meta.title.as_deref() != Some(title.as_str());
                    if changed {
                        chat.meta.title = Some(title.clone());
                    }
                    (chat.cwd.clone(), chat.meta.clone(), changed)
                }) else {
                    return;
                };
                if changed {
                    if let Some(pane) = self.pane_showing_agent(agent_id)
                        && let Some(t) = self.tiles.get_mut(&ws)
                    {
                        t.set_agent(pane, meta_snapshot);
                        self.save_layouts(cx);
                    }
                    cx.notify();
                }
            }
            CodexChatEvent::Rename(name) => self.apply_live_agent_rename(agent_id, name, cx),
            CodexChatEvent::TurnFinished => {
                let Some(ws) = self.claude_chats.get(&agent_id).map(|chat| chat.cwd.clone()) else { return };
                if let Some(project) = self.tile_projects.get(&ws).cloned() {
                    self.refresh_worktrees([&project], cx);
                }
                self.reread_sessions();
                self.finish_control_waits(cx);
                self.sync_awake();
                cx.notify();
            }
            CodexChatEvent::ForkRequested { from_session_id } => {
                self.fork_claude_chat(agent_id, from_session_id.clone(), window, cx);
            }
            CodexChatEvent::RunInTerminal { command, shell } => {
                self.run_in_workspace_terminal(command.clone(), *shell, window, cx);
            }
            CodexChatEvent::OpenFileChanges { cwd, path } => {
                self.open_file_changes(cwd.clone(), path.clone(), window, cx);
            }
            CodexChatEvent::Toast(toast) => {
                self.toast(toast.clone());
                cx.notify();
            }
            CodexChatEvent::NewSession => {
                let Some(cwd) = self.claude_chats.get(&agent_id).map(|c| c.cwd.clone()) else { return };
                if let Some(pane) = self.pane_showing_agent(agent_id) {
                    self.launch_codex_chat(pane, cwd, None, None, None, window, cx);
                }
            }
            CodexChatEvent::ShowSessions => {
                if let Some(pane) = self.pane_showing_agent(agent_id) {
                    self.show_sessions_pane(pane, window, cx);
                }
            }
            CodexChatEvent::OpenSettings(page) => {
                let section = match page {
                    SettingsPage::Providers => super::app_settings::PROVIDERS_SECTION,
                    SettingsPage::Keyboard => super::app_settings::KEYBOARD_SECTION,
                };
                self.open_settings_on(section, cx);
            }
            CodexChatEvent::LimitsReported(limits) => self.codex_limits_reported(limits.clone(), cx),
            CodexChatEvent::ProjectSettingsChanged(dir) => {
                let views: Vec<ChatView> =
                    self.claude_chats.values().filter(|c| c.id != agent_id).map(|c| c.view.clone()).collect();
                for view in views {
                    view.settings_changed(dir, cx);
                }
            }
            CodexChatEvent::ModelPinned(model) => {
                let Some((ws, meta)) = self.claude_chats.get_mut(&agent_id).map(|chat| {
                    chat.meta.model = model.clone();
                    (chat.cwd.clone(), chat.meta.clone())
                }) else {
                    return;
                };
                if let Some(pane) = self.pane_showing_agent(agent_id)
                    && let Some(t) = self.tiles.get_mut(&ws)
                {
                    t.set_agent(pane, meta);
                }
                self.save_layouts(cx);
            }
        }
    }
}
