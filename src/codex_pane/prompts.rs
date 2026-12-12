//! Bridges pending Codex approval/question requests into [`PromptView`] (`agent: "Codex"`).

use gpui::{Context, Entity, Focusable, Subscription, Window, div, prelude::*};
use kynex_core::claude::session::{Answer, Item, Kind, PermState};
use kynex_core::toasts::Toast;

use super::CodexPane;
use crate::prompt::{PromptAnswer, PromptView, Request};
use crate::theme::theme;
use crate::ui::{Icon, Tooltip, icon_button};

pub(super) struct ActivePrompt {
    pub id: String,
    pub view: Entity<PromptView>,
    _sub: Subscription,
}

impl CodexPane {
    /// Keep the composer usable and never take focus from a draft. A blocking
    /// request temporarily hides this card without destroying its form state.
    pub(super) fn render_async_questions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let Some((questions, queued)) = self.session.pending_questions() else {
            self.async_prompt = None;
            return None;
        };
        if self.prompt.is_some() {
            return None;
        }
        let id = questions.id.clone();
        if self.async_prompt.as_ref().is_none_or(|p| p.id != id) {
            let req = Request {
                id: id.clone(),
                agent: "Codex",
                tool: "AskUserQuestion".into(),
                input: questions.input.clone(),
                suggestions: serde_json::Value::Null,
                description: String::new(),
                why: String::new(),
                auto_denied_rules: Vec::new(),
                kind: Kind::Code,
            };
            let view = cx.new(|cx| PromptView::new(req, false, window, cx));
            let sub = cx.subscribe_in(&view, window, {
                let id = id.clone();
                move |this, _, PromptAnswer(answer, _), window, cx| {
                    this.answer_async_questions(&id, answer, window, cx);
                }
            });
            self.async_prompt = Some(ActivePrompt { id: id.clone(), view, _sub: sub });
        }
        let view = self.async_prompt.as_ref()?.view.clone();
        view.update(cx, |v, _| v.queued = queued);
        let t = theme(cx);
        let card = div().relative().rounded_lg().border_1().border_color(t.border).bg(t.panel).px_3().py_2();
        if questions.sending() {
            return Some(card.text_sm().text_color(t.text_muted).child("Sending answer…"));
        }
        Some(
            card.child(view).child(
                div().absolute().right_2().top_2().child(
                    icon_button("dismiss-codex-question", Icon::Close, cx)
                        .tooltip(Tooltip::text("Dismiss without answering"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.answer_async_questions(&id, &Answer::Deny(String::new()), window, cx);
                        })),
                ),
            ),
        )
    }

    fn answer_async_questions(&mut self, id: &str, answer: &Answer, window: &mut Window, cx: &mut Context<Self>) {
        let Some((q, _)) = self.session.pending_questions() else { return };
        if q.id != id || q.sending() || self.session.waiting() {
            return;
        }
        match answer {
            Answer::Questions(answers) => {
                if !self.session.busy {
                    self.session.use_model(self.active_model());
                }
                if !self.session.answer_questions(id, answers) {
                    self.toast(Toast::warning("Couldn't send this answer yet. Please try again."), cx);
                    return;
                }
                self.follow_tail(cx);
                self.sync(cx);
            }
            Answer::Deny(_) => self.session.dismiss_questions(id),
            _ => return,
        }
        if self.async_prompt.as_ref().is_some_and(|p| p.view.read(cx).focus_handle(cx).contains_focused(window, cx)) {
            self.composer.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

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
