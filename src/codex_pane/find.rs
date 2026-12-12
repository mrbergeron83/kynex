//! `Ctrl+F` find bar inside [`CodexPane`]'s transcript.

use std::rc::Rc;

use gpui::{AnyElement, Context, Entity, Focusable, Window, div, prelude::*};
use kynex_core::claude::find::{self, Hit};
use kynex_core::claude::transcript::{Row, row_of};

use super::CodexPane;
use crate::app::keys::Interrupt;
use crate::chat_ui::keys::FindInTranscript;
use crate::theme::theme;
use crate::ui::input::{self, TextInput};
use crate::ui::motion::{self, fade_in};
use crate::ui::{Icon, Tooltip, find_marks, icon, icon_button, px};

pub(crate) struct FindBar {
    input: Entity<TextInput>,
    query: String,
    revision: (usize, u64),
    hits: Rc<Vec<Hit>>,
    current: usize,
}

impl CodexPane {
    pub(super) fn open_find(&mut self, _: &FindInTranscript, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.items.is_empty() {
            return cx.propagate();
        }
        let input = match &self.find {
            Some(f) => f.input.clone(),
            None => {
                let input = cx.new(|cx| TextInput::new(cx).placeholder("Find in conversation"));
                self.find = Some(FindBar {
                    input: input.clone(),
                    query: String::new(),
                    revision: (0, 0),
                    hits: Rc::default(),
                    current: 0,
                });
                input
            }
        };
        input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        find_marks::clear(cx);
        self.composer.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn refresh_find(&mut self, cx: &mut Context<Self>) {
        let (count, revision) = (self.session.items.len(), self.session.revision());
        let top = self.thread.as_ref().map(|th| {
            let row = th.list.logical_scroll_top().item_ix;
            th.rows.get(row).map_or(0, Row::first_item)
        });
        let Some(bar) = &mut self.find else { return };
        let query = bar.input.read(cx).text().to_string();
        let new_query = bar.query != query;
        if !new_query && bar.revision == (count, revision) {
            return;
        }
        let hits = Rc::new(find::find(&self.session.items, &query));
        let bar = self.find.as_mut().unwrap();
        bar.hits = hits;
        bar.revision = (count, revision);
        bar.query = query;
        if new_query {
            let from = top.unwrap_or(0);
            bar.current = bar.hits.iter().position(|h| h.item >= from).unwrap_or(0);
            if let Some(&hit) = bar.hits.get(bar.current) {
                self.reveal_hit(hit, cx);
            }
        } else {
            bar.current = bar.current.min(bar.hits.len().saturating_sub(1));
        }
    }

    fn find_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.find else { return };
        let n = bar.hits.len() as isize;
        if n == 0 {
            return;
        }
        bar.current = (bar.current as isize + by).rem_euclid(n) as usize;
        let hit = bar.hits[bar.current];
        self.reveal_hit(hit, cx);
        cx.notify();
    }

    fn reveal_hit(&mut self, hit: Hit, cx: &mut Context<Self>) {
        let Some(th) = self.thread.as_ref() else { return };
        let Some(row) = row_of(&th.rows, hit.item) else { return };
        match &th.rows[row] {
            Row::Tools(run) => {
                self.open_runs.insert(run.first());
                if let Some(call) = run.calls.iter().find(|c| c.result == Some(hit.item) || c.ix == hit.item) {
                    self.expanded.insert(call.ix);
                }
            }
            Row::Item(_) => {
                self.expanded.insert(hit.item);
            }
        }
        self.remeasure_row(row);
        self.jump_to_item(hit.item, cx);
    }

    pub(super) fn render_find(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.find.as_ref()?;
        self.refresh_find(cx);
        let t = theme(cx).clone();
        let key = self.key();
        let bar = self.find.as_ref()?;
        let (n, current) = (bar.hits.len(), bar.current);
        let current_hit = bar.hits.get(current).map(|h| (h.item, h.nth));
        let colors = (t.warning.opacity(0.25), t.warning.opacity(0.6));
        if !bar.query.trim().is_empty() {
            find_marks::set(key, &bar.query, current_hit, colors, cx);
        } else {
            find_marks::clear(cx);
        }
        let count = match (n, bar.query.trim().is_empty()) {
            (_, true) => String::new(),
            (0, false) => "No results".into(),
            _ => format!("{} of {n}", current + 1),
        };
        let input = bar.input.clone();
        let el = div()
            .absolute()
            .top_3()
            .right_3()
            .flex()
            .items_center()
            .gap_1()
            .h(px(30.))
            .pl_2()
            .pr_1()
            .rounded_lg()
            .border_1()
            .border_color(t.border)
            .bg(t.elevated)
            .shadow_lg()
            .occlude()
            .capture_action(cx.listener(|this, _: &input::Enter, _, cx| {
                this.find_step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Newline, _, cx| {
                this.find_step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Interrupt, window, cx| {
                this.close_find(window, cx);
                cx.stop_propagation();
            }))
            .child(icon(Icon::Search, t.text_muted).size_3p5().flex_none())
            .child(div().w(px(220.)).text_sm().child(input))
            .child(
                div()
                    .flex_none()
                    .min_w(px(64.))
                    .text_xs()
                    .text_color(if n == 0 { t.text_placeholder } else { t.text_muted })
                    .child(count),
            )
            .child(
                icon_button("codex-find-prev", Icon::ArrowUp, cx)
                    .tooltip(Tooltip::with_meta("Previous match", "Shift+Enter"))
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(-1, cx))),
            )
            .child(
                icon_button("codex-find-next", Icon::ArrowDown, cx)
                    .tooltip(Tooltip::with_meta("Next match", "Enter"))
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(1, cx))),
            )
            .child(
                icon_button("codex-find-close", Icon::Close, cx)
                    .tooltip(Tooltip::with_meta("Close", "Esc"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        Some(fade_in("codex-find-bar", el, motion::QUICK).into_any_element())
    }
}
