//! Codex `Esc Esc` / `/rewind` popup backed by `thread/revert`.

use gpui::{AnyElement, Context, prelude::*};
use kynex_core::claude::rewind::Point;
use kynex_core::toasts::Toast;

use super::CodexPane;
use crate::ui::completions::{Completion, completions};
use crate::ui::px;

pub(crate) struct RewindMenu {
    points: Vec<Point>,
    selected: usize,
}

impl CodexPane {
    pub(super) fn open_rewind(&mut self, cx: &mut Context<Self>) {
        self.open_rewind_at(None, cx);
    }

    pub(super) fn open_rewind_at(&mut self, message: Option<String>, cx: &mut Context<Self>) {
        if self.session.busy {
            self.toast(Toast::warning("Stop Codex or let it finish before rewinding."), cx);
            return cx.notify();
        }
        let points = self.session.rewind_points();
        if points.is_empty() {
            self.toast(Toast::info("Nothing to rewind to yet."), cx);
            return cx.notify();
        }
        let selected =
            message.as_deref().and_then(|m| points.iter().position(|p| p.text.trim() == m.trim())).unwrap_or(0);
        if message.is_some() && points.iter().all(|p| p.text.trim() != message.as_deref().unwrap_or("").trim()) {
            self.toast(Toast::warning("Can't rewind to that message; pick it from the list."), cx);
        }
        self.rewind = Some(RewindMenu { points, selected });
        cx.notify();
    }

    pub(super) fn rewinding(&self) -> bool {
        self.rewind.is_some()
    }

    pub(super) fn rewind_move(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(r) = &mut self.rewind else { return false };
        let n = r.points.len();
        if n > 0 {
            r.selected = if down { (r.selected + 1) % n } else { (r.selected + n - 1) % n };
        }
        cx.notify();
        true
    }

    pub(super) fn rewind_accept(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(r) = self.rewind.take() else { return false };
        if let Some(point) = r.points.get(r.selected).cloned() {
            self.revert_to_point(point, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn rewind_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.rewind.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    fn revert_to_point(&mut self, point: Point, cx: &mut Context<Self>) {
        self.session.revert_to(&point.uuid);
        self.thread = None;
        self.expanded.clear();
        self.open_runs.clear();
        self.set_composer(point.text, cx);
        cx.notify();
    }

    pub(super) fn render_rewind(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.rewind.as_ref()?;
        let items: Vec<Completion> = r
            .points
            .iter()
            .map(|p| {
                let first: String = p.text.lines().next().unwrap_or("").chars().take(80).collect();
                Completion { label: first.into(), hint: "Revert before this turn".into(), ..Default::default() }
            })
            .collect();
        let this = cx.entity().downgrade();
        let list = completions(&items, r.selected, "No earlier message", cx, move |i, _, cx| {
            this.update(cx, |this, cx| {
                if let Some(r) = &mut this.rewind {
                    r.selected = i;
                }
                this.rewind_accept(cx);
            })
            .ok();
        });
        Some(list.w_full().max_w(px(560.)).into_any_element())
    }
}
