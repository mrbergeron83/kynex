//! Child history is fetched only on inspection, in pages, without resuming
//! the thread. Keep a small live tail until the user opens it.

use serde_json::{Value, json};

use super::Subagents;
use crate::codex::app_server::OutgoingKind;
use crate::codex::session::CodexSession;

const PAGE: usize = 50;
const MAX_TEXT: usize = 32 * 1024;

pub struct Entry {
    pub id: String,
    pub label: &'static str,
    pub text: String,
    pub output: String,
    pub failed: bool,
}

fn bounded(text: &str) -> String {
    if text.len() > MAX_TEXT { format!("{}…", &text[..text.floor_char_boundary(MAX_TEXT)]) } else { text.into() }
}

impl Entry {
    fn from_item(item: &Value) -> Option<Self> {
        let id = item["id"].as_str()?.to_owned();
        let mut output = String::new();
        let field = |name: &str| bounded(item[name].as_str().unwrap_or(""));
        let (label, text) = match item["type"].as_str()? {
            "agentMessage" => ("Reply", field("text")),
            "plan" => ("Plan", field("text")),
            "userMessage" => (
                "Task",
                item["content"]
                    .as_array()?
                    .iter()
                    .filter_map(|p| match p["type"].as_str()? {
                        "text" => p["text"].as_str().map(bounded),
                        "image" | "localImage" => Some("[Image]".into()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "commandExecution" => {
                output = field("aggregatedOutput");
                ("Command", field("command"))
            }
            "fileChange" => (
                "Files",
                item["changes"].as_array()?.iter().filter_map(|c| c["path"].as_str()).collect::<Vec<_>>().join("\n"),
            ),
            "webSearch" => ("Search", field("query")),
            "imageView" => ("Image", field("path")),
            "imageGeneration" => ("Image", field("savedPath")),
            "mcpToolCall" | "dynamicToolCall" | "collabAgentToolCall" => ("Tool", field("tool")),
            "exitedReviewMode" => ("Review", field("review")),
            _ => return None,
        };
        if text.is_empty() && output.is_empty() {
            return None;
        }
        let failed = matches!(item["status"].as_str(), Some("failed" | "declined"))
            || item["exitCode"].as_i64().is_some_and(|code| code != 0);
        Some(Self { id, label, text, output, failed })
    }
}

#[derive(Default)]
pub struct Transcript {
    pub entries: Vec<Entry>,
    loading: Option<u64>,
    loaded: bool,
    cursor: Option<String>,
    pub error: Option<String>,
}

impl Transcript {
    pub fn loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn has_older(&self) -> bool {
        self.cursor.is_some()
    }

    fn insert(&mut self, entry: Entry) {
        if !self.loaded && self.entries.len() >= PAGE {
            self.entries.remove(0);
        }
        self.entries.push(entry);
    }

    pub(super) fn item(&mut self, item: &Value) {
        let Some(mut entry) = Entry::from_item(item) else { return };
        if let Some(existing) = self.entries.iter_mut().rev().find(|e| e.id == entry.id) {
            if entry.output.is_empty() {
                entry.output = std::mem::take(&mut existing.output);
            }
            *existing = entry;
        } else {
            self.insert(entry);
        }
    }

    pub(super) fn delta(&mut self, method: &str, params: &Value) {
        let (Some(id), Some(delta)) = (params["itemId"].as_str(), params["delta"].as_str()) else { return };
        let output = method == "item/commandExecution/outputDelta";
        if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.id == id) {
            let text = if output { &mut entry.output } else { &mut entry.text };
            if text.len() < MAX_TEXT {
                text.push_str(&delta[..delta.floor_char_boundary((MAX_TEXT - text.len()).min(delta.len()))]);
            }
        } else if !output {
            self.insert(Entry {
                id: id.into(),
                label: if method == "item/plan/delta" { "Plan" } else { "Reply" },
                text: bounded(delta),
                output: String::new(),
                failed: false,
            });
        }
    }
}

impl CodexSession {
    /// Fetch the latest page on first open, or another page on explicit request.
    pub fn inspect_subagent(&mut self, thread: &str, older: bool) {
        let Some(agent) = self.subagents.agents.iter_mut().find(|a| a.id == thread) else { return };
        let log = &mut agent.transcript;
        if log.loading() || (log.loaded && (!older || !log.has_older())) {
            return;
        }
        let id = self.state.alloc_id(OutgoingKind::SubagentItems(thread.into()));
        log.loading = Some(id);
        log.error = None;
        let request = json!({ "id": id, "method": "thread/items/list", "params": {
            "threadId": thread, "sortDirection": "desc", "limit": PAGE, "cursor": log.cursor
        } });
        self.write_line(&request);
    }
}

impl Subagents {
    pub(in crate::codex::session) fn history(&mut self, thread: &str, id: u64, response: &Value) {
        let Some(agent) = self.agents.iter_mut().find(|a| a.id == thread && a.transcript.loading == Some(id)) else {
            return;
        };
        let log = &mut agent.transcript;
        log.loading = None;
        self.changed = true;
        let result = &response["result"];
        let Some(data) = result["data"].as_array() else {
            log.error = Some(response["error"]["message"].as_str().unwrap_or("History unavailable").into());
            return;
        };
        log.loaded = true;
        log.cursor = result["nextCursor"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        // A live start/delta/completion can race the history response. Use
        // shared item IDs as anchors to fill gaps without replacing newer text.
        let mut at = 0;
        for entry in data.iter().rev().filter_map(|row| Entry::from_item(&row["item"])) {
            if let Some(index) = log.entries.iter().position(|live| live.id == entry.id) {
                let live = &mut log.entries[index];
                if live.output.is_empty() {
                    live.output = entry.output;
                }
                live.failed |= entry.failed;
                at = index + 1;
            } else {
                log.entries.insert(at, entry);
                at += 1;
            }
        }
    }
}
