//! JSON-RPC 2.0 response, server-request (approvals / questions / elicitations),
//! and notification dispatch for [`CodexSession`].

use std::time::Instant;

use serde_json::{Value, json};

use super::CodexSession;
use crate::claude::mcp;
use crate::claude::session::{ContextUse, Init, Item, PermState, Thought};
use crate::codex::app_server::{self, GuardianDenial, Notice, OutgoingKind, PendingKind, PendingRequest};
use crate::project::Mode;

impl CodexSession {
    /// Handles one JSON-RPC message line from `codex app-server --stdio`.
    pub(crate) fn handle(&mut self, v: Value) {
        let has_id = !v["id"].is_null();
        let method = v["method"].as_str().map(str::to_string);
        match (has_id, method) {
            (true, None) => self.handle_response(v),
            (true, Some(m)) => self.handle_server_request(v["id"].clone(), &m, &v["params"]),
            (false, Some(m)) => self.handle_notification(&m, &v["params"]),
            (false, None) => {}
        }
    }

    fn handle_response(&mut self, v: Value) {
        let Some(id) = v["id"].as_u64() else { return };
        let Some(kind) = self.state.outgoing.remove(&id) else { return };
        if let OutgoingKind::SubagentItems(thread) = &kind {
            self.subagents.history(thread, id, &v);
            return;
        }
        self.finish_question_reply(id, v["error"].is_null());
        // A short turn may already have completed and dispatched the queue
        // before its start acknowledgement arrives.
        if matches!(kind, OutgoingKind::TurnStart | OutgoingKind::ReviewStart)
            && self
                .state
                .outgoing
                .iter()
                .any(|(&other, kind)| other > id && matches!(kind, OutgoingKind::TurnStart | OutgoingKind::ReviewStart))
        {
            return;
        }
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            // Rate limits require ChatGPT auth; silently ignore on API-key accounts.
            if matches!(kind, OutgoingKind::RateLimits | OutgoingKind::SkillsList | OutgoingKind::McpStatus) {
                return;
            }
            let msg = err["message"].as_str().unwrap_or("Codex request failed");
            self.items.push(Item::Error(msg.to_string()));
            if matches!(
                kind,
                OutgoingKind::TurnStart
                    | OutgoingKind::ReviewStart
                    | OutgoingKind::ThreadStart
                    | OutgoingKind::ThreadResume
                    | OutgoingKind::ThreadFork
            ) {
                self.busy = false;
                self.state.pending_turns.clear();
                self.state.pending_review = None;
            }
            if kind == OutgoingKind::ApproveGuardian {
                self.notices.push(Notice { warning: true, text: msg.to_string() });
            }
            return;
        }
        let result = &v["result"];
        match kind {
            OutgoingKind::Initialize => {
                self.write_line(&app_server::initialized_notification());
                let m_id = self.state.alloc_id(OutgoingKind::ModelList);
                let s_id = self.state.alloc_id(OutgoingKind::SkillsList);
                let mcp_id = self.state.alloc_id(OutgoingKind::McpStatus);
                let rl_id = self.state.alloc_id(OutgoingKind::RateLimits);
                let thread_req = if let Some(fork_id) = self.fork_from.clone() {
                    let tid = self.state.alloc_id(OutgoingKind::ThreadFork);
                    app_server::thread_fork_request(tid, &fork_id, &self.cwd, &self.model, self.mode)
                } else if let Some(resume_id) = self.session_id.clone().filter(|_| self.conversation) {
                    let tid = self.state.alloc_id(OutgoingKind::ThreadResume);
                    app_server::thread_resume_request(tid, &resume_id, &self.cwd, &self.model, self.mode)
                } else {
                    let tid = self.state.alloc_id(OutgoingKind::ThreadStart);
                    app_server::thread_start_request(tid, &self.cwd, &self.model, self.mode)
                };
                self.write_line(&json!({ "id": m_id, "method": "model/list", "params": {} }));
                self.write_line(&json!({
                    "id": s_id,
                    "method": "skills/list",
                    "params": { "cwds": [self.cwd.to_string_lossy()] }
                }));
                self.write_line(&json!({ "id": mcp_id, "method": "mcpServerStatus/list", "params": {} }));
                self.write_line(&json!({ "id": rl_id, "method": "account/rateLimits/read", "params": {} }));
                self.write_line(&thread_req);
            }
            OutgoingKind::ModelList => {
                self.state.init_models = app_server::parse_models(result);
                self.maybe_emit_init();
            }
            OutgoingKind::SkillsList => {
                let (commands, paths) = app_server::parse_skills(result);
                self.state.skills = paths;
                self.state.init_commands = commands;
                self.maybe_emit_init();
            }
            OutgoingKind::McpStatus => {
                let (servers, tools) = app_server::parse_mcp_servers(result);
                self.mcp = servers;
                self.mcp_tools = tools;
            }
            OutgoingKind::McpReload => {
                self.notices.push(Notice { warning: false, text: "Reloaded MCP servers".into() });
                self.refresh_mcp();
            }
            OutgoingKind::RateLimits => {
                if let Some(limits) = app_server::parse_rate_limits(result) {
                    self.limits = Some(limits);
                }
            }
            OutgoingKind::ThreadStart | OutgoingKind::ThreadResume | OutgoingKind::ThreadFork => {
                let thread = &result["thread"];
                if let Some(tid) = thread["id"].as_str() {
                    self.session_id = Some(tid.to_string());
                    self.state.thread_id = Some(tid.to_string());
                    if kind == OutgoingKind::ThreadFork {
                        self.fork_from = None;
                    }
                }
                let should_hydrate =
                    matches!(kind, OutgoingKind::ThreadResume | OutgoingKind::ThreadFork) && !self.state.hydrated;
                if should_hydrate {
                    let turns = thread["turns"].as_array();
                    if let Some(turns) = turns.filter(|t| !t.is_empty()) {
                        self.hydrate_turns(turns);
                        self.state.hydrated = true;
                    } else if let Some(tid) = thread["id"].as_str()
                        && (!result["itemsBackwardsCursor"].is_null() || !result["turnsBackwardsCursor"].is_null())
                    {
                        let req_id = self.state.alloc_id(OutgoingKind::ThreadItemsList);
                        self.write_line(&app_server::thread_items_list_request(req_id, tid, None));
                    } else {
                        self.state.hydrated = true;
                    }
                }
                // Resuming an already running thread need not replay turn/started.
                if kind == OutgoingKind::ThreadResume
                    && thread["status"]["type"] == "active"
                    && let Some(turn) = thread["turns"].as_array().and_then(|turns| turns.last())
                    && turn["status"] == "inProgress"
                    && let Some(id) = turn["id"].as_str()
                {
                    self.state.active_turn_id = Some(id.to_string());
                    self.busy = true;
                    self.finished = false;
                    self.subagents.restore(id, turn, self.state.thread_id.as_deref());
                }
                self.flush_pending_turns();
            }
            OutgoingKind::ThreadItemsList => {
                if let Some(entries) = result["data"].as_array() {
                    for entry in entries {
                        let turn_id = entry["turnId"].as_str().unwrap_or("");
                        self.replay_item(turn_id, &entry["item"]);
                    }
                }
                if let Some(cursor) = result["nextCursor"].as_str().filter(|s| !s.is_empty())
                    && let Some(tid) = self.state.thread_id.clone()
                {
                    let req_id = self.state.alloc_id(OutgoingKind::ThreadItemsList);
                    self.write_line(&app_server::thread_items_list_request(req_id, &tid, Some(cursor)));
                } else {
                    self.state.hydrated = true;
                }
                self.revision += 1;
            }
            OutgoingKind::TurnStart | OutgoingKind::ReviewStart => {
                if self.busy
                    && self.state.active_turn_id.is_none()
                    && let Some(tid) = result["turn"]["id"].as_str()
                {
                    self.state.active_turn_id = Some(tid.to_string());
                }
            }
            OutgoingKind::ThreadRevert => {
                self.items.clear();
                self.subagents.clear();
                self.async_questions.clear();
                self.revision += 1;
                self.perm_gen += 1;
                self.finished = false;
                self.turn_diff = None;
                self.prediction = None;
                self.guardian_denial = None;
                self.state.turn_points.clear();
                self.state.live_items.clear();
                self.state.live_cmd_output.clear();
                self.state.live_mcp_progress.clear();
                self.state.live_file_changes.clear();
                self.state.plan_todos.clear();
                self.state.hydrated = false;
                if let Some(turns) = result["thread"]["turns"].as_array() {
                    self.hydrate_turns(turns);
                    self.state.hydrated = true;
                }
            }
            OutgoingKind::SubagentItems(_)
            | OutgoingKind::ApproveGuardian
            | OutgoingKind::TurnSteer
            | OutgoingKind::TurnInterrupt
            | OutgoingKind::ThreadCompact
            | OutgoingKind::ThreadSetName => {}
        }
    }

    fn maybe_emit_init(&mut self) {
        if self.state.init_models.is_empty() && self.state.init_commands.is_empty() {
            return;
        }
        self.init = Some(Init { commands: self.state.init_commands.clone(), models: self.state.init_models.clone() });
        self.state.init_emitted = true;
    }

    fn flush_pending_turns(&mut self) {
        let Some(tid) = self.state.thread_id.clone() else { return };
        if let Some(target) = self.state.pending_review.take() {
            self.begin_review(&tid, &target);
            return;
        }
        let pending = std::mem::take(&mut self.state.pending_turns);
        if pending.is_empty() {
            return;
        }
        let skills = self.state.skills.clone();
        let mut iter = pending.into_iter();
        if let Some(first) = iter.next() {
            let (inputs, _) =
                app_server::build_user_inputs(&self.cwd, &first.text, first.attachments, &first.shell_blocks, &skills);
            self.begin_turn(&tid, inputs);
        }
        for rest in iter {
            self.queue.push(rest.text, rest.attachments);
        }
    }

    fn handle_server_request(&mut self, rpc_id: Value, method: &str, params: &Value) {
        self.quiet_since = Instant::now();
        let req_key = format!("codex-req-{}", rpc_id.to_string().trim_matches('"'));
        let ix = self.items.len();
        match method {
            "item/commandExecution/requestApproval" => {
                if self.mode == Mode::Bypass {
                    self.write_line(&app_server::rpc_response(&rpc_id, json!({ "decision": "accept" })));
                    return;
                }
                let cmd = params["command"].as_str().unwrap_or("").to_string();
                let cwd = params["cwd"].as_str().unwrap_or("");
                let reason = params["reason"].as_str().unwrap_or("").to_string();
                let exec_amend: Option<Vec<String>> = params["proposedExecpolicyAmendment"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .filter(|v: &Vec<String>| !v.is_empty());
                let net_amend = params["proposedNetworkPolicyAmendments"]
                    .as_array()
                    .and_then(|a| a.iter().find(|n| n["action"] == "allow"))
                    .cloned();
                let mut suggestions = vec![json!({ "type": "codexSession" })];
                if let Some(amend) = &exec_amend {
                    suggestions.push(json!({
                        "type": "addRules",
                        "behavior": "allow",
                        "rules": [{ "toolName": "Bash", "ruleContent": format!("{}:*", amend.join(" ")) }]
                    }));
                } else if let Some(net) = &net_amend
                    && let Some(host) = net["host"].as_str()
                {
                    suggestions.push(json!({
                        "type": "addRules",
                        "behavior": "allow",
                        "rules": [{ "toolName": "WebFetch", "ruleContent": format!("domain:{host}") }]
                    }));
                }
                self.state.pending_requests.insert(
                    req_key.clone(),
                    PendingRequest {
                        rpc_id,
                        kind: PendingKind::CommandExecution {
                            execpolicy_amendment: exec_amend,
                            network_amendment: net_amend,
                        },
                    },
                );
                self.items.push(Item::Permission {
                    request_id: req_key,
                    tool: "Bash".into(),
                    input: json!({ "command": cmd, "cwd": cwd }),
                    suggestions: Value::Array(suggestions),
                    description: cmd,
                    why: reason,
                    state: PermState::Pending,
                });
            }
            "item/fileChange/requestApproval" => {
                if matches!(self.mode, Mode::AcceptEdits | Mode::Bypass) {
                    self.write_line(&app_server::rpc_response(&rpc_id, json!({ "decision": "accept" })));
                    return;
                }
                let item_id = params["itemId"].as_str().unwrap_or("");
                let reason = params["reason"].as_str().unwrap_or("").to_string();
                let input =
                    self.state.live_file_changes.get(item_id).cloned().unwrap_or_else(|| json!({ "changes": [] }));
                self.state
                    .pending_requests
                    .insert(req_key.clone(), PendingRequest { rpc_id, kind: PendingKind::FileChange });
                self.items.push(Item::Permission {
                    request_id: req_key,
                    tool: "Patch".into(),
                    input,
                    suggestions: json!([{ "type": "setMode", "mode": "acceptEdits" }]),
                    description: "Apply file changes".into(),
                    why: reason,
                    state: PermState::Pending,
                });
            }
            "item/tool/requestUserInput" => {
                let (input, question_ids) = app_server::build_ask_user_input(params);
                if question_ids.is_empty() {
                    self.write_line(&app_server::rpc_response(&rpc_id, json!({ "answers": {} })));
                    return;
                }
                let request = PendingRequest { rpc_id, kind: PendingKind::UserInput { question_ids } };
                if params["isBlocking"] == false {
                    self.queue_question_request(req_key, input, request);
                    return;
                }
                self.state.pending_requests.insert(req_key.clone(), request);
                self.items.push(Item::Permission {
                    request_id: req_key,
                    tool: "AskUserQuestion".into(),
                    input,
                    suggestions: Value::Null,
                    description: "Codex has a question".into(),
                    why: String::new(),
                    state: PermState::Pending,
                });
            }
            "item/permissions/requestApproval" => {
                if self.mode == Mode::Bypass {
                    self.write_line(&app_server::rpc_response(
                        &rpc_id,
                        json!({ "permissions": params["permissions"], "scope": "session" }),
                    ));
                    return;
                }
                let reason = params["reason"].as_str().unwrap_or("").to_string();
                let requested = params["permissions"].clone();
                self.state.pending_requests.insert(
                    req_key.clone(),
                    PendingRequest { rpc_id, kind: PendingKind::Permissions { requested: requested.clone() } },
                );
                self.items.push(Item::Permission {
                    request_id: req_key,
                    tool: "Permissions".into(),
                    input: requested,
                    suggestions: json!([{ "type": "codexSession" }]),
                    description: "Grant requested permissions".into(),
                    why: reason,
                    state: PermState::Pending,
                });
            }
            "mcpServer/elicitation/request" => {
                let server = params["serverName"].as_str().unwrap_or("mcp");
                self.state
                    .pending_requests
                    .insert(req_key.clone(), PendingRequest { rpc_id, kind: PendingKind::McpElicitation });
                self.items.push(Item::Permission {
                    request_id: req_key,
                    tool: format!("mcp__{server}__elicitation"),
                    input: params.clone(),
                    suggestions: Value::Null,
                    description: format!("{server} requests input"),
                    why: String::new(),
                    state: PermState::Pending,
                });
            }
            _ => {
                self.write_line(&app_server::rpc_error(&rpc_id, -32601, &format!("Unsupported request: {method}")));
            }
        }
        if let Some(Item::Permission { request_id, .. }) = self.items.get(ix)
            && let Some(thread) = params["threadId"].as_str()
        {
            self.subagents.waiting(thread, request_id);
        }
    }

    fn handle_notification(&mut self, method: &str, params: &Value) {
        // The app server multiplexes child threads on this connection. Requests
        // (including child approvals) are connection-wide and resolve by RPC ID.
        if method == "serverRequest/resolved" {
            self.resolve_question_request(&params["requestId"]);
            let req_id = params["requestId"].to_string();
            let key = format!("codex-req-{}", req_id.trim_matches('"'));
            self.subagents.resolved(&key);
            self.state.pending_requests.remove(&key);
            self.cancel_permissions(|r| r == key);
            return;
        }
        let owner = self.state.thread_id.as_deref().or(self.session_id.as_deref());
        if method == "thread/started" {
            self.subagents.discover(&params["thread"], owner);
            return;
        }
        if let Some(thread) = params["threadId"].as_str()
            && owner != Some(thread)
        {
            self.subagents.notify(thread, method, params);
            return;
        }
        // Lifecycle events nest the ID under turn. Items and deltas use turnId.
        // A subagent can share the parent's rootTurnId but has its own turn ID.
        let turn_id = params["turn"]["id"].as_str().or_else(|| params["turnId"].as_str());
        if let (Some(active), Some(incoming)) = (self.state.active_turn_id.as_deref(), turn_id)
            && active != incoming
        {
            return;
        }
        match method {
            "turn/started" => {
                if let Some(tid) = turn_id {
                    self.subagents.begin(tid);
                    self.state.active_turn_id = Some(tid.to_string());
                    self.state.turn_started = Some(Instant::now());
                    if let Some(Item::User { text, .. }) =
                        self.items.iter().rev().find(|i| matches!(i, Item::User { .. }))
                        && self.state.turn_points.last().map(|(id, _)| id.as_str()) != Some(tid)
                    {
                        self.state.turn_points.push((tid.to_string(), text.clone()));
                    }
                }
                self.prediction = None;
                self.guardian_reviewing = false;
                self.guardian_denial = None;
                self.busy = true;
                self.finished = false;
                self.answered = false;
                self.quiet_since = Instant::now();
            }
            "item/started" => {
                self.subagents.activity(owner, &params["item"]);
                self.answered = true;
                self.quiet_since = Instant::now();
                self.start_item(&params["item"]);
            }
            "item/completed" => {
                self.subagents.activity(owner, &params["item"]);
                self.answered = true;
                self.quiet_since = Instant::now();
                self.in_block = false;
                self.finish_item(&params["item"], true);
            }
            "item/agentMessage/delta" | "item/plan/delta" => {
                let item_id = params["itemId"].as_str().unwrap_or("");
                let delta = params["delta"].as_str().unwrap_or("");
                if delta.is_empty() {
                    return;
                }
                self.answered = true;
                self.in_block = true;
                self.quiet_since = Instant::now();
                if let Some(&ix) = self.state.live_items.get(item_id)
                    && let Some(Item::Assistant(text)) = self.items.get_mut(ix)
                {
                    text.push_str(delta);
                } else {
                    let ix = self.items.len();
                    self.items.push(Item::Assistant(delta.to_string()));
                    if !item_id.is_empty() {
                        self.state.live_items.insert(item_id.to_string(), ix);
                    }
                }
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                let item_id = params["itemId"].as_str().unwrap_or("");
                let delta = params["delta"].as_str().unwrap_or("");
                if delta.is_empty() {
                    return;
                }
                self.answered = true;
                self.in_block = true;
                self.quiet_since = Instant::now();
                if let Some(&ix) = self.state.live_items.get(item_id)
                    && let Some(Item::Thinking(t)) = self.items.get_mut(ix)
                {
                    t.text.push_str(delta);
                } else {
                    let ix = self.items.len();
                    let mut thought = Thought::live();
                    thought.text.push_str(delta);
                    self.items.push(Item::Thinking(thought));
                    if !item_id.is_empty() {
                        self.state.live_items.insert(item_id.to_string(), ix);
                    }
                }
            }
            "item/reasoning/summaryPartAdded" => {
                let item_id = params["itemId"].as_str().unwrap_or("");
                if let Some(&ix) = self.state.live_items.get(item_id)
                    && let Some(Item::Thinking(t)) = self.items.get_mut(ix)
                    && !t.text.is_empty()
                    && !t.text.ends_with("\n\n")
                {
                    t.text.push_str("\n\n");
                }
            }
            "item/commandExecution/outputDelta" => {
                let item_id = params["itemId"].as_str().unwrap_or("");
                let delta = params["delta"].as_str().unwrap_or("");
                if !item_id.is_empty() && !delta.is_empty() {
                    let buf = self.state.live_cmd_output.entry(item_id.to_string()).or_default();
                    if buf.len() < 128 * 1024 {
                        buf.push_str(delta);
                        self.revision += 1;
                    }
                }
            }
            "item/mcpToolCall/progress" => {
                let item_id = params["itemId"].as_str().unwrap_or("");
                let msg = params["message"].as_str().unwrap_or("").trim();
                if !item_id.is_empty() && !msg.is_empty() {
                    self.state.live_mcp_progress.insert(item_id.to_string(), msg.to_string());
                    self.revision += 1;
                }
            }
            "turn/diff/updated" => {
                if let Some(diff) = params["diff"].as_str() {
                    if diff.trim().is_empty() {
                        self.turn_diff = None;
                    } else {
                        self.turn_diff = Some(app_server::parse_turn_diff(diff));
                    }
                }
            }
            "thread/prediction/updated" => {
                let res = &params["result"];
                self.prediction = if res["type"].as_str() == Some("completed") {
                    res["text"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
                } else {
                    None
                };
            }
            "thread/name/updated" => {
                if let Some(name) = params["threadName"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    self.thread_title = Some(name.to_string());
                }
            }
            "item/autoApprovalReview/started" | "autoApprovalReview/strictReviewRequired" => {
                self.guardian_reviewing = true;
            }
            "item/autoApprovalReview/completed" => {
                self.guardian_reviewing = false;
                let review = &params["review"];
                let status = review["status"].as_str().unwrap_or("");
                if matches!(status, "denied" | "timedOut") {
                    let review_id = params["reviewId"].as_str().unwrap_or("").to_string();
                    let summary = app_server::format_guardian_action(&params["action"]);
                    let rationale = review["rationale"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(if status == "timedOut" {
                            "Guardian review timed out before approving this action."
                        } else {
                            "Guardian blocked this action as potentially risky."
                        })
                        .to_string();
                    let risk_level = review["riskLevel"].as_str().map(str::to_string);
                    let event = params.get("event").filter(|e| !e.is_null()).cloned();
                    self.guardian_denial = Some(GuardianDenial { review_id, summary, rationale, risk_level, event });
                } else if status == "approved" {
                    self.guardian_denial = None;
                }
            }
            "guardianWarning" => {
                if let Some(msg) = params["message"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    self.notices.push(Notice { warning: true, text: msg.to_string() });
                }
            }
            "skills/changed" => {
                let s_id = self.state.alloc_id(OutgoingKind::SkillsList);
                self.write_line(&json!({
                    "id": s_id,
                    "method": "skills/list",
                    "params": { "cwds": [self.cwd.to_string_lossy()] }
                }));
            }
            "mcpServer/startupStatus/updated" => {
                if let Some(name) = params["name"].as_str().filter(|s| !s.is_empty()) {
                    let status = match params["status"].as_str() {
                        Some("ready") => mcp::Status::Connected,
                        Some("failed" | "cancelled") => {
                            if params["failureReason"].as_str() == Some("reauthenticationRequired") {
                                mcp::Status::NeedsAuth
                            } else {
                                mcp::Status::Failed
                            }
                        }
                        _ => mcp::Status::Pending,
                    };
                    let refresh = matches!(status, mcp::Status::Connected | mcp::Status::Failed);
                    if let Some(s) = self.mcp.iter_mut().find(|s| s.name == name) {
                        s.status = status;
                    } else {
                        self.mcp.push(mcp::Server { name: name.to_string(), status });
                    }
                    if refresh {
                        self.refresh_mcp();
                    }
                }
            }
            "model/rerouted" => {
                let from = params["fromModel"].as_str().unwrap_or("");
                let to = params["toModel"].as_str().unwrap_or("");
                if !to.is_empty() {
                    let text = if from.is_empty() {
                        format!("Codex rerouted this turn to {to}")
                    } else {
                        format!("Codex rerouted {from} → {to}")
                    };
                    self.notices.push(Notice { warning: false, text });
                }
            }
            "warning" => {
                if let Some(msg) = params["message"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    self.notices.push(Notice { warning: true, text: msg.to_string() });
                }
            }
            "configWarning" | "deprecationNotice" => {
                let summary = params["summary"].as_str().unwrap_or("").trim();
                let details = params["details"].as_str().unwrap_or("").trim();
                if !summary.is_empty() {
                    let text =
                        if details.is_empty() { summary.to_string() } else { format!("{summary} — {details}") };
                    self.notices.push(Notice { warning: true, text });
                }
            }
            "item/fileChange/patchUpdated" => {
                let item_id = params["itemId"].as_str().unwrap_or("");
                if let Some(changes) = params["changes"].as_array() {
                    let (summary, input, _) = app_server::format_file_changes(changes);
                    self.state.live_file_changes.insert(item_id.to_string(), input.clone());
                    if let Some(&ix) = self.state.live_items.get(item_id)
                        && let Some(Item::ToolUse { summary: s, input: i, .. }) = self.items.get_mut(ix)
                    {
                        *s = summary;
                        *i = serde_json::to_string_pretty(&input).unwrap_or_default();
                        self.revision += 1;
                    }
                }
            }
            "turn/plan/updated" => {
                self.state.plan_todos = app_server::parse_plan(params);
                self.revision += 1;
            }
            "thread/tokenUsage/updated" => {
                let tu = &params["tokenUsage"];
                let last = &tu["last"];
                let tokens = last["totalTokens"].as_u64().or_else(|| {
                    Some(
                        last["inputTokens"].as_u64().unwrap_or(0)
                            + last["cachedInputTokens"].as_u64().unwrap_or(0)
                            + last["cacheWriteInputTokens"].as_u64().unwrap_or(0),
                    )
                });
                let window = tu["modelContextWindow"].as_u64();
                if let Some(t) = tokens.filter(|&t| t > 0) {
                    self.context = ContextUse { tokens: t, window: window.or(self.context.window) };
                }
            }
            "account/rateLimits/updated" => {
                if let Some(limits) = app_server::parse_rate_limits(params) {
                    self.limits = Some(limits);
                }
            }
            "thread/compacted" => {
                self.context.tokens = 0;
            }
            "turn/completed" => {
                // A queued turn may be starting without an ID yet. Never let a
                // duplicate completion close it or drain the queue a second time.
                if !self.busy || self.state.active_turn_id.is_none() {
                    return;
                }
                self.settle_thoughts();
                let started = self.state.turn_started.take();
                let duration_ms = params["turn"]["durationMs"]
                    .as_u64()
                    .unwrap_or_else(|| started.map_or(0, |s| s.elapsed().as_millis() as u64));
                let status = params["turn"]["status"].as_str().unwrap_or("completed");
                let is_error = matches!(status, "failed" | "interrupted");
                if is_error && let Some(msg) = params["turn"]["error"]["message"].as_str().filter(|m| !m.is_empty()) {
                    self.items.push(Item::Error(msg.to_string()));
                }
                let (tools, files) = self.turn_recap();
                self.items.push(Item::Result { cost: 0.0, duration_ms, is_error, tools, files });
                self.busy = false;
                self.finished = true;
                self.in_block = false;
                self.guardian_reviewing = false;
                self.state.active_turn_id = None;
                self.state.live_items.clear();
                self.state.live_cmd_output.clear();
                self.state.live_mcp_progress.clear();
                self.state.live_file_changes.clear();
                let rl_id = self.state.alloc_id(OutgoingKind::RateLimits);
                self.write_line(&json!({ "id": rl_id, "method": "account/rateLimits/read", "params": {} }));
                if !self.hold_queue
                    && let Some(next) = self.queue.take_all()
                {
                    self.send(next.text, next.attachments);
                }
            }
            "error" => {
                let will_retry = params["willRetry"].as_bool().unwrap_or(false);
                if !will_retry {
                    let msg =
                        params["error"]["message"].as_str().or(params["message"].as_str()).unwrap_or("Codex error");
                    self.items.push(Item::Error(msg.to_string()));
                }
            }
            _ => {}
        }
    }
}
