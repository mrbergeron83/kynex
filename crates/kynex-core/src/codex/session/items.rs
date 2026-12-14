//! Translates Codex App-Server v2 `ThreadItem` objects (live streaming and historical
//! turns returned by `thread/resume`, `thread/fork`, and `thread/revert`) into [`Item`].

use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::CodexSession;
use crate::claude::session::{Item, Preview, Thought, Timing, previews_in};
use crate::codex::app_server;

impl CodexSession {
    pub(super) fn hydrate_turns(&mut self, turns: &[Value]) {
        let pending_tail: Vec<Item> = std::mem::take(&mut self.items);
        for turn in turns {
            let turn_id = turn["id"].as_str().unwrap_or("");
            let mut tools = 0usize;
            let mut files = Vec::new();
            for item in turn["items"].as_array().into_iter().flatten() {
                if item["type"].as_str() == Some("fileChange") {
                    let (_, _, edited) =
                        app_server::format_file_changes(item["changes"].as_array().map_or(&[], Vec::as_slice));
                    for f in edited {
                        if !files.contains(&f) {
                            files.push(f);
                        }
                    }
                }
                if matches!(
                    item["type"].as_str(),
                    Some(
                        "commandExecution"
                            | "fileChange"
                            | "mcpToolCall"
                            | "webSearch"
                            | "imageView"
                            | "imageGeneration"
                            | "collabAgentToolCall"
                    )
                ) {
                    tools += 1;
                }
                self.replay_item(turn_id, item);
            }
            if turn["status"].as_str() == Some("completed") || turn["status"].as_str() == Some("failed") {
                self.items.push(Item::Result {
                    cost: 0.0,
                    duration_ms: turn["durationMs"].as_u64().unwrap_or(0),
                    is_error: turn["status"].as_str() == Some("failed"),
                    tools,
                    files,
                });
            }
        }
        self.items.extend(pending_tail);
        self.revision += 1;
    }

    pub(super) fn replay_item(&mut self, turn_id: &str, item: &Value) {
        match item["type"].as_str().unwrap_or("") {
            "userMessage" => {
                let mut texts = Vec::new();
                let mut images = Vec::new();
                for part in item["content"].as_array().into_iter().flatten() {
                    match part["type"].as_str() {
                        Some("text") => {
                            if let Some(t) = part["text"].as_str()
                                && !self.replay_shell(t)
                            {
                                texts.push(t.to_string());
                            }
                        }
                        Some("image") => {
                            if let Some(url) = part["url"].as_str()
                                && let Some(p) = app_server::preview_from_data_url(url)
                            {
                                images.push(p);
                            }
                        }
                        Some("localImage") => {
                            if let Some(path) = part["path"].as_str()
                                && let Some(p) = app_server::load_image_preview(Path::new(path))
                            {
                                images.push(p);
                            }
                        }
                        _ => {}
                    }
                }
                let text = texts.join("\n");
                if !text.is_empty() || !images.is_empty() {
                    if !turn_id.is_empty() {
                        self.state.turn_points.push((turn_id.to_string(), text.clone()));
                    }
                    self.items.push(Item::User { text, images });
                }
            }
            "agentMessage" | "plan" => {
                if let Some(text) = item["text"].as_str().filter(|t| !t.is_empty()) {
                    self.items.push(Item::Assistant(text.to_string()));
                }
            }
            "reasoning" => {
                let text = reasoning_text(item);
                if !text.is_empty() {
                    self.items.push(Item::Thinking(Thought::logged(&text)));
                }
            }
            _ => self.finish_item(item, false),
        }
    }

    pub(super) fn start_item(&mut self, item: &Value) {
        let id = item["id"].as_str().unwrap_or("").to_string();
        let timing = Timing { started: Some(Instant::now()), took: None };
        let ix = self.items.len();
        match item["type"].as_str().unwrap_or("") {
            "agentMessage" | "plan" => {
                let text = item["text"].as_str().unwrap_or("").to_string();
                self.items.push(Item::Assistant(text));
                self.in_block = true;
            }
            "reasoning" => {
                let mut t = Thought::live();
                let initial = reasoning_text(item);
                if !initial.is_empty() {
                    t.text = initial;
                }
                self.items.push(Item::Thinking(t));
                self.in_block = true;
            }
            "commandExecution" => {
                let cmd = item["command"].as_str().unwrap_or("").to_string();
                let cwd = item["cwd"].as_str().unwrap_or("");
                let input = serde_json::to_string_pretty(&json!({ "command": cmd, "cwd": cwd })).unwrap_or_default();
                self.items.push(Item::ToolUse { id: id.clone(), name: "Bash".into(), summary: cmd, input, timing });
            }
            "fileChange" => {
                let changes = item["changes"].as_array().map_or(&[][..], Vec::as_slice);
                let (summary, input_v, _) = app_server::format_file_changes(changes);
                self.state.live_file_changes.insert(id.clone(), input_v.clone());
                let input = serde_json::to_string_pretty(&input_v).unwrap_or_default();
                self.items.push(Item::ToolUse { id: id.clone(), name: "Patch".into(), summary, input, timing });
            }
            "mcpToolCall" => {
                self.state.live_mcp_progress.remove(&id);
                let server = item["server"].as_str().unwrap_or("mcp");
                let tool = item["tool"].as_str().unwrap_or("call");
                let name = format!("mcp__{server}__{tool}");
                if crate::claude::mcp::is_browser(tool) {
                    self.browser = true;
                }
                let args = &item["arguments"];
                let summary =
                    crate::claude::mcp::describe(&name, args).map_or_else(|| tool.to_string(), |(_, target)| target);
                let input = serde_json::to_string_pretty(args).unwrap_or_default();
                self.items.push(Item::ToolUse { id: id.clone(), name, summary, input, timing });
            }
            "webSearch" => {
                let query = item["query"].as_str().unwrap_or("").to_string();
                let input = serde_json::to_string_pretty(&json!({ "query": query })).unwrap_or_default();
                self.items.push(Item::ToolUse {
                    id: id.clone(),
                    name: "WebSearch".into(),
                    summary: query,
                    input,
                    timing,
                });
            }
            "imageView" => {
                let path = item["path"].as_str().unwrap_or("").to_string();
                let input = serde_json::to_string_pretty(&json!({ "file_path": path })).unwrap_or_default();
                self.items.push(Item::ToolUse { id: id.clone(), name: "Read".into(), summary: path, input, timing });
            }
            "imageGeneration" => {
                let prompt = item["revisedPrompt"].as_str().unwrap_or("Generating image").to_string();
                let input = serde_json::to_string_pretty(&json!({ "prompt": prompt })).unwrap_or_default();
                self.items.push(Item::ToolUse {
                    id: id.clone(),
                    name: "ImageGen".into(),
                    summary: prompt,
                    input,
                    timing,
                });
            }
            "collabAgentToolCall" => {
                let prompt = item["prompt"].as_str().unwrap_or("Subagent").to_string();
                let input = serde_json::to_string_pretty(&json!({ "description": prompt })).unwrap_or_default();
                self.items.push(Item::ToolUse { id: id.clone(), name: "Agent".into(), summary: prompt, input, timing });
            }
            _ => return,
        }
        if !id.is_empty() {
            self.state.live_items.insert(id, ix);
        }
    }

    pub(super) fn finish_item(&mut self, item: &Value, live: bool) {
        let id = item["id"].as_str().unwrap_or("").to_string();
        let existing_ix = self.state.live_items.remove(&id);
        let timing = Timing::default();
        match item["type"].as_str().unwrap_or("") {
            "agentMessage" | "plan" => {
                if live && item["type"] == "agentMessage" {
                    self.receive_questions(&id, item);
                }
                let text = item["text"].as_str().unwrap_or("");
                if let Some(ix) = existing_ix
                    && let Some(Item::Assistant(cur)) = self.items.get_mut(ix)
                {
                    if !text.is_empty() && cur != text {
                        *cur = text.to_string();
                        self.revision += 1;
                    }
                } else if !text.is_empty() {
                    self.items.push(Item::Assistant(text.to_string()));
                }
            }
            "reasoning" => {
                let text = reasoning_text(item);
                if let Some(ix) = existing_ix
                    && let Some(Item::Thinking(t)) = self.items.get_mut(ix)
                {
                    t.finish(&text);
                } else if !text.is_empty() {
                    self.items.push(Item::Thinking(Thought::logged(&text)));
                }
            }
            "commandExecution" => {
                let cmd = item["command"].as_str().unwrap_or("").to_string();
                let cwd = item["cwd"].as_str().unwrap_or("");
                let input = serde_json::to_string_pretty(&json!({ "command": cmd, "cwd": cwd })).unwrap_or_default();
                if existing_ix.is_none() {
                    self.items.push(Item::ToolUse { id: id.clone(), name: "Bash".into(), summary: cmd, input, timing });
                } else {
                    self.finish_call(&id);
                }
                let streamed = self.state.live_cmd_output.remove(&id);
                let content = item["aggregatedOutput"].as_str().map(str::to_string).or(streamed).unwrap_or_default();
                let status = item["status"].as_str().unwrap_or("");
                let exit_code = item["exitCode"].as_i64();
                let is_error = status == "failed" || status == "declined" || exit_code.is_some_and(|c| c != 0);
                self.items.push(Item::ToolResult { id, content, images: Vec::new(), is_error });
            }
            "fileChange" => {
                let changes = item["changes"].as_array().map_or(&[][..], Vec::as_slice);
                let (summary, input_v, files) = app_server::format_file_changes(changes);
                let input = serde_json::to_string_pretty(&input_v).unwrap_or_default();
                if let Some(ix) = existing_ix
                    && let Some(Item::ToolUse { summary: s, input: i, timing: t, .. }) = self.items.get_mut(ix)
                {
                    *s = summary;
                    *i = input;
                    t.finish();
                    self.revision += 1;
                } else {
                    self.items.push(Item::ToolUse { id: id.clone(), name: "Patch".into(), summary, input, timing });
                }
                self.state.live_file_changes.remove(&id);
                let status = item["status"].as_str().unwrap_or("completed");
                let is_error = status == "failed" || status == "declined";
                let content =
                    if is_error { format!("File changes {status}") } else { format!("Updated {}", files.join(", ")) };
                self.items.push(Item::ToolResult { id, content, images: Vec::new(), is_error });
            }
            "mcpToolCall" => {
                self.state.live_mcp_progress.remove(&id);
                let server = item["server"].as_str().unwrap_or("mcp");
                let tool = item["tool"].as_str().unwrap_or("call");
                let name = format!("mcp__{server}__{tool}");
                let args = &item["arguments"];
                if existing_ix.is_none() {
                    let summary = crate::claude::mcp::describe(&name, args)
                        .map_or_else(|| tool.to_string(), |(_, target)| target);
                    let input = serde_json::to_string_pretty(args).unwrap_or_default();
                    self.items.push(Item::ToolUse { id: id.clone(), name, summary, input, timing });
                } else {
                    self.finish_call(&id);
                }
                let is_error = item["status"].as_str() == Some("failed") || !item["error"].is_null();
                let mut images = Vec::new();
                let content = if !item["error"].is_null() {
                    item["error"]["message"].as_str().unwrap_or("MCP tool failed").to_string()
                } else if let Some(blocks) = item["result"]["content"].as_array() {
                    images = previews_in(&item["result"]["content"]);
                    blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")
                } else {
                    String::new()
                };
                self.items.push(Item::ToolResult { id, content, images, is_error });
            }
            "webSearch" => {
                let query = item["query"].as_str().unwrap_or("").to_string();
                if existing_ix.is_none() {
                    let input = serde_json::to_string_pretty(&json!({ "query": query })).unwrap_or_default();
                    self.items.push(Item::ToolUse {
                        id: id.clone(),
                        name: "WebSearch".into(),
                        summary: query,
                        input,
                        timing,
                    });
                } else {
                    self.finish_call(&id);
                }
                self.items.push(Item::ToolResult { id, content: String::new(), images: Vec::new(), is_error: false });
            }
            "imageView" => {
                let path_str = item["path"].as_str().unwrap_or("").to_string();
                if existing_ix.is_none() {
                    let input = serde_json::to_string_pretty(&json!({ "file_path": path_str })).unwrap_or_default();
                    self.items.push(Item::ToolUse {
                        id: id.clone(),
                        name: "Read".into(),
                        summary: path_str.clone(),
                        input,
                        timing,
                    });
                } else {
                    self.finish_call(&id);
                }
                let resolved = crate::links::resolve(&self.cwd, &path_str);
                let images: Vec<Preview> = app_server::load_image_preview(&resolved).into_iter().collect();
                self.items.push(Item::ToolResult { id, content: path_str, images, is_error: false });
            }
            "imageGeneration" => {
                let prompt = item["revisedPrompt"].as_str().unwrap_or("Generated image").to_string();
                let saved = item["savedPath"].as_str().unwrap_or("").to_string();
                if existing_ix.is_none() {
                    let input = serde_json::to_string_pretty(&json!({ "prompt": prompt, "file_path": saved }))
                        .unwrap_or_default();
                    self.items.push(Item::ToolUse {
                        id: id.clone(),
                        name: "ImageGen".into(),
                        summary: prompt.clone(),
                        input,
                        timing,
                    });
                } else {
                    self.finish_call(&id);
                }
                let is_error = item["status"].as_str() == Some("failed") || !item["failure"].is_null();
                let images: Vec<Preview> = (!saved.is_empty())
                    .then(|| app_server::load_image_preview(&crate::links::resolve(&self.cwd, &saved)))
                    .flatten()
                    .into_iter()
                    .collect();
                let content = if is_error {
                    item["failure"]["message"].as_str().unwrap_or("Image generation failed").to_string()
                } else {
                    saved
                };
                self.items.push(Item::ToolResult { id, content, images, is_error });
            }
            "collabAgentToolCall" => {
                let prompt = item["prompt"].as_str().unwrap_or("Subagent").to_string();
                let input = serde_json::to_string_pretty(&json!({ "description": prompt })).unwrap_or_default();
                if existing_ix.is_none() {
                    self.items.push(Item::ToolUse {
                        id: id.clone(),
                        name: "Agent".into(),
                        summary: prompt,
                        input,
                        timing,
                    });
                } else {
                    self.finish_call(&id);
                }
                let status = item["status"].as_str().unwrap_or("completed");
                self.items.push(Item::ToolResult {
                    id,
                    content: status.to_string(),
                    images: Vec::new(),
                    is_error: status == "failed",
                });
            }
            "exitedReviewMode" => {
                if let Some(review) = item["review"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let already_shown =
                        matches!(self.items.last(), Some(Item::Assistant(last)) if last.trim() == review);
                    if !already_shown {
                        self.items.push(Item::Assistant(review.to_string()));
                    }
                }
            }
            _ if live => {}
            _ => {}
        }
    }
}

fn reasoning_text(item: &Value) -> String {
    let summary: Vec<&str> = item["summary"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !summary.is_empty() {
        return summary.join("\n\n");
    }
    let content: Vec<&str> = item["content"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    content.join("\n\n")
}
