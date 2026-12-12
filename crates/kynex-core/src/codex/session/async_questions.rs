//! Nonblocking questions share one UI. Server requests get a JSON-RPC response,
//! while agent messages get a text reply independent of the composer's draft and queue.

use serde_json::{Map, Value, json};

use super::{Answer, CodexSession, Item, app_server};
use app_server::PendingRequest;

pub struct AsyncQuestions {
    pub id: String,
    /// Normalized for the shared question form.
    pub input: Value,
    request: Option<PendingRequest>,
    sending: Option<(u64, String)>,
}

impl AsyncQuestions {
    pub fn sending(&self) -> bool {
        self.sending.is_some()
    }

    fn reply(&self, answers: &Map<String, Value>) -> Option<String> {
        let mut parts = Vec::new();
        for question in self.input["questions"].as_array()? {
            let title = question["question"].as_str()?;
            let answer = answers.get(title)?.as_str()?.trim();
            if answer.is_empty() {
                return None;
            }
            parts.push(format!("> {}\n\n{answer}", title.replace('\n', "\n> ")));
        }
        Some(parts.join("\n\n"))
    }
}

impl CodexSession {
    pub(super) fn receive_questions(&mut self, id: &str, item: &Value) {
        if item["delivery"] != "async" || id.is_empty() || self.async_questions.iter().any(|q| q.id == id) {
            return;
        }
        let (input, _) = app_server::build_ask_user_input(item);
        if input["questions"].as_array().is_some_and(|qs| !qs.is_empty()) {
            self.async_questions.push_back(AsyncQuestions { id: id.to_string(), input, request: None, sending: None });
        }
    }

    pub(super) fn queue_question_request(&mut self, id: String, input: Value, request: PendingRequest) {
        self.async_questions.push_back(AsyncQuestions { id, input, request: Some(request), sending: None });
    }

    pub(super) fn resolve_question_request(&mut self, rpc_id: &Value) {
        self.async_questions.retain(|q| q.request.as_ref().is_none_or(|req| req.rpc_id != *rpc_id));
    }

    pub fn pending_questions(&self) -> Option<(&AsyncQuestions, usize)> {
        self.async_questions.front().map(|q| (q, self.async_questions.len() - 1))
    }

    pub fn dismiss_questions(&mut self, id: &str) {
        if let Some(q) = self.async_questions.pop_front_if(|q| q.id == id && !q.sending())
            && let Some(req) = q.request
        {
            self.write_line(&app_server::rpc_response(&req.rpc_id, json!({ "answers": {} })));
        }
    }

    pub fn answer_questions(&mut self, id: &str, answers: &Map<String, Value>) -> bool {
        let Some(q) = self.async_questions.front().filter(|q| q.id == id && !q.sending()) else { return false };
        if let Some(req) = &q.request {
            let result = app_server::approval_response(req, &Answer::Questions(answers.clone()));
            self.write_line(&app_server::rpc_response(&req.rpc_id, result));
            self.async_questions.pop_front();
            return true;
        }
        let Some(text) = q.reply(answers) else { return false };
        let Some(thread) = self.state.thread_id.clone() else { return false };
        // Don't interpret question text as image paths or skill mentions, or flush shell output.
        let inputs = vec![json!({ "type": "text", "text": text, "text_elements": [] })];
        let rpc_id = if self.busy {
            let Some(turn) = self.state.active_turn_id.clone() else { return false };
            self.begin_steer(&thread, &turn, inputs)
        } else {
            self.begin_turn(&thread, inputs)
        };
        self.async_questions.front_mut().unwrap().sending = Some((rpc_id, text));
        true
    }

    // A turn can finish between clicking and turn/steer reaching the server.
    // Keep the form and its answers for retry until the server accepts the reply.
    pub(super) fn finish_question_reply(&mut self, id: u64, accepted: bool) {
        let Some(q) = self.async_questions.front_mut() else { return };
        if let Some((_, text)) = q.sending.take_if(|(rpc_id, _)| *rpc_id == id)
            && accepted
        {
            self.items.push(Item::User { text, images: Vec::new() });
            self.async_questions.pop_front();
        }
    }
}
