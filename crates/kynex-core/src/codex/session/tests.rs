//! End-to-end JSON-RPC 2.0 tests for [`CodexSession`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use serde_json::{Value, json};

use super::CodexSession;
use super::subagents::Status;
use crate::claude::questions::{Form, Step};
use crate::claude::session::{Answer, Attachment, Item, Preview};
use crate::project::Mode;

fn codex_session(cwd: PathBuf) -> (CodexSession, Receiver<String>) {
    let mut s = CodexSession::new(cwd, Arc::new(|| {}));
    let (tx, rx) = mpsc::channel();
    s.stdin = Some(tx);
    (s, rx)
}

fn drain(rx: &Receiver<String>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(line) = rx.try_recv() {
        out.push(serde_json::from_str(&line).expect("valid outgoing JSON-RPC"));
    }
    out
}

fn dummy_preview() -> Preview {
    Arc::new(())
}

fn with_worker() -> (CodexSession, Receiver<String>) {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.state.thread_id = Some("main".into());
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "main", "turn": { "id": "parent" } } }));
    s.handle(json!({ "method": "thread/started", "params": { "thread": {
        "id": "worker", "parentThreadId": "main", "agentNickname": "River", "agentRole": "reviewer"
    } } }));
    (s, rx)
}

fn activity(parent: &str, child: &str, path: &str, kind: &str) -> Value {
    json!({ "method": "item/completed", "params": { "threadId": parent, "item": {
        "type": "subAgentActivity", "agentThreadId": child, "agentPath": path, "kind": kind
    } } })
}

#[test]
fn subagent_tree_tracks_nested_tasks_once_and_keeps_completed_siblings() {
    let (mut s, rx) = with_worker();
    assert_eq!(s.subagents.get("worker").unwrap().name(), "River");
    s.handle(activity("main", "worker", "/root/review", "started"));
    s.handle(activity("main", "tests", "/root/tests", "started"));
    s.handle(activity("worker", "nested", "/root/review/check", "started"));
    s.handle(activity("worker", "main", "/root", "interacted"));
    s.handle(activity("nested", "main", "/root", "interacted"));
    s.handle(activity("worker", "other", "/root/other", "interacted"));
    assert!(s.subagents.get("main").is_none());
    assert!(s.subagents.get("other").is_none());
    s.handle(activity("main", "tests", "/root/tests", "completed"));
    s.handle(activity("unrelated", "other", "/root/other", "started"));
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "nested", "turn": { "id": "n1" } } }));
    s.handle(json!({ "method": "item/started", "params": {
        "threadId": "nested", "turnId": "n1", "item": { "id": "cmd", "type": "commandExecution", "command": "check" }
    } }));
    let rows: Vec<_> = s
        .subagents
        .tree(|_| false)
        .into_iter()
        .map(|(depth, a, branch)| (depth, a.name(), a.activity(), branch))
        .collect();
    assert_eq!(
        rows,
        [(0, "review", "Working", true), (1, "check", "Running command", false), (0, "tests", "Completed", false)]
    );
    assert!(s.subagents.take_changed());
    let folded = s.subagents.tree(|id| id == "worker");
    assert_eq!(folded.len(), 2);
    assert_eq!(folded[1].1.name(), "tests");
    s.handle(json!({ "method": "turn/completed", "params": {
        "threadId": "nested", "turn": { "id": "n1", "status": "failed", "durationMs": 8350 }
    } }));
    s.handle(activity("worker", "nested", "/root/review/check", "completed"));
    let check = s.subagents.get("nested").unwrap();
    assert_eq!(check.status(), Status::Failed);
    assert_eq!(check.elapsed().as_millis(), 8350);
    assert!(s.busy && s.items.is_empty() && drain(&rx).is_empty());
    s.handle(activity("main", "worker", "/root/review", "completed"));
    assert!(!s.subagents.running());
    assert_eq!(s.subagents.len(), 3);
    s.handle(json!({ "method": "turn/completed", "params": { "threadId": "main", "turn": { "id": "parent" } } }));
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "main", "turn": { "id": "next" } } }));
    assert!(s.subagents.is_empty());
    s.handle(activity("main", "worker", "/root/review", "interacted"));
    assert_eq!(s.subagents.get("worker").unwrap().status(), Status::Working);
}

#[test]
fn child_restarts_ignore_stale_completions_and_track_input() {
    let (mut s, _) = with_worker();
    for turn in ["old", "current"] {
        s.handle(json!({ "method": "turn/started", "params": { "threadId": "worker", "turn": { "id": turn } } }));
    }
    s.handle(json!({ "method": "turn/completed", "params": { "threadId": "worker", "turn": { "id": "old" } } }));
    assert_eq!(s.subagents.get("worker").unwrap().status(), Status::Working);
    s.handle(json!({ "method": "thread/status/changed", "params": {
        "threadId": "worker", "status": { "type": "active", "activeFlags": ["waitingOnApproval"] }
    } }));
    assert_eq!(s.subagents.get("worker").unwrap().status(), Status::Waiting);
    s.handle(json!({ "method": "thread/status/changed", "params": {
        "threadId": "worker", "status": { "type": "active", "activeFlags": [] }
    } }));
    s.handle(json!({ "method": "item/tool/requestUserInput", "id": "q", "params": {
        "threadId": "worker", "questions": [{ "id": "target", "question": "Which target?" }]
    } }));
    assert!(s.waiting());
    assert_eq!(s.subagents.get("worker").unwrap().status(), Status::Waiting);
    s.handle(json!({ "method": "serverRequest/resolved", "params": { "threadId": "worker", "requestId": "q" } }));
    assert!(!s.waiting());
    assert_eq!(s.subagents.get("worker").unwrap().status(), Status::Working);
    s.handle(activity("main", "worker", "/root/review", "interrupted"));
    assert_eq!(s.subagents.get("worker").unwrap().status(), Status::Interrupted);
    s.kill();
    assert!(s.subagents.is_empty());
}

#[test]
fn inspecting_a_worker_reads_pages_without_resuming_or_mutating_the_parent() {
    let (mut s, rx) = with_worker();
    s.queue.push("later".into(), Vec::new());
    s.inspect_subagent("unrelated", false);
    s.inspect_subagent("worker", false);
    s.inspect_subagent("worker", false);
    let req = drain(&rx);
    assert_eq!(req.len(), 1);
    assert_eq!(req[0]["method"], "thread/items/list");
    assert_eq!(req[0]["params"]["threadId"], "worker");
    assert_eq!(req[0]["params"]["sortDirection"], "desc");
    s.handle(json!({ "method": "item/agentMessage/delta", "params": {
        "threadId": "worker", "itemId": "r", "delta": "Live"
    } }));
    s.handle(json!({ "id": req[0]["id"], "result": { "nextCursor": "older", "data": [
        { "item": { "type": "agentMessage", "id": "r", "text": "Li" } },
        { "item": { "type": "reasoning", "id": "hidden", "content": ["internal"] } },
        { "item": { "type": "commandExecution", "id": "cmd", "command": "cargo test", "aggregatedOutput": "ok" } }
    ] } }));
    let log = &s.subagents.get("worker").unwrap().transcript;
    assert_eq!(log.entries.len(), 2);
    assert_eq!(log.entries[0].output, "ok");
    assert_eq!(log.entries[1].text, "Live");
    assert!(log.has_older());
    s.inspect_subagent("worker", true);
    let req = drain(&rx);
    assert_eq!(req[0]["params"]["cursor"], "older");
    s.handle(json!({ "id": req[0]["id"], "result": { "data": [
        { "item": { "type": "userMessage", "id": "u", "content": [{ "type": "text", "text": "Test it" }] } }
    ] } }));
    s.handle(json!({ "method": "item/completed", "params": { "threadId": "worker",
        "item": { "type": "agentMessage", "id": "r", "text": "Live reply" }
    } }));
    let log = &s.subagents.get("worker").unwrap().transcript;
    assert_eq!(log.entries.len(), 3);
    assert_eq!(log.entries[0].text, "Test it");
    assert_eq!(log.entries[2].text, "Live reply");
    assert!(!log.has_older());
    assert!(s.busy && s.items.is_empty() && s.can_steer());
    assert_eq!(s.queue.items().len(), 1);
    assert_eq!(s.state.active_turn_id.as_deref(), Some("parent"));
    assert!(drain(&rx).is_empty());
}

#[test]
fn child_history_errors_are_local_and_retryable() {
    let (mut s, rx) = with_worker();
    s.inspect_subagent("worker", false);
    let req = drain(&rx);
    s.handle(json!({ "id": req[0]["id"], "error": { "message": "Not ready" } }));
    assert!(s.items.is_empty() && s.busy);
    assert_eq!(s.subagents.get("worker").unwrap().transcript.error.as_deref(), Some("Not ready"));
    s.inspect_subagent("worker", true);
    assert_eq!(drain(&rx).len(), 1);
    assert!(s.subagents.get("worker").unwrap().transcript.loading());
}

#[test]
fn child_command_output_survives_completion_and_late_history_is_ignored_after_reset() {
    let (mut s, rx) = with_worker();
    let command = json!({ "type": "commandExecution", "id": "exec", "command": "cargo check" });
    s.handle(json!({ "method": "item/started", "params": { "threadId": "worker", "item": command } }));
    s.handle(json!({ "method": "item/commandExecution/outputDelta", "params": {
        "threadId": "worker", "itemId": "exec", "delta": "done"
    } }));
    s.handle(json!({ "method": "item/completed", "params": { "threadId": "worker", "item": command } }));
    let log = &s.subagents.get("worker").unwrap().transcript;
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].output, "done");
    assert!(s.live_output("exec").is_none());
    s.inspect_subagent("worker", false);
    let request = drain(&rx);
    s.subagents.clear();
    s.handle(activity("main", "worker", "/root/new", "started"));
    s.handle(json!({ "id": request[0]["id"], "result": { "data": [{ "item": command }] } }));
    assert!(s.subagents.get("worker").unwrap().transcript.entries.is_empty());
}

#[test]
fn subagent_turn_cannot_finish_the_parent_or_flush_its_queue() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.state.thread_id = Some("main".into());
    s.send("Do the work".into(), vec![]);
    let start = drain(&rx);
    s.handle(json!({ "id": start[0]["id"], "result": { "turn": { "id": "parent" } } }));
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "main", "turn": { "id": "parent" } } }));
    s.queue.push("Next task".into(), vec![]);
    s.handle(activity("main", "worker", "/root/review", "started"));
    s.handle(json!({ "method": "item/started", "params": {
        "threadId": "main", "turnId": "parent", "item": { "type": "agentMessage", "id": "msg", "text": "Still " }
    } }));
    let started = s.state.turn_started;
    let child = json!({ "id": "child", "rootTurnId": "parent" });
    s.handle(json!({ "method": "thread/name/updated", "params": { "threadId": "worker", "threadName": "Worker" } }));
    assert!(s.take_thread_title().is_none());
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "worker", "turn": child } }));
    s.handle(json!({ "method": "item/agentMessage/delta", "params": {
        "threadId": "worker", "turnId": "child", "itemId": "msg", "delta": "child text"
    } }));
    s.handle(json!({ "method": "item/completed", "params": {
        "threadId": "worker", "turnId": "child", "item": { "type": "agentMessage", "id": "done", "text": "Child done" }
    } }));
    s.handle(json!({ "method": "turn/completed", "params": { "threadId": "worker", "turn": child } }));
    assert!(drain(&rx).is_empty(), "child completion must not dispatch the next message");
    assert!(s.busy && !s.finished && s.can_steer());
    assert_eq!(s.state.active_turn_id.as_deref(), Some("parent"));
    assert_eq!(s.state.turn_started, started);
    assert_eq!(s.rewind_points().len(), 1);
    assert_eq!(s.queue.items().len(), 1);
    s.handle(json!({ "method": "item/agentMessage/delta", "params": {
        "threadId": "main", "turnId": "parent", "itemId": "msg", "delta": "working"
    } }));
    assert!(matches!(&s.items[..], [Item::User { .. }, Item::Assistant(t)] if t == "Still working"));
    s.steer("Adjust the task".into(), vec![]);
    assert_eq!(drain(&rx)[0]["params"]["expectedTurnId"], "parent");
    s.handle(json!({ "method": "turn/completed", "params": {
        "threadId": "main", "turn": { "id": "parent", "status": "completed" }
    } }));
    let sent = drain(&rx);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["method"], "turn/start");
    assert_eq!(sent[1]["params"]["input"][0]["text"], "Next task");
    assert!(s.busy && !s.finished && s.queue.is_empty());
    assert_eq!(s.counts().0, 1);
}

#[test]
fn stale_or_duplicate_completion_cannot_end_a_new_turn() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.state.thread_id = Some("main".into());
    let completed = |id: &str| {
        json!({ "method": "turn/completed", "params": {
            "threadId": "main", "turn": { "id": id, "status": "completed" }
        } })
    };
    s.send("Go".into(), vec![]);
    let first = drain(&rx);
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "main", "turn": { "id": "first" } } }));
    s.handle(completed("first"));
    s.handle(completed("first"));
    assert_eq!(s.counts().0, 1);
    s.send("Again".into(), vec![]);
    drain(&rx);
    s.handle(json!({ "id": first[0]["id"], "result": { "turn": { "id": "first" } } }));
    s.handle(completed("first"));
    assert!(s.busy && !s.finished);
    s.handle(json!({ "method": "turn/started", "params": { "threadId": "main", "turn": { "id": "second" } } }));
    s.handle(completed("first"));
    assert!(s.busy && s.can_steer());
    assert!(drain(&rx).is_empty());
    s.handle(completed("second"));
    assert!(!s.busy && s.finished);
    assert_eq!(s.counts().0, 2);
}

#[test]
fn resumed_active_turn_remains_busy_and_uses_server_durations() {
    let (mut s, _rx) = codex_session(std::env::temp_dir());
    let id = s.state.alloc_id(super::OutgoingKind::ThreadResume);
    s.handle(json!({ "id": id, "result": { "thread": {
        "id": "main", "status": { "type": "active" }, "turns": [
            { "id": "old", "status": "completed", "durationMs": 12500, "items": [] },
            { "id": "current", "status": "inProgress", "items": [] }
        ]
    } } }));
    assert!(s.busy && s.can_steer() && !s.finished);
    assert!(matches!(s.items.last(), Some(Item::Result { duration_ms: 12500, .. })));
    s.handle(json!({ "method": "turn/completed", "params": {
        "threadId": "main", "turn": { "id": "current", "status": "completed", "durationMs": 31400 }
    } }));
    assert!(!s.busy && s.finished);
    assert!(matches!(s.items.last(), Some(Item::Result { duration_ms: 31400, .. })));
}

#[test]
fn subagent_requests_still_resolve_and_global_notices_still_arrive() {
    let (mut s, _rx) = codex_session(std::env::temp_dir());
    s.state.thread_id = Some("main".into());
    s.handle(json!({ "method": "item/tool/requestUserInput", "id": 23, "params": {
        "threadId": "worker", "questions": [{ "id": "target", "question": "Which target?" }]
    } }));
    assert!(s.waiting());
    s.handle(json!({ "method": "serverRequest/resolved", "params": { "threadId": "worker", "requestId": 23 } }));
    assert!(!s.waiting());
    s.handle(json!({ "method": "warning", "params": { "threadId": null, "message": "Global warning" } }));
    assert_eq!(s.take_notices()[0].text, "Global warning");
}

fn async_message(id: &str) -> Value {
    json!({
        "type": "agentMessage", "id": id, "phase": "final_answer", "delivery": "async",
        "text": "Which setup did you mean?\n- Local only\n- Local, with backup",
        "questions": [{ "title": "Which setup did you mean?", "options": ["Local only", "Local, with backup"] }]
    })
}

#[test]
fn live_async_questions_steer_once_without_blocking_or_flushing_the_queue() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.state.thread_id = Some("thread".into());
    s.handle(json!({ "method": "turn/started", "params": { "turn": { "id": "active" } } }));
    s.queue.push("later".into(), vec![]);
    let item = async_message("q1");
    s.handle(json!({ "method": "item/agentMessage/delta", "params": { "itemId": "q1", "delta": "Which" } }));
    s.handle(json!({ "method": "item/completed", "params": { "item": item } }));
    assert!(matches!(&s.items[..], [Item::Assistant(text)] if text == &item["text"]));
    assert!(s.busy && !s.waiting());
    assert!(drain(&rx).is_empty());
    let (q, queued) = s.pending_questions().unwrap();
    assert_eq!(queued, 0);
    let mut form = Form::parse(&q.input);
    assert!(!form.complete());
    assert_eq!(form.choose(1), Step::Submit);
    assert!(s.answer_questions("q1", &form.answers()));
    assert!(!s.answer_questions("q1", &form.answers()));
    s.dismiss_questions("q1");
    assert!(s.pending_questions().unwrap().0.sending());
    let sent = drain(&rx);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["method"], "turn/steer");
    assert_eq!(sent[0]["params"]["expectedTurnId"], "active");
    let reply = "> Which setup did you mean?\n\nLocal, with backup";
    assert_eq!(sent[0]["params"]["input"][0]["text"], reply);
    s.handle(json!({ "id": sent[0]["id"], "result": {} }));
    assert!(s.pending_questions().is_none());
    assert!(matches!(s.items.last(), Some(Item::User { text, .. }) if text == reply));
    assert_eq!(s.queue.items()[0].text, "later");
}

#[test]
fn rejected_steer_keeps_the_form_for_an_idle_follow_up() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.state.thread_id = Some("thread".into());
    s.state.skills.insert("review".into(), PathBuf::from("SKILL.md"));
    s.handle(json!({ "method": "turn/started", "params": { "turn": { "id": "active" } } }));
    let mut item = async_message("q");
    item["questions"] = json!([
        { "title": "Where?", "options": ["Here", "There"] },
        { "title": "Notes?", "options": null }
    ]);
    s.handle(json!({ "method": "item/completed", "params": { "item": item } }));
    let mut form = Form::parse(&s.pending_questions().unwrap().0.input);
    assert_eq!(form.choose(0), Step::Type);
    assert!(!s.answer_questions("q", &form.answers()));
    form.set_other(1, "Try $review, please".into());
    assert_eq!(form.confirm(), Step::Moved);
    assert_eq!(form.confirm(), Step::Submit);
    assert!(s.answer_questions("q", &form.answers()));
    let steer = drain(&rx);
    s.handle(json!({ "method": "turn/completed", "params": { "turn": { "status": "completed" } } }));
    s.handle(json!({ "id": steer[0]["id"], "error": { "message": "Turn already finished" } }));
    assert!(!s.pending_questions().unwrap().0.sending());
    assert!(!s.items.iter().any(|item| matches!(item, Item::User { .. })));
    assert!(!s.busy && !s.can_sleep());
    drain(&rx);
    assert!(s.answer_questions("q", &form.answers()));
    let start = drain(&rx);
    assert_eq!(start[0]["method"], "turn/start");
    let inputs = start[0]["params"]["input"].as_array().unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0]["text"], "> Where?\n\nHere\n\n> Notes?\n\nTry $review, please");
    s.handle(json!({ "id": start[0]["id"], "result": { "turn": { "id": "next" } } }));
    assert!(s.pending_questions().is_none());
}

#[test]
fn async_questions_only_open_live_and_dismiss_locally_in_order() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.replay_item("old", &async_message("past"));
    assert!(matches!(s.items.last(), Some(Item::Assistant(_))));
    for item in [
        json!({ "type": "agentMessage", "id": "plain", "text": "OK?" }),
        json!({ "type": "agentMessage", "id": "notice", "delivery": "async", "text": "FYI", "questions": null }),
        json!({ "type": "agentMessage", "id": "bad", "delivery": "async", "questions": [{"title":" "}] }),
    ] {
        s.handle(json!({ "method": "item/completed", "params": { "item": item } }));
    }
    assert!(s.pending_questions().is_none());
    for id in ["a", "a", "b"] {
        s.handle(json!({ "method": "item/completed", "params": { "item": async_message(id) } }));
    }
    assert_eq!(s.pending_questions().unwrap().1, 1);
    s.dismiss_questions("b");
    assert_eq!(s.pending_questions().unwrap().0.id, "a");
    s.dismiss_questions("a");
    assert_eq!(s.pending_questions().unwrap().0.id, "b");
    s.dismiss_questions("b");
    assert!(s.pending_questions().is_none());
    assert!(drain(&rx).is_empty());
}

#[test]
fn nonblocking_input_requests_use_rpc_ids_and_expire_on_resolution() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    let request = |id: &str| {
        json!({
            "method": "item/tool/requestUserInput", "id": id,
            "params": { "isBlocking": false, "questions": [
                { "id": "first", "question": "Choose", "options": [{ "label": "One, two" }] },
                { "id": "second", "question": "Choose", "options": null }
            ] }
        })
    };
    s.handle(request("one"));
    s.handle(request("two"));
    s.handle(request("three"));
    assert!(!s.waiting());
    s.handle(json!({ "method": "serverRequest/resolved", "params": { "requestId": "two" } }));
    let (q, queued) = s.pending_questions().unwrap();
    assert_eq!(queued, 1);
    let mut form = Form::parse(&q.input);
    form.choose(0);
    form.set_other(1, "Three".into());
    assert!(s.answer_questions("codex-req-one", &form.answers()));
    s.dismiss_questions("codex-req-three");
    assert!(s.pending_questions().is_none());
    let sent = drain(&rx);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["id"], "one");
    assert_eq!(
        sent[0]["result"]["answers"],
        json!({
            "first": { "answers": ["One, two"] }, "second": { "answers": ["Three"] }
        })
    );
    assert_eq!(sent[1]["id"], "three");
    assert_eq!(sent[1]["result"]["answers"], json!({}));
}

#[test]
fn blocking_secret_questions_do_not_echo_the_reply_in_the_transcript() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.handle(json!({ "method": "item/completed", "params": { "item": async_message("a") } }));
    s.handle(json!({
        "method": "item/tool/requestUserInput", "id": 67,
        "params": { "isBlocking": true, "questions": [
            { "id": "key", "question": "Value?", "isSecret": true, "options": null }
        ] }
    }));
    assert!(s.waiting());
    let Some(Item::Permission { input, .. }) = s.items.last() else { panic!("expected question") };
    let mut form = Form::parse(input);
    assert!(form.questions[0].secret);
    form.set_other(0, "sample, value".into());
    s.answer_permission(s.items.len() - 1, Answer::Questions(form.answers()));
    let reply = drain(&rx);
    assert_eq!(reply[0]["result"]["answers"]["key"]["answers"], json!(["sample, value"]));
    assert!(matches!(s.items.last(), Some(Item::Permission {
        state: crate::claude::session::PermState::Allowed(note), ..
    }) if note == "answered"));
    assert!(!s.waiting());
    assert_eq!(s.pending_questions().unwrap().0.id, "a");
}

#[test]
fn handshake_discovers_models_skills_mcp_and_flushes_queued_turn() {
    let tmp = std::env::temp_dir().join(format!("kynex-codex-session-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let img = tmp.join("shot.png");
    std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();

    let (mut s, rx) = codex_session(tmp.clone());
    s.spawn_init();
    let init_msgs = drain(&rx);
    assert_eq!(init_msgs.len(), 1);
    assert_eq!(init_msgs[0]["method"], "initialize");
    let init_id = init_msgs[0]["id"].clone();

    let pasted =
        Attachment { media_type: "image/png".into(), base64: "AAAA".into(), preview: dummy_preview(), path: None };
    s.send("Look at @shot.png please".into(), vec![pasted]);
    assert!(drain(&rx).is_empty(), "turn waits for thread/start");
    assert_eq!(s.items.len(), 1);

    s.handle(json!({ "id": init_id, "result": { "userAgent": "codex/0.177.3" } }));
    let after_init = drain(&rx);
    assert_eq!(after_init[0]["method"], "initialized");
    let thread_start = after_init.iter().find(|m| m["method"] == "thread/start").expect("thread/start");
    let models_req = after_init.iter().find(|m| m["method"] == "model/list").expect("model/list");
    let skills_req = after_init.iter().find(|m| m["method"] == "skills/list").expect("skills/list");
    let mcp_req = after_init.iter().find(|m| m["method"] == "mcpServerStatus/list").expect("mcpServerStatus/list");
    let limits_req = after_init.iter().find(|m| m["method"] == "account/rateLimits/read").expect("rateLimits");

    s.handle(json!({
        "id": models_req["id"],
        "result": {
            "data": [{
                "id": "gpt-5.4",
                "displayName": "GPT-5.4",
                "description": "Latest frontier model",
                "isDefault": true,
                "supportedReasoningEfforts": [
                    { "reasoningEffort": "medium" },
                    { "reasoningEffort": "high" }
                ]
            }]
        }
    }));
    s.handle(json!({
        "id": skills_req["id"],
        "result": {
            "data": [{
                "skills": [{
                    "name": "review",
                    "description": "Review changes",
                    "path": "/skills/review/SKILL.md",
                    "enabled": true
                }]
            }]
        }
    }));
    s.handle(json!({
        "id": mcp_req["id"],
        "result": { "data": [{ "name": "github", "authStatus": "oAuth" }] }
    }));
    s.handle(json!({
        "id": limits_req["id"],
        "result": {
            "rateLimits": {
                "primary": { "usedPercent": 25, "resetsAt": 9_999_999_999i64 },
                "secondary": { "usedPercent": 50, "resetsAt": 9_999_999_999i64 }
            }
        }
    }));

    let init = s.take_init().expect("init ready");
    assert_eq!(init.models[0].value, "default");
    assert_eq!(init.models[1].value, "gpt-5.4");
    assert!(init.commands.iter().any(|c| c.name == "review"));
    assert_eq!(s.mcp.len(), 1);
    assert_eq!(s.mcp[0].name, "github");
    let limits = s.take_limits().expect("rate limits");
    assert!((limits.five_hour.unwrap().used - 0.25).abs() < 1e-6);

    s.handle(json!({ "id": thread_start["id"], "result": { "thread": { "id": "thr-1" } } }));
    assert_eq!(s.session_id.as_deref(), Some("thr-1"));
    let flushed = drain(&rx);
    assert_eq!(flushed.len(), 1);
    assert_eq!(flushed[0]["method"], "turn/start");
    let inputs = flushed[0]["params"]["input"].as_array().unwrap();
    assert_eq!(inputs[0]["type"], "image");
    assert_eq!(inputs[0]["url"], "data:image/png;base64,AAAA");
    assert_eq!(inputs[1]["type"], "localImage");
    assert_eq!(inputs[1]["path"], img.to_string_lossy().as_ref());
    assert_eq!(inputs[2]["type"], "text");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn streaming_turn_approvals_questions_plan_and_recap() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.spawn_init();
    let _ = drain(&rx);
    s.state.thread_id = Some("thr-2".into());
    s.session_id = Some("thr-2".into());
    s.items.push(Item::User { text: "Fix main.rs".into(), images: Vec::new() });

    s.handle(json!({ "method": "turn/started", "params": { "turn": { "id": "turn-1" } } }));
    assert!(s.busy);
    assert!(s.can_steer());

    s.handle(json!({ "method": "item/started", "params": { "item": { "id": "r1", "type": "reasoning" } } }));
    s.handle(json!({
        "method": "item/reasoning/summaryTextDelta",
        "params": { "itemId": "r1", "delta": "Checking files..." }
    }));
    s.handle(json!({
        "method": "item/completed",
        "params": { "item": { "id": "r1", "type": "reasoning", "summary": ["Checking files..."] } }
    }));

    s.handle(json!({
        "method": "turn/plan/updated",
        "params": {
            "plan": [
                { "step": "Inspect main.rs", "status": "completed" },
                { "step": "Apply fix", "status": "inProgress" }
            ]
        }
    }));
    assert_eq!(s.todos().len(), 2);

    s.handle(json!({
        "id": 77,
        "method": "item/commandExecution/requestApproval",
        "params": {
            "itemId": "cmd-1",
            "command": "cargo test",
            "cwd": "/repo",
            "proposedExecpolicyAmendment": ["cargo", "test"]
        }
    }));
    assert!(s.waiting());
    let perm_ix = s.items.len() - 1;
    s.answer_permission(perm_ix, Answer::Project);
    let replies = drain(&rx);
    assert_eq!(replies[0]["id"], 77);
    assert_eq!(
        replies[0]["result"]["decision"]["acceptWithExecpolicyAmendment"]["execpolicy_amendment"],
        json!(["cargo", "test"])
    );

    let diff = "@@ -1,1 +1,1 @@\n-old\n+new\n";
    s.handle(json!({
        "method": "item/started",
        "params": {
            "item": {
                "id": "fc-1",
                "type": "fileChange",
                "changes": [{ "path": "src/main.rs", "kind": "update", "diff": diff }]
            }
        }
    }));
    s.handle(json!({
        "id": 78,
        "method": "item/fileChange/requestApproval",
        "params": { "itemId": "fc-1", "reason": "Edit main.rs" }
    }));
    let fc_ix = s.items.len() - 1;
    s.answer_permission(fc_ix, Answer::Once);
    assert_eq!(drain(&rx)[0]["result"]["decision"], "accept");

    s.handle(json!({
        "method": "item/completed",
        "params": {
            "item": {
                "id": "fc-1",
                "type": "fileChange",
                "status": "completed",
                "changes": [{ "path": "src/main.rs", "kind": "update", "diff": diff }]
            }
        }
    }));

    s.handle(json!({
        "id": 79,
        "method": "item/tool/requestUserInput",
        "params": {
            "questions": [{
                "id": "env_q",
                "header": "Target",
                "question": "Which target?",
                "options": [
                    { "label": "Debug", "description": "Fast" },
                    { "label": "Release", "description": "Optimized" }
                ]
            }]
        }
    }));
    let q_ix = s.items.len() - 1;
    let mut answers = serde_json::Map::new();
    answers.insert("Which target?".into(), json!("Release"));
    s.answer_permission(q_ix, Answer::Questions(answers));
    let q_reply = drain(&rx);
    assert_eq!(q_reply[0]["id"], 79);
    assert_eq!(q_reply[0]["result"]["answers"]["env_q"]["answers"], json!(["Release"]));

    s.handle(json!({
        "method": "thread/tokenUsage/updated",
        "params": { "tokenUsage": { "last": { "totalTokens": 12000 }, "modelContextWindow": 200000 } }
    }));
    assert_eq!(s.context.tokens, 12000);
    assert_eq!(s.context.window, Some(200000));

    s.handle(json!({ "method": "item/started", "params": { "item": { "id": "m1", "type": "agentMessage" } } }));
    s.handle(json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m1", "delta": "All " } }));
    s.handle(json!({ "method": "item/agentMessage/delta", "params": { "itemId": "m1", "delta": "fixed!" } }));
    s.handle(json!({
        "method": "item/completed",
        "params": { "item": { "id": "m1", "type": "agentMessage", "text": "All fixed!" } }
    }));
    s.handle(json!({ "method": "turn/completed", "params": { "turn": { "id": "turn-1", "status": "completed" } } }));
    assert!(!s.busy);
    assert!(s.items.iter().any(|i| matches!(i, Item::Assistant(t) if t == "All fixed!")));
    match s.items.last().unwrap() {
        Item::Result { is_error, tools, files, .. } => {
            assert!(!is_error);
            assert_eq!(*tools, 1);
            assert_eq!(files, &["src/main.rs"]);
        }
        _ => panic!("expected Result"),
    }
}

#[test]
fn steer_interrupt_and_rewind_protocol() {
    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.spawn_init();
    let _ = drain(&rx);
    s.state.thread_id = Some("thr-3".into());
    s.session_id = Some("thr-3".into());
    s.mode = Mode::Plan;
    s.set_effort("xhigh".into());

    s.send("Design feature".into(), Vec::new());
    let start = drain(&rx);
    assert_eq!(start[0]["method"], "turn/start");
    assert_eq!(start[0]["params"]["effort"], "xhigh");
    assert_eq!(start[0]["params"]["sandboxPolicy"]["type"], "readOnly");

    s.handle(json!({ "method": "turn/started", "params": { "turn": { "id": "turn-a" } } }));
    s.steer("Actually keep it small".into(), Vec::new());
    let steer = drain(&rx);
    assert_eq!(steer[0]["method"], "turn/steer");
    assert_eq!(steer[0]["params"]["expectedTurnId"], "turn-a");

    s.interrupt();
    let intr = drain(&rx);
    assert_eq!(intr[0]["method"], "turn/interrupt");
    assert_eq!(intr[0]["params"]["turnId"], "turn-a");

    s.handle(json!({ "method": "turn/completed", "params": { "turn": { "id": "turn-a", "status": "interrupted" } } }));
    assert!(matches!(s.items.last(), Some(Item::Result { is_error: true, .. })));
    assert_eq!(drain(&rx)[0]["method"], "account/rateLimits/read");
    let points = s.rewind_points();
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].uuid, "turn-a");
    assert_eq!(points[0].text, "Design feature");

    s.revert_to("turn-a");
    let rev = drain(&rx);
    assert_eq!(rev[0]["method"], "thread/revert");
    assert_eq!(rev[0]["params"]["beforeTurnId"], "turn-a");

    s.handle(json!({ "id": rev[0]["id"], "result": { "thread": { "id": "thr-3", "turns": [] } } }));
    assert!(s.items.is_empty());
    assert!(s.rewind_points().is_empty());
}

#[test]
fn fast_summary_review_diff_prediction_guardian_live_output_and_notices() {
    use crate::codex::app_server::ReviewTarget;

    let (mut s, rx) = codex_session(std::env::temp_dir());
    s.spawn_init();
    let _ = drain(&rx);
    s.state.thread_id = Some("thr-4".into());
    s.session_id = Some("thr-4".into());
    s.state.skills.insert("release".into(), PathBuf::from("/skills/release/SKILL.md"));
    s.set_fast(true);
    s.set_summary("detailed".into());

    s.send("Please run $release checks".into(), Vec::new());
    let start = drain(&rx);
    assert_eq!(start[0]["method"], "turn/start");
    assert_eq!(start[0]["params"]["serviceTier"], "fast");
    assert_eq!(start[0]["params"]["summary"], "detailed");
    let inputs = start[0]["params"]["input"].as_array().unwrap();
    assert!(inputs.iter().any(|i| i["type"] == "skill" && i["name"] == "release"));

    // Live command output and MCP progress while running
    s.handle(json!({ "method": "turn/started", "params": { "turn": { "id": "t-1" } } }));
    s.handle(json!({
        "method": "item/started",
        "params": { "item": { "id": "c-1", "type": "commandExecution", "command": "cargo test" } }
    }));
    s.handle(json!({
        "method": "item/commandExecution/outputDelta",
        "params": { "itemId": "c-1", "delta": "running 12 tests\n" }
    }));
    assert_eq!(s.live_output("c-1"), Some("running 12 tests\n"));

    s.handle(json!({
        "method": "item/started",
        "params": { "item": { "id": "m-1", "type": "mcpToolCall", "server": "github", "tool": "search" } }
    }));
    s.handle(json!({
        "method": "item/mcpToolCall/progress",
        "params": { "itemId": "m-1", "message": "Scanning 3 repos…" }
    }));
    assert_eq!(s.live_progress("m-1"), Some("Scanning 3 repos…"));

    // Turn diff
    s.handle(json!({
        "method": "turn/diff/updated",
        "params": {
            "threadId": "thr-4",
            "turnId": "t-1",
            "diff": "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1,2 @@\n-old\n+new\n+more\n"
        }
    }));
    let td = s.turn_diff.as_ref().expect("turn diff");
    assert_eq!((td.add, td.del), (2, 1));
    assert_eq!(td.files, vec!["src/lib.rs"]);

    // Guardian review started -> denied -> approved
    s.handle(json!({ "method": "item/autoApprovalReview/started", "params": {} }));
    assert!(s.guardian_reviewing);
    s.handle(json!({
        "method": "item/autoApprovalReview/completed",
        "params": {
            "reviewId": "rev-1",
            "action": { "type": "command", "command": "rm -rf dist" },
            "review": { "status": "denied", "riskLevel": "high", "rationale": "Destructive delete" },
            "event": { "id": "evt-1" }
        }
    }));
    assert!(!s.guardian_reviewing);
    let denial = s.guardian_denial.as_ref().expect("guardian denial");
    assert_eq!(denial.summary, "rm -rf dist");
    assert_eq!(denial.risk_level.as_deref(), Some("high"));
    assert!(s.approve_guardian_denied());
    let approved = drain(&rx);
    assert_eq!(approved[0]["method"], "thread/approveGuardianDeniedAction");
    assert_eq!(approved[0]["params"]["event"]["id"], "evt-1");

    // Auto-title, prediction, notices, skills/changed, MCP reload
    s.handle(
        json!({ "method": "thread/name/updated", "params": { "threadId": "thr-4", "threadName": "Release checks" } }),
    );
    assert_eq!(s.take_thread_title().as_deref(), Some("Release checks"));

    s.handle(json!({
        "method": "thread/prediction/updated",
        "params": { "result": { "type": "completed", "text": "Run cargo clippy next" } }
    }));
    assert_eq!(s.prediction.as_deref(), Some("Run cargo clippy next"));
    assert_eq!(s.take_prediction().as_deref(), Some("Run cargo clippy next"));

    s.handle(json!({
        "method": "model/rerouted",
        "params": { "fromModel": "gpt-5.4", "toModel": "gpt-5.4-mini", "reason": "highRiskCyberActivity" }
    }));
    s.handle(json!({ "method": "warning", "params": { "message": "Rate limit approaching" } }));
    s.handle(
        json!({ "method": "configWarning", "params": { "summary": "Unknown key", "details": "Check config.toml" } }),
    );
    s.handle(json!({ "method": "deprecationNotice", "params": { "summary": "Old flag deprecated" } }));
    let notices = s.take_notices();
    assert_eq!(notices.len(), 4);
    assert!(!notices[0].warning);
    assert!(notices[1].warning);

    s.handle(json!({ "method": "skills/changed", "params": {} }));
    assert_eq!(drain(&rx)[0]["method"], "skills/list");

    assert!(s.reload_mcp());
    let reload = drain(&rx);
    assert_eq!(reload[0]["method"], "config/mcpServer/reload");

    // Built-in review/start after turn completes
    s.handle(json!({ "method": "turn/completed", "params": { "turn": { "id": "t-1", "status": "completed" } } }));
    assert_eq!(drain(&rx)[0]["method"], "account/rateLimits/read");
    s.start_review(ReviewTarget::BaseBranch("main".into()));
    let rev_req = drain(&rx);
    assert_eq!(rev_req[0]["method"], "review/start");
    assert_eq!(rev_req[0]["params"]["target"]["type"], "baseBranch");
    assert_eq!(rev_req[0]["params"]["target"]["branch"], "main");
}

#[test]
#[ignore = "spawns the installed codex CLI (no LLM tokens used)"]
fn live_codex_app_server_lists_models() {
    let models = crate::codex::app_server::list_models().expect("codex app-server model/list");
    assert!(!models.is_empty(), "expected at least one Codex model");
    assert_eq!(models[0].value, "default");
}
