//! Tool calls & tool runs in [`CodexPane`]: renders `Patch` unified diffs, `Bash`
//! commands, `Read`/`ImageGen` image thumbnails, MCP calls, and folded run summaries.

use std::time::Duration;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*};
use kynex_core::claude::mcp;
use kynex_core::claude::session::{Item, PermState};
use kynex_core::claude::transcript::{Call, Run, shows_result};
use kynex_core::links;

use super::CodexPane;
use crate::chat_ui::widgets::{code_box, diff_box, diff_stat_badge, disclosure_row, tool_preview};
use crate::prompt;
use crate::theme::{mono, theme};
use crate::ui::{Icon, Tooltip, icon, icon_button, px, spinner};

impl CodexPane {
    pub(super) fn tick_clocks(&mut self, cx: &mut Context<Self>) {
        if self.clocks_ticking || !self.session.busy {
            return;
        }
        self.clocks_ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |this, cx| {
                    this.clocks_ticking = this.session.busy;
                    cx.notify();
                    this.clocks_ticking
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn render_run(&self, run: &Run, row: usize, live: bool, cx: &mut Context<Self>) -> AnyElement {
        if let [call] = run.calls.as_slice() {
            return self.render_call(call, row, cx);
        }
        let t = theme(cx).clone();
        let busy = self.session.busy;
        let first = run.first();
        let open = self.expand_tools || self.open_runs.contains(&first);
        let pending = busy && run.calls.iter().any(|c| c.result.is_none());
        let failed = run
            .calls
            .iter()
            .filter(|c| {
                c.result
                    .is_some_and(|r| matches!(self.session.items.get(r), Some(Item::ToolResult { is_error: true, .. })))
            })
            .count();
        let (add, del) = run
            .calls
            .iter()
            .filter_map(|c| match self.session.items.get(c.ix) {
                Some(Item::ToolUse { name, input, .. }) => prompt::diff_stat(name, &serde_json::from_str(input).ok()?),
                _ => None,
            })
            .fold((0, 0), |(a, d), (add, del)| (a + add, d + del));
        let toggle = cx.listener(move |this, _, _, cx| {
            if !this.open_runs.remove(&first) {
                this.open_runs.insert(first);
            }
            this.remeasure_row(row);
            cx.notify();
        });
        let head = disclosure_row(("codex-run", first), open, &t)
            .when(pending && !open && !live, |d| d.child(spinner(("codex-run-spin", first), t.accent, px(12.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(t.text_muted)
                    .child(tool_preview(&run.summary)),
            )
            .when(failed > 0, |d| {
                d.child(div().flex_none().text_xs().text_color(t.error).child(format!("{failed} failed")))
            })
            .when(add + del > 0, |d| d.child(diff_stat_badge(add, del, &t)))
            .on_click(toggle);
        let shown = if open { run.calls.len() } else { usize::from(live) };
        let hidden = &run.calls[..run.calls.len() - shown];
        let images: Vec<_> = hidden
            .iter()
            .filter_map(|c| match self.session.items.get(c.result?) {
                Some(Item::ToolResult { images, .. }) => Some(images.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect();
        let images = (!images.is_empty())
            .then(|| div().pl_6().pt_1().child(self.thumbnails(("codex-run-images", first).into(), &images, 160., cx)));
        let calls: Vec<AnyElement> =
            run.calls[run.calls.len() - shown..].iter().map(|c| self.render_call(c, row, cx)).collect();
        div()
            .flex()
            .flex_col()
            .child(head)
            .children(images)
            .child(div().pl_4().flex().flex_col().children(calls))
            .into_any_element()
    }

    fn render_call(&self, call: &Call, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let key = self.key();
        let ix = call.ix;
        let Some(Item::ToolUse { id: call_id, name, summary, input, .. }) = self.session.items.get(ix) else {
            return div().into_any_element();
        };
        let result = call.result.and_then(|r| match self.session.items.get(r) {
            Some(Item::ToolResult { content, images, is_error, .. }) => Some((r, content, images, *is_error)),
            _ => None,
        });
        let running = self.session.busy && result.is_none();
        let live_progress = running.then(|| self.session.live_progress(call_id).map(tool_preview)).flatten();
        let live_output = running.then(|| self.session.live_output(call_id).map(str::to_string)).flatten();
        let failed = result.is_some_and(|(_, _, _, e)| e);
        let expanded = self.expand_tools || self.expanded.contains(&ix);
        let parsed = serde_json::from_str::<serde_json::Value>(input).ok();
        let label =
            parsed.as_ref().and_then(|v| mcp::describe(name, v)).map_or_else(|| name.clone(), |(label, _)| label);
        let described =
            parsed.as_ref().is_some_and(|v| v["description"].as_str().is_some_and(|d| !d.trim().is_empty()));
        let stat_lines = parsed.as_ref().and_then(|v| prompt::diff_stat(name, v));
        let permission = call.permission.and_then(|p| match self.session.items.get(p) {
            Some(Item::Permission { state, .. }) => Some(match state {
                PermState::Pending => ("waiting for you below".to_string(), t.warning),
                PermState::Allowed(n) => (tool_preview(n), t.text_placeholder),
                PermState::Denied(n) => (tool_preview(n), t.error),
            }),
            _ => None,
        });
        let error_mark = result.filter(|_| failed).map(|(_, content, _, _)| {
            let first: String = content.lines().next().unwrap_or("").chars().take(160).collect();
            div()
                .id(("codex-tool-error", ix))
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(t.error)
                .child(icon(Icon::Close, t.error).size_3())
                .child("failed")
                .tooltip(Tooltip::text(first))
        });
        let summary_el = div().flex_1().min_w_0().truncate().child(tool_preview(summary));
        let summary_el = if described {
            summary_el.text_sm().text_color(t.text_muted)
        } else {
            summary_el.font_family(mono()).text_xs().text_color(t.text_muted)
        };
        let toggle = cx.listener(move |this, _, _, cx| {
            if !this.expanded.remove(&ix) {
                this.expanded.insert(ix);
            }
            this.remeasure_row(row);
            cx.notify();
        });
        let open_file =
            parsed.as_ref().and_then(|v| v["file_path"].as_str()).map(|p| links::resolve(&self.session.cwd, p)).map(
                |path| {
                    let tip = path.display().to_string();
                    div().flex_none().invisible().group_hover("codex-tool-head", |s| s.visible()).child(
                        icon_button(("codex-tool-open", ix), Icon::Code, cx)
                            .tooltip(Tooltip::with_meta("Open file", tip))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                crate::ui::selectable::open_in_viewer(path.clone(), None, window, cx);
                            }),
                    )
                },
            );
        let head = disclosure_row(("codex-tool", ix), expanded, &t)
            .group("codex-tool-head")
            .when(running, |d| d.child(spinner(("codex-tool-spin", ix), t.accent, px(12.))))
            .child(div().flex_none().text_xs().font_weight(FontWeight::MEDIUM).text_color(t.text_muted).child(label))
            .child(summary_el)
            .children(
                live_progress
                    .map(|msg| div().flex_none().max_w(px(240.)).truncate().text_xs().text_color(t.accent).child(msg)),
            )
            .children(permission.map(|(note, color)| {
                div().flex_none().max_w(px(240.)).truncate().text_xs().text_color(color).child(note)
            }))
            .children(error_mark)
            .children(stat_lines.filter(|&(add, del)| add + del > 0).map(|(add, del)| diff_stat_badge(add, del, &t)))
            .children(open_file)
            .on_click(toggle);
        let mut body: Vec<AnyElement> = Vec::new();
        if let Some((r, _, images, _)) = result.filter(|(_, _, images, _)| !images.is_empty()) {
            body.push(
                div()
                    .pl_6()
                    .pt_1()
                    .child(self.thumbnails(("codex-result-images", r).into(), images, 160., cx))
                    .into_any_element(),
            );
        }
        if expanded {
            match parsed.filter(|_| stat_lines.is_some()) {
                Some(v) => body.push(
                    diff_box(("codex-tool-diff", ix).into(), prompt::preview(name, &v, &t), &t).into_any_element(),
                ),
                None => {
                    body.push(code_box(("codex-tool-body", ix).into(), input.clone(), (key, ix), &t).into_any_element())
                }
            }
            if let Some((r, content, _, _)) = result.filter(|&(_, _, _, e)| shows_result(name, e)) {
                body.push(code_box(("codex-result-body", r).into(), content.clone(), (key, r), &t).into_any_element());
            } else if let Some(streamed) = live_output {
                body.push(
                    code_box(("codex-live-output", ix).into(), streamed, (key, ix.wrapping_add(1_000_000)), &t)
                        .into_any_element(),
                );
            }
        }
        div().flex().flex_col().child(head).children(body).into_any_element()
    }
}
