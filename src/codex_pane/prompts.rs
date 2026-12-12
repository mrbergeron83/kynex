//! Bridges pending Codex approval/question requests into [`PromptView`] (`agent: "Codex"`).

use gpui::{Context, Entity, Focusable, Subscription, Window, prelude::*};
use kynex_core::claude::session::{Answer, Item, Kind, PermState};

use super::CodexPane;
use crate::prompt::{PromptAnswer, PromptView, Request};

pub(super) struct ActivePrompt {
    pub id: String,
    pub view: Entity<PromptView>,
    _sub: Subscription,
}

impl CodexPane {
    fn answer_prompt(
        &mut self,
        id: String,
        answer: Answer,
        comment: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.session.items.iter().position(
            |i| matches!(i, Item::Permission { request_id, state: PermState::Pending, .. } if request_id == &id),
        ) {
            self.session.answer_permission_with(ix, answer, comment);
        }
        self.prompt = None;
        self.sync(cx);
        self.sync_prompt(window, cx);
        if self.prompt.is_none() {
            self.composer.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn sync_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut pending = self.session.items.iter().filter_map(request_for);
        let first = pending.next();
        let queued = pending.count();
        let Some(req) = first else {
            self.prompt = None;
            return;
        };
        let same = self.prompt.as_ref().is_some_and(|p| p.id == req.id);
        if !same {
            let id = req.id.clone();
            let take_focus = self.focus.contains_focused(window, cx);
            let view = cx.new(|cx| PromptView::new(req, take_focus, window, cx));
            let sub = cx.subscribe_in(&view, window, {
                let id = id.clone();
                move |this, _, PromptAnswer(answer, comment), window, cx| {
                    this.answer_prompt(id.clone(), answer.clone(), comment, window, cx)
                }
            });
            self.prompt = Some(ActivePrompt { id, view, _sub: sub });
        }
        if let Some(p) = &self.prompt {
            p.view.update(cx, |v, _| v.queued = queued);
        }
    }
}

fn request_for(item: &Item) -> Option<Request> {
    match item {
        Item::Permission { request_id, tool, input, suggestions, description, why, state: PermState::Pending } => {
            Some(Request {
                id: request_id.clone(),
                agent: "Codex",
                tool: tool.clone(),
                input: input.clone(),
                suggestions: suggestions.clone(),
                description: description.clone(),
                why: why.clone(),
                auto_denied_rules: Vec::new(),
                kind: Kind::Code,
            })
        }
        _ => None,
    }
}
