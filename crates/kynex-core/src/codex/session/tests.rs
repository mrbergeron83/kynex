//! End-to-end JSON-RPC 2.0 tests for [`CodexSession`].

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use serde_json::{Value, json};

use super::CodexSession;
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
#[ignore = "spawns the installed codex CLI (no LLM tokens used)"]
fn live_codex_app_server_lists_models() {
    let models = crate::codex::app_server::list_models().expect("codex app-server model/list");
    assert!(!models.is_empty(), "expected at least one Codex model");
    assert_eq!(models[0].value, "default");
}
