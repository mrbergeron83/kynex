//! Standalone Codex session engine driving `codex app-server --stdio` over JSON-RPC 2.0.
//!
//! Completely independent from Claude Code's `claude::session::Session` so Codex protocol
//! changes never risk breaking Claude sessions (and vice versa). Reuses pure transcript value
//! types (`Item`, `Attachment`, `Answer`, `PermState`, `Timing`, `Thought`, `ContextUse`,
//! `Init`, `TodoList`) so UI widgets stay consistent.

mod async_questions;
mod items;
mod protocol;
pub mod subagents;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::claude::input::shell;
use crate::claude::mcp;
use crate::claude::pulse::{Activity, Pulse};
use crate::claude::queue::Queue;
use crate::claude::rewind;
use crate::claude::session::{Answer, Attachment, ContextUse, Init, Item, PermState, Preview, TodoList, Wake};
use crate::claude::usage;
use crate::codex::app_server::{
    self, CodexState, GuardianDenial, Notice, OutgoingKind, QueuedTurn, ReviewTarget, TurnDiff,
};
use crate::project::{self, Mode};
pub use async_questions::AsyncQuestions;

/// How long after a failed start warming up leaves it alone; a message still tries.
const START_BACKOFF: Duration = Duration::from_secs(30);
/// How long `Exited` waits for stderr to close after stdout has.
const STDERR_GRACE: Duration = Duration::from_millis(500);

static NEXT_UID: AtomicU64 = AtomicU64::new(1_000_000);

enum Event {
    Line(Value),
    Stderr(String),
    Exited,
    Lost,
}

struct Started {
    child: Option<Child>,
    stdin: Option<Sender<String>>,
    error: Option<String>,
}

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// One live Codex session backed by `codex app-server --stdio`.
pub struct CodexSession {
    pub uid: u64,
    pub cwd: PathBuf,
    /// Project folder for Kynex settings when `cwd` is a linked worktree.
    pub settings_dir: Option<PathBuf>,
    pub items: Vec<Item>,
    pub subagents: subagents::Subagents,
    pub session_id: Option<String>,
    pub mode: Mode,
    /// Model selected for Codex turns (`""` = Codex default).
    pub model: String,
    /// Model pinned to this session (`None` = follows project's `codex_model`).
    pub own_model: Option<String>,
    /// Reasoning effort (`""` = model default, or `"low"` / `"medium"` / `"high"` / `"xhigh"`).
    pub effort: String,
    /// Fast mode (`serviceTier: "fast"`).
    pub fast: bool,
    /// Reasoning summary (`""` = model default, or `"auto"` / `"concise"` / `"detailed"` / `"none"`).
    pub summary: String,
    /// Latest prompt prediction from `thread/prediction/updated` (ghost text in empty composer).
    pub prediction: Option<String>,
    /// Live aggregated turn diff from `turn/diff/updated`.
    pub turn_diff: Option<TurnDiff>,
    /// Whether Codex Guardian auto-review is currently evaluating an action.
    pub guardian_reviewing: bool,
    /// Most recent Guardian auto-review denial so the user can inspect or approve & retry.
    pub guardian_denial: Option<GuardianDenial>,
    /// Extra env vars passed to `codex app-server` (control socket, pane id, etc.).
    pub extra_env: Vec<(String, String)>,
    pub busy: bool,
    pub finished: bool,
    pub context: ContextUse,
    pub mcp: Vec<mcp::Server>,
    pub mcp_tools: BTreeMap<String, Vec<String>>,
    pub queue: Queue,
    pub hold_queue: bool,
    pub wake: Wake,

    reopened: bool,
    talked: bool,
    conversation: bool,
    fork_from: Option<String>,
    ready: bool,
    answered: bool,
    in_block: bool,
    browser: bool,
    bypass: bool,
    revision: u64,
    perm_gen: u64,
    runs: u64,
    next_shell: u64,
    spawned: Option<Instant>,
    quiet_since: Instant,
    active_at: Instant,
    failed_at: Option<Instant>,

    child: Option<Child>,
    starting: Option<Receiver<Started>>,
    stdin: Option<Sender<String>>,
    rx: Option<Receiver<Event>>,
    outbox: Vec<String>,

    init: Option<Init>,
    limits: Option<usage::Limits>,
    thread_title: Option<String>,
    notices: Vec<Notice>,
    async_questions: VecDeque<AsyncQuestions>,
    state: CodexState,
}

impl CodexSession {
    pub fn new(cwd: PathBuf, wake: Wake) -> Self {
        let now = Instant::now();
        let settings = project::ClaudeSettings::load(&cwd);
        let bypass = project::bypass_allowed();
        let mode = if settings.mode == Mode::Bypass && !bypass { Mode::Manual } else { settings.mode };
        Self {
            uid: NEXT_UID.fetch_add(1, Ordering::Relaxed),
            cwd,
            settings_dir: None,
            items: Vec::new(),
            subagents: subagents::Subagents::default(),
            session_id: None,
            mode,
            model: String::new(),
            own_model: None,
            effort: settings.codex_effort,
            fast: settings.codex_fast,
            summary: settings.codex_summary,
            prediction: None,
            turn_diff: None,
            guardian_reviewing: false,
            guardian_denial: None,
            extra_env: Vec::new(),
            busy: false,
            finished: false,
            context: ContextUse::default(),
            mcp: Vec::new(),
            mcp_tools: BTreeMap::new(),
            queue: Queue::default(),
            hold_queue: false,
            wake,
            reopened: false,
            talked: false,
            conversation: false,
            fork_from: None,
            ready: false,
            answered: false,
            in_block: false,
            browser: false,
            bypass,
            revision: 0,
            perm_gen: 0,
            runs: 0,
            next_shell: 0,
            spawned: None,
            quiet_since: now,
            active_at: now,
            failed_at: None,
            child: None,
            starting: None,
            stdin: None,
            rx: None,
            outbox: Vec::new(),
            init: None,
            limits: None,
            thread_title: None,
            notices: Vec::new(),
            async_questions: VecDeque::new(),
            state: CodexState::default(),
        }
    }

    pub fn resume(cwd: PathBuf, id: String, wake: Wake) -> Self {
        let mut s = Self::new(cwd, wake);
        s.session_id = Some(id);
        s.reopened = true;
        s.conversation = true;
        s
    }

    pub fn fork(cwd: PathBuf, from: String, wake: Wake) -> Self {
        let mut s = Self::new(cwd, wake);
        s.fork_from = Some(from);
        s.reopened = true;
        s
    }

    pub fn settings_folder(&self) -> &Path {
        self.settings_dir.as_deref().unwrap_or(&self.cwd)
    }

    pub fn is_new(&self) -> bool {
        !self.reopened && !self.talked && self.items.is_empty()
    }

    pub fn kept_id(&self) -> Option<&str> {
        self.session_id.as_deref().filter(|_| !self.is_new() && self.fork_from.is_none())
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some() || self.starting.is_some()
    }

    pub fn loading(&self) -> bool {
        self.reopened && self.items.is_empty() && self.state.thread_id.is_none()
    }

    pub fn history_loaded(&self) -> bool {
        !self.loading()
    }

    pub fn can_bypass(&self) -> bool {
        project::bypass_allowed()
    }

    pub fn waiting(&self) -> bool {
        self.items.iter().any(|i| matches!(i, Item::Permission { state: PermState::Pending, .. }))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn todos(&self) -> TodoList {
        Arc::new(self.state.plan_todos.clone())
    }

    pub fn counts(&self) -> (usize, usize) {
        let turns = self.items.iter().filter(|i| matches!(i, Item::Result { .. })).count();
        let handed = self.items.iter().filter(|i| matches!(i, Item::ToolUse { name, .. } if name == "Agent")).count();
        (turns, handed)
    }

    pub fn use_model(&mut self, model: String) {
        // Codex applies `model` live on every `turn/start`, no restart needed.
        self.model = model;
    }

    pub fn set_effort(&mut self, effort: String) {
        self.effort = effort;
    }

    pub fn set_fast(&mut self, fast: bool) {
        self.fast = fast;
    }

    pub fn set_summary(&mut self, summary: String) {
        self.summary = summary;
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn take_init(&mut self) -> Option<Init> {
        self.init.take()
    }

    pub fn take_limits(&mut self) -> Option<usage::Limits> {
        self.limits.take()
    }

    pub fn take_thread_title(&mut self) -> Option<String> {
        self.thread_title.take()
    }

    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    pub fn take_prediction(&mut self) -> Option<String> {
        self.prediction.take()
    }

    pub fn live_output(&self, item_id: &str) -> Option<&str> {
        self.state.live_cmd_output.get(item_id).map(String::as_str).filter(|s| !s.is_empty())
    }

    pub fn live_progress(&self, item_id: &str) -> Option<&str> {
        self.state.live_mcp_progress.get(item_id).map(String::as_str).filter(|s| !s.is_empty())
    }

    pub fn has_skill(&self, name: &str) -> bool {
        self.state.skills.contains_key(name)
    }

    /// Starts `codex app-server --stdio` ahead of the first message.
    pub fn warm(&mut self) {
        self.active_at = Instant::now();
        let backing_off = self.failed_at.is_some_and(|t| t.elapsed() < START_BACKOFF);
        if !self.is_running() && !backing_off {
            self.spawn();
        }
    }

    pub fn can_sleep(&self) -> bool {
        !self.busy
            && !self.subagents.running()
            && !self.waiting()
            && self.async_questions.is_empty()
            && self.queue.is_empty()
            && !self.browser
    }

    pub fn sleep_if_idle(&mut self, after: Duration, now: Instant) -> bool {
        let due = self.is_running() && self.can_sleep() && now.saturating_duration_since(self.active_at) >= after;
        if due {
            self.kill();
        }
        due
    }

    pub fn pulse(&self) -> Option<Pulse> {
        if !self.busy || self.in_block || self.waiting() {
            return None;
        }
        let mut turn = self.items.iter().rev().take_while(|i| !matches!(i, Item::User { .. }));
        if turn.any(|i| matches!(i, Item::ToolUse { timing, .. } if timing.is_running())) {
            return None;
        }
        Some(match (self.ready, self.answered) {
            (false, _) => Pulse { activity: Activity::Starting, since: self.spawned.unwrap_or(self.quiet_since) },
            (true, false) => Pulse { activity: Activity::Waiting, since: self.quiet_since },
            (true, true) => Pulse { activity: Activity::Working, since: self.quiet_since },
        })
    }

    pub fn can_steer(&self) -> bool {
        self.busy
            && (self.is_running() || self.stdin.is_some())
            && self.state.thread_id.is_some()
            && self.state.active_turn_id.is_some()
    }

    /// Sends a user message (or queues until `thread/start|resume|fork` finishes).
    pub fn send(&mut self, text: String, attachments: Vec<Attachment>) {
        if self.loading() {
            self.queue.push(text, attachments);
            return;
        }
        self.prediction = None;
        self.guardian_denial = None;
        if !self.is_running() && self.stdin.is_none() {
            self.spawn();
        }
        let shell_blocks = self.unsent_shell_blocks();
        let skills = self.state.skills.clone();
        if let Some(tid) = self.state.thread_id.clone() {
            let (inputs, previews) =
                app_server::build_user_inputs(&self.cwd, &text, attachments, &shell_blocks, &skills);
            self.items.push(Item::User { text, images: previews });
            self.begin_turn(&tid, inputs);
        } else {
            let (_, previews) = app_server::build_user_inputs(&self.cwd, &text, Vec::new(), &[], &skills);
            let mut all_previews: Vec<Preview> = attachments.iter().map(|a| a.preview.clone()).collect();
            all_previews.extend(previews);
            self.items.push(Item::User { text: text.clone(), images: all_previews });
            self.state.pending_turns.push(QueuedTurn { text, attachments, shell_blocks });
            self.busy = true;
            self.finished = false;
            self.talked = true;
            self.conversation = true;
            self.answered = false;
            self.quiet_since = Instant::now();
            self.active_at = Instant::now();
        }
    }

    pub(super) fn begin_turn(&mut self, thread_id: &str, inputs: Vec<Value>) -> u64 {
        let id = self.state.alloc_id(OutgoingKind::TurnStart);
        self.state.turn_started = Some(Instant::now());
        self.busy = true;
        self.finished = false;
        self.talked = true;
        self.conversation = true;
        self.answered = false;
        self.quiet_since = Instant::now();
        self.active_at = Instant::now();
        self.fork_from = None;
        let req = app_server::turn_start_request(
            id,
            thread_id,
            &self.cwd,
            inputs,
            &self.model,
            &self.effort,
            self.mode,
            self.fast,
            &self.summary,
        );
        self.write_line(&req);
        id
    }

    /// Starts Codex's built-in `review/start` code review inline in this thread.
    pub fn start_review(&mut self, target: ReviewTarget) {
        if self.busy {
            return;
        }
        self.prediction = None;
        self.guardian_denial = None;
        if !self.is_running() && self.stdin.is_none() {
            self.spawn();
        }
        self.items.push(Item::User { text: target.summary(), images: Vec::new() });
        if let Some(tid) = self.state.thread_id.clone() {
            self.begin_review(&tid, &target);
        } else {
            self.state.pending_review = Some(target);
            self.busy = true;
            self.finished = false;
            self.talked = true;
            self.conversation = true;
            self.answered = false;
            self.quiet_since = Instant::now();
            self.active_at = Instant::now();
        }
    }

    pub(super) fn begin_review(&mut self, thread_id: &str, target: &ReviewTarget) {
        let id = self.state.alloc_id(OutgoingKind::ReviewStart);
        self.state.turn_started = Some(Instant::now());
        self.busy = true;
        self.finished = false;
        self.talked = true;
        self.conversation = true;
        self.answered = false;
        self.quiet_since = Instant::now();
        self.active_at = Instant::now();
        self.fork_from = None;
        let req = app_server::review_start_request(id, thread_id, target);
        self.write_line(&req);
    }

    /// Approves a Guardian-denied action (`thread/approveGuardianDeniedAction`) or sends a retry nudge.
    pub fn approve_guardian_denied(&mut self) -> bool {
        let Some(denial) = self.guardian_denial.take() else { return false };
        let Some(tid) = self.state.thread_id.clone() else { return false };
        if let Some(event) = denial.event {
            let id = self.state.alloc_id(OutgoingKind::ApproveGuardian);
            self.write_line(&app_server::approve_guardian_request(id, &tid, event));
        } else {
            self.send(format!("I approve the blocked action ({}). Please proceed.", denial.summary), Vec::new());
        }
        true
    }

    pub fn dismiss_guardian_denial(&mut self) {
        self.guardian_denial = None;
    }

    /// Reloads Codex's MCP server configuration live (`config/mcpServer/reload`).
    pub fn reload_mcp(&mut self) -> bool {
        if !self.is_running() && self.stdin.is_none() {
            return false;
        }
        let id = self.state.alloc_id(OutgoingKind::McpReload);
        self.write_line(&app_server::mcp_reload_request(id));
        true
    }

    /// Steers an active turn (`turn/steer`), falling back to `send` if idle.
    pub fn steer(&mut self, text: String, attachments: Vec<Attachment>) {
        let Some((tid, turn_id)) = self.state.thread_id.clone().zip(self.state.active_turn_id.clone()) else {
            self.send(text, attachments);
            return;
        };
        let shell_blocks = self.unsent_shell_blocks();
        let skills = self.state.skills.clone();
        let (inputs, previews) = app_server::build_user_inputs(&self.cwd, &text, attachments, &shell_blocks, &skills);
        self.items.push(Item::User { text, images: previews });
        self.begin_steer(&tid, &turn_id, inputs);
    }

    fn begin_steer(&mut self, tid: &str, turn_id: &str, inputs: Vec<Value>) -> u64 {
        self.active_at = Instant::now();
        let id = self.state.alloc_id(OutgoingKind::TurnSteer);
        let req = app_server::turn_steer_request(id, tid, turn_id, inputs);
        self.write_line(&req);
        id
    }

    pub fn steer_queue(&mut self) {
        if let Some(m) = self.queue.take_all() {
            self.steer(m.text, m.attachments);
        }
    }

    pub fn send_queue_now(&mut self) {
        if self.busy {
            self.interrupt();
        } else if let Some(m) = self.queue.take_all() {
            self.send(m.text, m.attachments);
        }
    }

    pub fn interrupt(&mut self) {
        let Some((tid, turn_id)) = self.state.thread_id.clone().zip(self.state.active_turn_id.clone()) else { return };
        let id = self.state.alloc_id(OutgoingKind::TurnInterrupt);
        let req = app_server::turn_interrupt_request(id, &tid, &turn_id);
        self.write_line(&req);
    }

    pub fn compact(&mut self) -> bool {
        let Some(tid) = self.state.thread_id.clone() else { return false };
        let id = self.state.alloc_id(OutgoingKind::ThreadCompact);
        self.write_line(&app_server::thread_compact_request(id, &tid));
        true
    }

    pub fn rename(&mut self, name: &str) {
        let Some(tid) = self.state.thread_id.clone() else { return };
        let id = self.state.alloc_id(OutgoingKind::ThreadSetName);
        self.write_line(&app_server::thread_set_name_request(id, &tid, name));
    }

    pub fn refresh_mcp(&mut self) {
        if !self.is_running() {
            return;
        }
        let id = self.state.alloc_id(OutgoingKind::McpStatus);
        self.write_line(&json!({ "id": id, "method": "mcpServerStatus/list", "params": {} }));
    }

    pub fn rewind_points(&self) -> Vec<rewind::Point> {
        self.state
            .turn_points
            .iter()
            .rev()
            .map(|(turn_id, text)| rewind::Point {
                uuid: turn_id.clone(),
                before: Some(turn_id.clone()),
                text: text.clone(),
                time: None,
                checkpoint: false,
                changed: Vec::new(),
            })
            .collect()
    }

    pub fn revert_to(&mut self, before_turn_id: &str) {
        self.prediction = None;
        self.guardian_denial = None;
        if !self.is_running() && self.stdin.is_none() {
            self.spawn();
        }
        let Some(tid) = self.state.thread_id.clone().or_else(|| self.session_id.clone()) else { return };
        let id = self.state.alloc_id(OutgoingKind::ThreadRevert);
        let req = app_server::thread_revert_request(id, &tid, before_turn_id);
        self.write_line(&req);
    }

    pub fn answer_permission(&mut self, index: usize, answer: Answer) {
        self.answer_permission_with(index, answer, "");
    }

    pub fn answer_permission_with(&mut self, index: usize, answer: Answer, comment: &str) {
        self.perm_gen += 1;
        let Some(Item::Permission { request_id, state, input, .. }) = self.items.get_mut(index) else { return };
        if *state != PermState::Pending {
            return;
        }
        let req_id = request_id.clone();
        let Some(pending) = self.state.pending_requests.remove(&req_id) else { return };
        self.subagents.resolved(&req_id);

        let comment = comment.trim();
        let (new_state, follow_up) = match &answer {
            Answer::Deny(feedback) if feedback.trim().is_empty() => (PermState::Denied("denied".into()), None),
            Answer::Deny(feedback) => {
                let fb = feedback.trim().to_string();
                (PermState::Denied(format!("denied: {fb}")), Some(fb))
            }
            Answer::Once | Answer::AllowRules(_) => (PermState::Allowed("allowed".into()), None),
            Answer::Session => (PermState::Allowed("allowed for this session".into()), None),
            Answer::Project => (PermState::Allowed("always allowed".into()), None),
            Answer::Server => (PermState::Allowed("allowed this session".into()), None),
            Answer::Plan(mode) => (PermState::Allowed(format!("plan approved · {}", mode.label())), None),
            Answer::Questions(_)
                if input["questions"].as_array().is_some_and(|qs| qs.iter().any(|q| q["isSecret"] == true)) =>
            {
                (PermState::Allowed("answered".into()), None)
            }
            Answer::Questions(answers) => {
                let note = answers.values().filter_map(Value::as_str).collect::<Vec<_>>().join(" · ");
                (PermState::Allowed(if note.is_empty() { "answered".into() } else { note }), None)
            }
        };
        let mut final_state = new_state;
        let is_allow = matches!(final_state, PermState::Allowed(_));
        if is_allow
            && !comment.is_empty()
            && let PermState::Allowed(note) = &mut final_state
        {
            note.push_str(&format!(" · “{comment}”"));
        }
        if let Some(Item::Permission { state, .. }) = self.items.get_mut(index) {
            *state = final_state;
        }

        let result = app_server::approval_response(&pending, &answer);
        self.write_line(&app_server::rpc_response(&pending.rpc_id, result));

        let steer_text = follow_up.or_else(|| (is_allow && !comment.is_empty()).then(|| comment.to_string()));
        if let Some(text) = steer_text
            && let Some((tid, turn_id)) = self.state.thread_id.clone().zip(self.state.active_turn_id.clone())
        {
            let id = self.state.alloc_id(OutgoingKind::TurnSteer);
            let req = app_server::turn_steer_request(id, &tid, &turn_id, vec![json!({ "type": "text", "text": text })]);
            self.write_line(&req);
        }
    }

    /// Starts a `!` shell command shown in the transcript; output goes with the next prompt.
    pub fn start_shell(&mut self, command: String) -> u64 {
        self.next_shell += 1;
        let id = self.next_shell;
        self.items.push(Item::Shell(shell::Run { id, command, output: None, sent: false }));
        id
    }

    pub fn finish_shell(&mut self, id: u64, output: shell::Output) {
        for item in self.items.iter_mut().rev() {
            if let Item::Shell(run) = item
                && run.id == id
            {
                run.output = Some(output);
                self.revision += 1;
                return;
            }
        }
    }

    pub(super) fn unsent_shell_blocks(&mut self) -> Vec<String> {
        let mut blocks = Vec::new();
        for item in &mut self.items {
            if let Item::Shell(run) = item
                && !run.sent
                && run.output.is_some()
            {
                blocks.extend(shell::blocks(run));
                run.sent = true;
            }
        }
        blocks
    }

    pub(super) fn replay_shell(&mut self, text: &str) -> bool {
        match shell::parse(text) {
            Some(shell::Part::Input(command)) => {
                self.items.push(Item::Shell(shell::Run { id: 0, command, output: None, sent: true }));
            }
            Some(shell::Part::Output(out)) => match self.items.last_mut() {
                Some(Item::Shell(run)) if run.output.is_none() => run.output = Some(out),
                _ => {
                    self.items.push(Item::Shell(shell::Run {
                        id: 0,
                        command: String::new(),
                        output: Some(out),
                        sent: true,
                    }));
                }
            },
            None => return false,
        }
        true
    }

    pub fn poll(&mut self) {
        self.take_started();
        let Some(rx) = &self.rx else { return };
        let events: Vec<Event> = rx.try_iter().collect();
        if !events.is_empty() {
            self.active_at = Instant::now();
        }
        let (mut exited, mut lost) = (false, false);
        let run = self.runs;
        for ev in events {
            if self.runs != run {
                return;
            }
            match ev {
                Event::Line(v) => {
                    self.ready = true;
                    self.handle(v);
                }
                Event::Stderr(s) => {
                    let provider = crate::provider::Provider::Codex;
                    let shown: Vec<&str> = s.lines().filter(|l| provider.shows_stderr(l)).collect();
                    if !shown.is_empty() {
                        self.items.push(Item::Error(shown.join("\n")));
                    }
                }
                Event::Exited => exited = true,
                Event::Lost => lost = true,
            }
        }
        if exited || lost {
            self.settle_thoughts();
            if lost {
                self.items.push(Item::Error("lost connection to codex process".into()));
            } else if self.busy {
                self.items.push(Item::Error("codex process exited".into()));
            }
            self.kill();
        }
    }

    pub fn kill(&mut self) {
        self.starting = None;
        self.stdin = None;
        self.rx = None;
        self.outbox.clear();
        if let Some(mut child) = self.child.take() {
            crate::process::kill_tree(&mut child);
        }
        self.busy = false;
        self.ready = false;
        self.in_block = false;
        self.guardian_reviewing = false;
        self.cancel_permissions(|_| true);
        self.async_questions.clear();
        self.subagents.clear();
        self.state.reset_connection();
    }

    pub(super) fn spawn(&mut self) {
        self.bypass = project::bypass_allowed();
        let (tx, rx) = channel();
        let (cwd, uid, extra_env, wake) = (self.cwd.clone(), self.uid, self.extra_env.clone(), self.wake.clone());
        let (done_tx, done_rx) = channel();
        thread::spawn(move || {
            let started = spawn_app_server(cwd, uid, extra_env, tx, wake.clone());
            let _ = done_tx.send(started);
            wake();
        });
        self.starting = Some(done_rx);
        self.outbox.clear();
        self.rx = Some(rx);
        self.spawned = Some(Instant::now());
        self.runs += 1;
        self.ready = false;
        self.talked = false;
        self.spawn_init();
    }

    pub(super) fn spawn_init(&mut self) {
        let settings = project::ClaudeSettings::load(self.settings_folder());
        self.state.reset_connection();
        if self.effort.is_empty() {
            self.effort = settings.codex_effort;
        }
        if self.summary.is_empty() {
            self.summary = settings.codex_summary;
        }
        let id = self.state.alloc_id(OutgoingKind::Initialize);
        self.write_line(&app_server::initialize_request(id));
    }

    fn take_started(&mut self) {
        let Some(rx) = &self.starting else { return };
        let mut started = match rx.try_recv() {
            Ok(s) => s,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.start_failed("failed to start codex app-server".into());
                return;
            }
        };
        self.starting = None;
        let (Some(child), Some(stdin)) = (started.child.take(), started.stdin.take()) else {
            let e = started.error.take().unwrap_or_else(|| "failed to start codex app-server".into());
            self.start_failed(e);
            return;
        };
        self.child = Some(child);
        self.stdin = Some(stdin);
        self.failed_at = None;
        for line in std::mem::take(&mut self.outbox) {
            self.write_raw(line);
        }
    }

    fn start_failed(&mut self, e: String) {
        self.starting = None;
        self.failed_at = Some(Instant::now());
        if self.busy || self.reopened {
            self.items.push(Item::Error(e));
        }
        self.kill();
    }

    pub(super) fn write_line(&mut self, msg: &Value) {
        let mut line = msg.to_string();
        line.push('\n');
        self.write_raw(line);
    }

    fn write_raw(&mut self, line: String) {
        match &self.stdin {
            Some(stdin) => {
                let _ = stdin.send(line);
            }
            None if self.starting.is_some() => self.outbox.push(line),
            None => {}
        }
    }

    pub(super) fn settle_thoughts(&mut self) {
        for item in self.items.iter_mut().rev() {
            match item {
                Item::Thinking(t) if t.is_live() => t.finish(""),
                Item::User { .. } | Item::Result { .. } => break,
                _ => {}
            }
        }
    }

    pub(super) fn finish_call(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        for item in self.items.iter_mut().rev() {
            if let Item::ToolUse { id: i, timing, .. } = item
                && i == id
            {
                timing.finish();
                return;
            }
        }
    }

    pub(super) fn cancel_permissions(&mut self, which: impl Fn(&str) -> bool) {
        for item in &mut self.items {
            if let Item::Permission { request_id, state, .. } = item
                && *state == PermState::Pending
                && which(request_id)
            {
                *state = PermState::Denied("cancelled".into());
                self.perm_gen += 1;
            }
        }
    }

    pub(super) fn turn_recap(&self) -> (usize, Vec<String>) {
        let mut tools = 0;
        let mut files = Vec::new();
        for item in self.items.iter().rev() {
            match item {
                Item::User { .. } | Item::Result { .. } => break,
                Item::ToolUse { name, input, .. } => {
                    tools += 1;
                    if name == "Patch"
                        && let Ok(v) = serde_json::from_str::<Value>(input)
                    {
                        for ch in v["changes"].as_array().into_iter().flatten() {
                            if let Some(p) = ch["path"].as_str().filter(|p| !p.is_empty()) {
                                let p = p.to_string();
                                if !files.contains(&p) {
                                    files.push(p);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        files.reverse();
        (tools, files)
    }
}

impl Drop for CodexSession {
    fn drop(&mut self) {
        self.kill();
    }
}

fn spawn_app_server(
    cwd: PathBuf,
    uid: u64,
    extra_env: Vec<(String, String)>,
    events: Sender<Event>,
    wake: Wake,
) -> Started {
    let mut started = Started { child: None, stdin: None, error: None };
    let mut cmd = Command::new(crate::codex::program());
    cmd.args(["app-server", "--listen", "stdio://"]).current_dir(&cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let fresh = crate::fresh_env::vars();
    cmd.envs(fresh.iter().map(|(n, v)| (n, v)));
    cmd.env(crate::control::agent::SESSION_VAR, uid.to_string());
    cmd.env(crate::control::agent::WORKSPACE_VAR, &cwd);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    match crate::process::dies_with_parent(&mut cmd).spawn() {
        Ok(mut child) => {
            let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
            let stdin = child.stdin.take().unwrap();
            started.stdin = Some(spawn_writer(stdin, events.clone(), wake.clone()));
            spawn_readers(stdout, stderr, events, wake);
            started.child = Some(child);
        }
        Err(e) => {
            started.error = Some(format!("couldn't start `codex app-server`: {e}"));
        }
    }
    started
}

fn spawn_writer(mut stdin: ChildStdin, events: Sender<Event>, wake: Wake) -> Sender<String> {
    let (tx, rx) = channel::<String>();
    thread::spawn(move || {
        for line in rx {
            if stdin.write_all(line.as_bytes()).is_err() || stdin.flush().is_err() {
                let _ = events.send(Event::Lost);
                wake();
                return;
            }
        }
    });
    tx
}

fn spawn_readers(
    stdout: impl std::io::Read + Send + 'static,
    stderr: impl std::io::Read + Send + 'static,
    tx: Sender<Event>,
    wake: Wake,
) {
    let (stderr_open, stderr_done) = channel::<()>();
    let (err_tx, err_wake) = (tx.clone(), wake.clone());
    thread::spawn(move || {
        let _open = stderr_open;
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if err_tx.send(Event::Stderr(line)).is_err() {
                return;
            }
            err_wake();
        }
    });
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let Ok(v) = serde_json::from_str(&line) else { continue };
            if tx.send(Event::Line(v)).is_err() {
                return;
            }
            wake();
        }
        let _ = stderr_done.recv_timeout(STDERR_GRACE);
        let _ = tx.send(Event::Exited);
        wake();
    });
}
