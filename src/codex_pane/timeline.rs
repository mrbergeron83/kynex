//! `Ctrl+Shift+T` timeline sidebar, `Alt+↑`/`Alt+↓` turn jumps, and row flash for [`CodexPane`].

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Div, Stateful, Window, div, prelude::*};
use kynex_core::claude::timeline::{self, StepKind, Turn};
use kynex_core::claude::transcript::{self, Row};

use super::CodexPane;
use crate::chat_ui::keys::{NextTurn, PrevTurn, ToggleTimeline};
use crate::theme::{Palette, theme};
use crate::ui::motion::{self, fade_in};
use crate::ui::{Icon, Tooltip, icon, icon_button, px, scrollbar};

const FLASH_DURATION: Duration = Duration::from_millis(650);

pub(crate) struct Flash {
    row: usize,
    until: Instant,
}

impl CodexPane {
    pub(super) fn toggle_timeline(&mut self, _: &ToggleTimeline, _: &mut Window, cx: &mut Context<Self>) {
        self.timeline_open = !self.timeline_open;
        cx.notify();
    }

    pub(super) fn prev_turn(&mut self, _: &PrevTurn, _: &mut Window, cx: &mut Context<Self>) {
        self.step_turn(false, cx);
    }

    pub(super) fn next_turn(&mut self, _: &NextTurn, _: &mut Window, cx: &mut Context<Self>) {
        self.step_turn(true, cx);
    }

    fn item_in_view(&self) -> Option<usize> {
        let th = self.thread.as_ref()?;
        let row = th.list.logical_scroll_top().item_ix;
        th.rows.get(row.min(th.rows.len().checked_sub(1)?)).map(Row::first_item)
    }

    fn turn_in_view(&self, turns: &[Turn]) -> Option<usize> {
        self.item_in_view().and_then(|i| timeline::locate(turns, i)).map(|(t, _)| t)
    }

    fn step_turn(&mut self, next: bool, cx: &mut Context<Self>) {
        self.timeline.update(&self.session.items);
        let turns = self.timeline.turns();
        if turns.is_empty() {
            return;
        }
        let current = self.turn_in_view(turns);
        let target = match (current, next) {
            (None, _) => 0,
            (Some(t), true) => (t + 1).min(turns.len() - 1),
            (Some(t), false) => t.saturating_sub(1),
        };
        let item = turns[target].item;
        self.jump_to_item(item, cx);
    }

    fn toggle_turn(&mut self, n: usize, cx: &mut Context<Self>) {
        self.timeline.update(&self.session.items);
        let turns = self.timeline.turns();
        let current = self.turn_in_view(turns);
        self.fold.toggle(turns, n, current);
        cx.notify();
    }

    pub(super) fn jump_to_item(&mut self, ix: usize, cx: &mut Context<Self>) {
        let row = self.thread.as_ref().and_then(|th| transcript::row_of(&th.rows, ix));
        let Some(row) = row else { return };
        if let Some(th) = self.thread.as_mut()
            && !th.glide_to_row(row)
        {
            th.list.scroll_to_reveal_item(row);
        }
        self.flash = Some(Flash { row, until: Instant::now() + FLASH_DURATION });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH_DURATION).await;
            this.update(cx, |this, cx| {
                if this.flash.as_ref().is_some_and(|f| Instant::now() >= f.until) {
                    this.flash = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn flash_row(&self, row: usize, el: Stateful<Div>, t: &Palette) -> AnyElement {
        if self.flash.as_ref().is_some_and(|f| f.row == row && Instant::now() < f.until) {
            el.bg(t.accent.opacity(0.14)).into_any_element()
        } else {
            el.into_any_element()
        }
    }

    pub(super) fn render_timeline(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme(cx).clone();
        self.timeline.update(&self.session.items);
        let turns: Vec<Turn> = self.timeline.turns().to_vec();
        let current = self.turn_in_view(&turns);
        let fold = &self.fold;
        let busy = self.session.busy;
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(32.))
            .px_2()
            .border_b_1()
            .border_color(t.border_variant)
            .child(div().flex_1().text_xs().text_color(t.text_muted).child("Timeline"))
            .child(
                icon_button("codex-close-timeline", Icon::Close, cx)
                    .tooltip(Tooltip::for_action("Hide the timeline", ToggleTimeline, ""))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_timeline(&ToggleTimeline, window, cx))),
            );
        let body: Vec<AnyElement> = if turns.is_empty() {
            vec![
                div()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .text_color(t.text_placeholder)
                    .child("Your messages and what Codex did for each show up here.")
                    .into_any_element(),
            ]
        } else {
            let last = turns.len() - 1;
            turns
                .iter()
                .enumerate()
                .map(|(n, turn)| {
                    let open = fold.is_open(&turns, n, current);
                    self.render_turn(n, turn, current == Some(n), open, busy && n == last, &t, cx)
                })
                .collect()
        };
        let scroll = scrollbar::handle("codex-timeline-scroll");
        let list = div()
            .id("codex-timeline-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .children(body);
        Some(
            fade_in(
                "codex-timeline-in",
                div()
                    .w(px(260.))
                    .flex_none()
                    .h_full()
                    .border_l_1()
                    .border_color(t.border_variant)
                    .bg(t.panel)
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(scrollbar::vertical_over("codex-timeline-bar", scroll, list, |d| d.flex_1().min_h_0())),
                motion::QUICK,
            )
            .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_turn(
        &self,
        n: usize,
        turn: &Turn,
        active: bool,
        open: bool,
        live: bool,
        t: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = turn.item;
        let text = turn.text.clone();
        let hover = t.hover;
        let head = div()
            .id(("codex-tl-turn", n))
            .flex()
            .items_center()
            .gap_1()
            .px_1p5()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .when(active, |d| d.bg(t.active))
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.jump_to_item(item, cx)))
            .child(
                div()
                    .id(("codex-tl-fold", n))
                    .flex_none()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_turn(n, cx);
                    }))
                    .child(
                        icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, t.text_placeholder).size_3(),
                    ),
            )
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(t.text).child(turn.prompt.clone()))
            .when(!live, |d| {
                d.child(
                    icon_button(("codex-tl-rewind", n), Icon::Undo, cx)
                        .size(px(18.))
                        .tooltip(Tooltip::text("Rewind to before this message"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_rewind_at(Some(text.clone()), cx);
                        })),
                )
            });
        let steps = open.then(|| {
            div().pl_4().flex().flex_col().gap_0p5().children(turn.steps.iter().enumerate().map(|(si, step)| {
                let target = step.item;
                let color = match step.kind {
                    StepKind::Error => t.error,
                    StepKind::Prompt => t.warning,
                    StepKind::Edit => t.success,
                    _ => t.text_muted,
                };
                div()
                    .id(("codex-tl-step", n * 256 + si))
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .truncate()
                    .text_xs()
                    .text_color(color)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(step.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to_item(target, cx)))
            }))
        });
        div()
            .flex()
            .flex_col()
            .child(head)
            .when_some((!open).then(|| turn.recap.clone()).flatten(), |d, recap| {
                d.child(div().pl_5().text_xs().text_color(t.text_placeholder).truncate().child(recap))
            })
            .children(steps)
            .into_any_element()
    }
}
