//! Native Codex chat pane (`CodexPane`), backed by `kynex_core::codex::session::CodexSession`
//! (`codex app-server --stdio` JSON-RPC 2.0). Completely decoupled from `ClaudePane`; shared
//! widgets, key actions, and scrolling live in `crate::chat_ui`.

mod composer;
mod find;
mod history;
mod keys;
mod mentions;
mod menus;
mod models;
mod options_bar;
mod prompts;
mod rewind;
mod slash;
mod state;
mod timeline;
mod tool_rows;
mod transcript;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, Window, div, prelude::*};
use kynex_core::agent_panes::AgentState;
use kynex_core::claude::column::ColumnWidth;
use kynex_core::claude::input::input_mode::InputMode;
use kynex_core::claude::input::paste::Pastes;
use kynex_core::claude::session::{self, Attachment, Item};
use kynex_core::claude::timeline::{Fold, Turns};
use kynex_core::codex::session::CodexSession;
use kynex_core::project::{ClaudeSettings, Mode};
use kynex_core::toasts::Toast;

use crate::chat_ui::thread::Thread;
use crate::chat_ui::{Key, SharedHistory, doing_status, first_line, last_assistant_text, project_colour};
use crate::prompt::PromptView;
use crate::theme::theme;
use crate::ui::completions::Completion;
use crate::ui::image_viewer::ImageViewer;
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::motion::{Leaving, QUICK};
use history::HistorySearch;
use mentions::Mentions;
use slash::Slash;
pub use state::{CodexChatConfig, CodexChatEvent};

pub struct CodexPane {
    focus: FocusHandle,
    pub(crate) session: CodexSession,
    /// Project settings (`codex_model`, `codex_effort`, `mode`).
    settings: ClaudeSettings,
    thread: Option<Thread>,
    expanded: HashSet<usize>,
    open_runs: HashSet<usize>,
    expand_tools: bool,
    clocks_ticking: bool,
    pub(crate) column: ColumnWidth,
    zoom: f32,
    colour: Option<String>,
    viewer: Option<Entity<ImageViewer>>,
    composer: Entity<TextInput>,
    attachments: Vec<Attachment>,
    slash: Slash,
    mentions: Mentions,
    slash_exit: Leaving<(Rc<Vec<Completion>>, usize)>,
    history_search: Option<HistorySearch>,
    history: SharedHistory,
    draft_gen: u64,
    last_esc: Option<Instant>,
    input_mode: InputMode,
    last_text: String,
    pastes: Pastes,
    editing_outside: bool,
    menu: Option<menus::OpenMenu>,
    prompt: Option<prompts::ActivePrompt>,
    async_prompt: Option<prompts::ActivePrompt>,
    prompt_exit: Leaving<Entity<PromptView>>,
    todos_open: bool,
    timeline: Turns,
    fold: Fold,
    timeline_open: bool,
    flash: Option<timeline::Flash>,
    find: Option<find::FindBar>,
    rewind: Option<rewind::RewindMenu>,
    state: AgentState,
    detail: String,
    title: Option<String>,
    reported_id: Option<String>,
    name: Option<String>,
    given_name: Option<String>,
    rename_input: Entity<TextInput>,
    renaming: bool,
    was_busy: bool,
}

impl EventEmitter<CodexChatEvent> for CodexPane {}

impl Focusable for CodexPane {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.renaming {
            return self.rename_input.read(cx).focus_handle(cx);
        }
        match &self.prompt {
            Some(p) => p.view.read(cx).focus_handle(cx),
            None => self.composer.read(cx).focus_handle(cx),
        }
    }
}

impl CodexPane {
    pub fn new(config: CodexChatConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        session::set_preview_maker(crate::ui::image_viewer::preview);
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let wake: session::Wake = Arc::new(move || {
            let _ = wake_tx.try_send(());
        });
        let cwd = config.workspace.clone();
        let mut session = if let Some(from) = config.fork_from.clone() {
            CodexSession::fork(cwd, from, wake)
        } else if let Some(id) = config.resume_session_id.clone() {
            CodexSession::resume(cwd, id, wake)
        } else {
            CodexSession::new(cwd, wake)
        };
        session.extra_env = config.extra_env.clone();
        let colour = project_colour(session.settings_folder());
        let settings = ClaudeSettings::load(session.settings_folder());
        if !settings.codex_effort.is_empty() {
            session.set_effort(settings.codex_effort.clone());
        }
        session.set_fast(settings.codex_fast);
        if !settings.codex_summary.is_empty() {
            session.set_summary(settings.codex_summary.clone());
        }

        cx.spawn(async move |this, cx| {
            while wake_rx.recv().await.is_ok() {
                if this.update(cx, |this, cx| this.woke(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let composer = cx.new(|cx| TextInput::new(cx).multiline().fold_pastes());
        cx.subscribe_in(&composer, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Submit => this.send(window, cx),
            InputEvent::PasteImages(images) => {
                for i in images {
                    this.attach_bytes(&i.bytes, cx);
                }
            }
            InputEvent::Changed => {
                this.warm();
                this.composer_changed(cx);
                this.draft_changed(cx);
            }
            InputEvent::PasteFolded(text) | InputEvent::PasteText(text) => this.fold_paste(text.clone(), cx),
            InputEvent::MarkClicked(range) => this.expand_chip(range.clone(), cx),
        })
        .detach();
        let focus = composer.read(cx).focus_handle(cx);
        cx.on_focus(&focus, window, |this, _, _| this.warm()).detach();

        let rename_input = cx.new(|cx| TextInput::new(cx).placeholder("Name"));
        cx.subscribe_in(&rename_input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::Submit = ev {
                this.commit_rename(Some(window), cx);
            }
        })
        .detach();
        let rename_focus = rename_input.read(cx).focus_handle(cx);
        cx.on_blur(&rename_focus, window, |this, _, cx| this.commit_rename(None, cx)).detach();

        let reported_id = config.resume_session_id.clone();
        let (history, title, given_name) = (config.history.clone(), config.title.clone(), config.given_name.clone());
        let pinned_model = config.model.clone().filter(|m| !m.trim().is_empty());
        let mut pane = Self {
            focus: cx.focus_handle(),
            session,
            settings,
            thread: None,
            expanded: HashSet::new(),
            open_runs: HashSet::new(),
            expand_tools: false,
            clocks_ticking: false,
            column: ColumnWidth::default(),
            zoom: 1.,
            colour,
            viewer: None,
            composer,
            attachments: Vec::new(),
            slash: Slash::default(),
            mentions: Mentions::default(),
            slash_exit: Leaving::new(QUICK),
            history_search: None,
            history,
            draft_gen: 0,
            last_esc: None,
            input_mode: InputMode::Prompt,
            last_text: String::new(),
            pastes: Pastes::default(),
            editing_outside: false,
            menu: None,
            prompt: None,
            async_prompt: None,
            prompt_exit: Leaving::new(QUICK),
            todos_open: false,
            timeline: Turns::default(),
            fold: Fold::default(),
            timeline_open: false,
            flash: None,
            find: None,
            rewind: None,
            state: AgentState::Idle,
            detail: "Ready".into(),
            title,
            reported_id,
            name: None,
            given_name,
            rename_input,
            renaming: false,
            was_busy: false,
        };
        if let Some(model) = pinned_model.filter(|m| *m != pane.folder_model()) {
            pane.session.own_model = Some(model);
        }
        let active = pane.active_model();
        pane.session.use_model(active);
        pane.load_history(cx);
        pane
    }

    pub fn set_given_name(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if self.given_name != name {
            self.given_name = name;
            cx.notify();
        }
    }

    pub(super) fn start_rename(&mut self, initial: String, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_input.update(cx, |input, cx| {
            input.set_text(initial, cx);
            input.select_all_text(cx);
        });
        self.renaming = true;
        self.rename_input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn commit_rename(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if !self.renaming {
            return;
        }
        self.renaming = false;
        let raw = self.rename_input.read(cx).text().to_string();
        self.given_name = kynex_core::groups::clean_name(&raw);
        if let Some(name) = self.given_name.as_deref() {
            self.session.rename(name);
        }
        if let Some(window) = window {
            self.focus_handle(cx).focus(window, cx);
        }
        cx.emit(CodexChatEvent::Rename(raw));
        cx.notify();
    }

    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.renaming {
            return false;
        }
        self.renaming = false;
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    pub fn set_settings_dir(&mut self, dir: PathBuf) {
        if self.session.settings_folder() != dir {
            self.colour = project_colour(&dir);
            self.settings = ClaudeSettings::load(&dir);
            self.session.settings_dir = Some(dir);
            if self.session.own_model.is_none() {
                self.session.use_model(self.folder_model());
            }
            self.session.set_effort(self.settings.codex_effort.clone());
            self.session.set_fast(self.settings.codex_fast);
            self.session.set_summary(self.settings.codex_summary.clone());
        }
    }

    pub fn settings_changed(&mut self, dir: &Path, cx: &mut Context<Self>) {
        if !kynex_core::workspace::same_folder(self.session.settings_folder(), dir) {
            return;
        }
        self.settings = ClaudeSettings::load(dir);
        if self.session.own_model.is_none() {
            self.session.use_model(self.folder_model());
        }
        self.session.set_effort(self.settings.codex_effort.clone());
        self.session.set_fast(self.settings.codex_fast);
        self.session.set_summary(self.settings.codex_summary.clone());
        cx.notify();
    }

    pub(super) fn warm(&mut self) {
        if !self.session.is_running() {
            let model = self.active_model();
            self.session.use_model(model);
            self.session.warm();
        }
    }

    pub fn set_column(&mut self, column: ColumnWidth, cx: &mut Context<Self>) {
        self.column = column;
        if let Some(th) = &self.thread {
            th.list.remeasure();
        }
        cx.notify();
    }

    pub fn leave_bypass(&mut self, cx: &mut Context<Self>) {
        if self.session.mode == Mode::Bypass {
            let default = ClaudeSettings::load(self.session.settings_folder()).mode;
            self.session.set_mode(if default == Mode::Bypass { Mode::Manual } else { default });
            cx.notify();
        }
    }

    pub fn last_said(&self) -> &str {
        last_assistant_text(&self.session.items)
    }

    pub fn send_external_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.session.busy {
            self.session.queue.push(text, Vec::new());
        } else {
            let model = self.active_model();
            self.session.use_model(model);
            self.session.send(text, Vec::new());
        }
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }

    pub fn cancel_turn(&mut self, cx: &mut Context<Self>) {
        self.session.interrupt();
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.session.kill();
        self.set_status(AgentState::Idle, "Stopped", cx);
        cx.notify();
    }

    pub fn sleep_if_idle(&mut self, after: Duration, now: Instant, cx: &mut Context<Self>) {
        if self.session.sleep_if_idle(after, now) {
            cx.notify();
        }
    }

    fn woke(&mut self, cx: &mut Context<Self>) {
        self.session.poll();
        if let Some(init) = self.session.take_init() {
            self.skills_reported(init.commands);
            models::reported(init.models, cx);
        }
        if let Some(limits) = self.session.take_limits() {
            cx.emit(CodexChatEvent::LimitsReported(limits));
        }
        if let Some(title) = self.session.take_thread_title() {
            self.name = Some(title.clone());
            if self.given_name.is_none() {
                cx.emit(CodexChatEvent::TitleChanged(title));
            }
        }
        for notice in self.session.take_notices() {
            let toast = if notice.warning { Toast::warning(notice.text) } else { Toast::info(notice.text) };
            self.toast(toast, cx);
        }
        self.sync(cx);
        cx.notify();
    }

    pub(super) fn sync(&mut self, cx: &mut Context<Self>) {
        if self.session.subagents.take_changed() {
            cx.emit(CodexChatEvent::SubagentsChanged);
        }
        if let Some(id) = self.session.kept_id().map(str::to_string)
            && self.reported_id.as_deref() != Some(id.as_str())
        {
            self.reported_id = Some(id.clone());
            self.name = kynex_core::claude::titles::stored(&id);
            self.restore_draft(cx);
            cx.emit(CodexChatEvent::SessionId(id));
        }
        if self.name.is_none()
            && let Some(id) = self.session.session_id.as_deref()
        {
            self.name = kynex_core::claude::titles::stored(id);
        }
        if self.title.is_none()
            && self.session.history_loaded()
            && let Some(title) = first_line(&self.session.items)
        {
            self.title = Some(title.clone());
            cx.emit(CodexChatEvent::TitleChanged(title));
        }
        let busy = self.session.busy;
        let ended = std::mem::replace(&mut self.was_busy, busy) && !busy;
        if ended {
            self.turn_ended();
            cx.emit(CodexChatEvent::TurnFinished);
        }
        if self.session.waiting() {
            self.set_status(AgentState::NeedsYou, "Needs you", cx);
        } else if busy {
            self.set_status(AgentState::Working, doing_status(&self.session.items), cx);
        } else if ended {
            let finished = matches!(self.session.items.last(), Some(Item::Result { is_error: false, .. }));
            if finished {
                self.set_status(AgentState::Done, "Done", cx);
            } else {
                self.set_status(AgentState::Idle, "Stopped", cx);
            }
        } else if self.state != AgentState::Done {
            self.set_status(AgentState::Idle, "Ready", cx);
        }
    }

    fn set_status(&mut self, state: AgentState, detail: impl Into<String>, cx: &mut Context<Self>) {
        let detail = detail.into();
        if self.state != state || self.detail != detail {
            self.state = state;
            self.detail = detail.clone();
            cx.emit(CodexChatEvent::StatusChanged { state, detail });
        }
    }

    pub(super) fn key(&self) -> Key {
        self.session.uid
    }

    pub(super) fn toast(&mut self, toast: Toast, cx: &mut Context<Self>) {
        cx.emit(CodexChatEvent::Toast(toast));
    }

    pub(super) fn run_in_terminal(
        &mut self,
        shell: Option<kynex_core::terminal::ShellKind>,
        command: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.emit(CodexChatEvent::RunInTerminal { command, shell });
    }

    pub(super) fn open_file_changes(&mut self, cwd: PathBuf, path: PathBuf, cx: &mut Context<Self>) {
        cx.emit(CodexChatEvent::OpenFileChanges { cwd, path });
    }
}

impl Render for CodexPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.zoom = f32::from(window.rem_size()) / 16.;
        self.sync_prompt(window, cx);
        let t = theme(cx).clone();
        let header = self.render_session_header(cx);
        let options_bar = self.render_options_bar(cx);
        let thread = self.render_thread(window, cx);
        let find = self.focus.contains_focused(window, cx).then(|| self.render_find(cx)).flatten();
        let composer = self.render_composer(window, cx);
        let timeline = self.timeline_open.then(|| self.render_timeline(cx)).flatten();
        let menu = self.render_menu(cx);
        let viewer = self.render_image_viewer(window);
        div()
            .id("codex-pane")
            .track_focus(&self.focus)
            .key_context("CodexPane ChatPane")
            .size_full()
            .flex()
            .flex_col()
            .bg(t.editor)
            .on_drop(cx.listener(Self::on_drop))
            .map(|d| self.bind_actions(d, cx))
            .child(header)
            .child(options_bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().relative().flex().flex_col().flex_1().min_h_0().child(thread).children(find))
                            .child(composer),
                    )
                    .children(timeline),
            )
            .children(menu)
            .children(viewer)
    }
}
