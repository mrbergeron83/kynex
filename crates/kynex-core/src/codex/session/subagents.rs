//! Read-only projection of Codex child threads. A child never owns the pane's
//! active turn, command queue, or transcript.

mod transcript;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde_json::Value;

pub use transcript::{Entry, Transcript};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Working,
    Waiting,
    Completed,
    Interrupted,
    Failed,
}

impl Status {
    pub fn running(self) -> bool {
        matches!(self, Self::Working | Self::Waiting)
    }
}

pub struct Subagent {
    pub uid: u64,
    pub id: String,
    parent: String,
    path: String,
    nickname: String,
    role: String,
    turn: Option<String>,
    status: Status,
    requests: HashSet<String>,
    started: Instant,
    duration: Option<Duration>,
    doing: &'static str,
    pub transcript: Transcript,
}

impl Subagent {
    pub fn name(&self) -> &str {
        if !self.path.is_empty() {
            self.path.rsplit('/').next().unwrap_or(&self.path)
        } else if !self.nickname.is_empty() {
            &self.nickname
        } else if !self.role.is_empty() {
            &self.role
        } else {
            &self.id
        }
    }

    pub fn description(&self) -> String {
        [&self.path, &self.nickname, &self.role]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn status(&self) -> Status {
        if self.status.running() && !self.requests.is_empty() { Status::Waiting } else { self.status }
    }

    pub fn activity(&self) -> &'static str {
        match self.status() {
            Status::Working => self.doing,
            Status::Waiting => "Needs input",
            Status::Completed => "Completed",
            Status::Interrupted => "Stopped",
            Status::Failed => "Failed",
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.duration.unwrap_or_else(|| self.started.elapsed())
    }

    fn start(&mut self, turn: Option<&str>) {
        if !self.status.running() || (turn.is_some() && self.turn.is_some() && self.turn.as_deref() != turn) {
            self.started = Instant::now();
            self.duration = None;
            self.requests.clear();
            self.status = Status::Working;
            self.doing = "Working";
        }
        self.turn = turn.map(str::to_owned);
    }

    fn finish(&mut self, status: Status, ms: Option<u64>) {
        if let Some(ms) = ms {
            self.duration = Some(Duration::from_millis(ms));
        } else if self.duration.is_none() {
            self.duration = Some(self.started.elapsed());
        }
        // A generic parent 'completed' marker can follow a more specific failure.
        if self.status.running() || status != Status::Completed {
            self.status = status;
        }
        self.requests.clear();
    }
}

#[derive(Default)]
pub struct Subagents {
    agents: Vec<Subagent>,
    parent_turn: Option<String>,
    changed: bool,
}

impl Subagents {
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn get(&self, id: &str) -> Option<&Subagent> {
        self.agents.iter().find(|a| a.id == id)
    }

    pub fn running(&self) -> bool {
        self.agents.iter().any(|a| a.status.running())
    }

    pub fn len(&self) -> usize {
        self.agents.len()
    }

    pub fn is_empty(&self) -> bool {
        self.agents.is_empty()
    }

    /// Depth-first in discovery order. A missing ancestor promotes the child
    /// to the top level, and malformed cycles cannot loop indefinitely.
    pub fn tree(&self, collapsed: impl Fn(&str) -> bool) -> Vec<(usize, &Subagent, bool)> {
        let mut rows = Vec::new();
        let mut stack: Vec<_> =
            self.agents.iter().rev().filter(|a| self.get(&a.parent).is_none()).map(|a| (0, a)).collect();
        let mut seen = HashSet::new();
        while let Some((depth, agent)) = stack.pop() {
            if !seen.insert(&agent.id) {
                continue;
            }
            let before = stack.len();
            stack.extend(self.agents.iter().rev().filter(|a| a.parent == agent.id).map(|a| (depth + 1, a)));
            let branch = stack.len() > before;
            if branch && collapsed(&agent.id) {
                stack.truncate(before);
            }
            rows.push((depth, agent, branch));
        }
        rows
    }

    pub(super) fn clear(&mut self) {
        self.changed |= !self.agents.is_empty();
        self.agents.clear();
        self.parent_turn = None;
    }

    pub(super) fn begin(&mut self, id: &str) {
        if self.parent_turn.as_deref() != Some(id) {
            self.changed |= !self.agents.is_empty();
            self.agents.retain(|a| a.status.running());
            self.parent_turn = Some(id.to_owned());
        }
    }

    pub(super) fn restore(&mut self, id: &str, turn: &Value, owner: Option<&str>) {
        self.begin(id);
        for item in turn["items"].as_array().into_iter().flatten() {
            self.activity(owner, item);
        }
    }

    fn ensure(&mut self, id: &str, parent: &str) -> &mut Subagent {
        self.changed = true;
        if let Some(i) = self.agents.iter().position(|a| a.id == id) {
            return &mut self.agents[i];
        }
        self.agents.push(Subagent {
            uid: super::NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            id: id.into(),
            parent: parent.into(),
            path: String::new(),
            nickname: String::new(),
            role: String::new(),
            status: Status::Working,
            started: Instant::now(),
            duration: None,
            doing: "Working",
            turn: None,
            requests: HashSet::new(),
            transcript: Transcript::default(),
        });
        self.agents.last_mut().unwrap()
    }

    pub(super) fn discover(&mut self, thread: &Value, owner: Option<&str>) {
        let source = &thread["source"]["subAgent"]["thread_spawn"];
        let Some(parent) = thread["parentThreadId"].as_str().or_else(|| source["parent_thread_id"].as_str()) else {
            return;
        };
        let Some(id) = thread["id"].as_str() else { return };
        if Some(id) == owner || id == parent || (Some(parent) != owner && self.get(parent).is_none()) {
            return;
        }
        let agent = self.ensure(id, parent);
        agent.parent = parent.into();
        if let Some(path) = source["agent_path"].as_str() {
            agent.path = path.into();
        }
        agent.nickname =
            thread["agentNickname"].as_str().or_else(|| source["agent_nickname"].as_str()).unwrap_or("").into();
        agent.role = thread["agentRole"].as_str().or_else(|| source["agent_role"].as_str()).unwrap_or("").into();
    }

    pub(super) fn activity(&mut self, owner: Option<&str>, item: &Value) {
        let Some(parent) = owner else { return };
        match item["type"].as_str() {
            Some("subAgentActivity") => {
                let Some(id) = item["agentThreadId"].as_str().filter(|id| *id != parent) else { return };
                // Interactions are bidirectional: a worker messaging /root or a
                // sibling does not make the recipient a descendant of the worker.
                let path = item["agentPath"].as_str().unwrap_or("");
                if path == "/root" || self.get(parent).is_some_and(|a| a.parent == id) {
                    return;
                }
                if item["kind"] == "interacted" {
                    let sender = self.get(parent).map_or("/root", |a| a.path.as_str());
                    if path.rsplit_once('/').is_none_or(|(prefix, _)| prefix != sender) {
                        return;
                    }
                }
                let agent = self.ensure(id, parent);
                if !path.is_empty() {
                    agent.path = path.into();
                }
                match item["kind"].as_str() {
                    Some("started") if !agent.status.running() => agent.start(None),
                    Some("completed") => agent.finish(Status::Completed, None),
                    Some("interrupted") => agent.finish(Status::Interrupted, None),
                    _ => {}
                }
            }
            Some("collabAgentToolCall") => {
                for id in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    if id == parent || (item["tool"] != "spawnAgent" && self.get(id).is_none()) {
                        continue;
                    }
                    let agent = self.ensure(id, parent);
                    match item["agentsStates"][id]["status"].as_str() {
                        Some("completed") => agent.finish(Status::Completed, None),
                        Some("errored" | "notFound") => agent.finish(Status::Failed, None),
                        Some("interrupted" | "shutdown") => agent.finish(Status::Interrupted, None),
                        Some("running" | "pendingInit") if !agent.status.running() => agent.start(None),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn waiting(&mut self, thread: &str, key: &str) {
        if let Some(agent) = self.agents.iter_mut().find(|a| a.id == thread) {
            self.changed |= agent.requests.insert(key.into());
        }
    }

    pub(super) fn resolved(&mut self, key: &str) {
        for agent in &mut self.agents {
            self.changed |= agent.requests.remove(key);
        }
    }

    pub(super) fn notify(&mut self, thread: &str, method: &str, params: &Value) {
        let Some(agent) = self.agents.iter_mut().find(|a| a.id == thread) else { return };
        let turn = &params["turn"];
        let id = turn["id"].as_str().or_else(|| params["turnId"].as_str());
        if method != "turn/started" && agent.turn.is_some() && id.is_some() && id != agent.turn.as_deref() {
            return;
        }
        match method {
            "turn/started" => agent.start(id),
            "turn/completed" => {
                let status = match turn["status"].as_str() {
                    Some("failed") => Status::Failed,
                    Some("interrupted") => Status::Interrupted,
                    _ => Status::Completed,
                };
                agent.finish(status, turn["durationMs"].as_u64());
            }
            "thread/status/changed" => {
                let status = &params["status"];
                match status["type"].as_str() {
                    Some("active") => {
                        if !agent.status.running() {
                            agent.start(None);
                        }
                        agent.status = if status["activeFlags"].as_array().is_some_and(|a| !a.is_empty()) {
                            Status::Waiting
                        } else {
                            Status::Working
                        };
                    }
                    Some("systemError") => agent.finish(Status::Failed, None),
                    Some("idle") => agent.finish(Status::Completed, None),
                    _ => return,
                }
            }
            "item/started" | "item/completed" => {
                let item = &params["item"];
                agent.doing = if method == "item/completed" {
                    "Working"
                } else {
                    match item["type"].as_str() {
                        Some("commandExecution") => "Running command",
                        Some("fileChange") => "Editing files",
                        Some("agentMessage") => "Responding",
                        Some("webSearch") => "Searching",
                        Some("mcpToolCall" | "dynamicToolCall") => "Using tool",
                        _ => "Working",
                    }
                };
                agent.transcript.item(item);
                self.activity(Some(thread), item);
            }
            "item/agentMessage/delta" | "item/plan/delta" | "item/commandExecution/outputDelta" => {
                agent.transcript.delta(method, params);
                // An open pane refreshes streaming bodies on the elapsed-time tick.
                return;
            }
            _ => return,
        }
        self.changed = true;
    }
}
