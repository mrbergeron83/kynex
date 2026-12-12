//! Compact Codex options bar directly below the session header:
//! Reasoning Summary, built-in Code Review menu, live Turn Diff badge, and MCP reload.
//! Per-turn prompt controls (Model, Effort, Fast, Sandbox/Mode) live in the composer bar.

use gpui::{Anchor, AnyElement, ClickEvent, Context, div, prelude::*};
use kynex_core::links;
use kynex_core::project::Mode;

use super::CodexPane;
use super::menus::Menu;
use crate::theme::{mono, theme};
use crate::ui::{Icon, Tooltip, ghost_button, icon, icon_button, px};

/// Concise Codex sandbox + approval label shown in the composer & mode menu.
pub(super) fn sandbox_mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Manual => "Workspace · Ask",
        Mode::AcceptEdits => "Workspace · Accept edits",
        Mode::Auto => "Workspace · Guardian",
        Mode::Plan => "Read-only · Plan",
        Mode::Bypass => "Full access · Bypass",
    }
}

/// Human-readable label for a Codex reasoning summary level.
pub(super) fn summary_name(id: &str) -> &'static str {
    match id {
        "" => "Default",
        "auto" => "Auto",
        "concise" => "Concise",
        "detailed" => "Detailed",
        "none" => "Off",
        _ => "Auto",
    }
}

impl CodexPane {
    pub(super) fn render_options_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let summary_label = if self.settings.codex_summary.is_empty() {
            "Summary".to_string()
        } else {
            format!("Summary: {}", summary_name(&self.settings.codex_summary))
        };

        let turn_diff_pill =
            self.session.turn_diff.clone().filter(|d| d.add + d.del > 0 || !d.files.is_empty()).map(|d| {
                let files_count = d.files.len();
                let first_path = d.files.first().map(|p| links::resolve(&self.session.cwd, p));
                let cwd = self.session.cwd.clone();
                let tip = if d.files.is_empty() {
                    "Live diff from the current turn".to_string()
                } else {
                    format!("Click to inspect changes:\n{}", d.files.join("\n"))
                };
                let hover = t.hover;
                div()
                    .id("codex-turn-diff")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1p5()
                    .h(px(20.))
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(t.border_variant)
                    .bg(t.panel)
                    .text_xs()
                    .font_family(mono())
                    .when(first_path.is_some(), |el| el.cursor_pointer().hover(move |s| s.bg(hover)))
                    .tooltip(Tooltip::text(tip))
                    .when(d.add > 0, |el| el.child(div().text_color(t.success).child(format!("+{}", d.add))))
                    .when(d.del > 0, |el| el.child(div().text_color(t.error).child(format!("-{}", d.del))))
                    .when(files_count > 0, |el| {
                        el.child(
                            div()
                                .text_color(t.text_placeholder)
                                .child(format!("· {files_count} {}", if files_count == 1 { "file" } else { "files" })),
                        )
                    })
                    .when_some(first_path, |el, path| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.open_file_changes(cwd.clone(), path.clone(), cx);
                        }))
                    })
            });

        let mcp_reload = (!self.session.mcp.is_empty()).then(|| {
            icon_button("codex-mcp-reload", Icon::Refresh, cx)
                .size(px(20.))
                .tooltip(Tooltip::text("Reload Codex MCP servers (config/mcpServer/reload)"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.session.reload_mcp() {
                        this.session.warm();
                    }
                    cx.notify();
                }))
        });

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1p5()
            .h(px(28.))
            .px_3()
            .border_b_1()
            .border_color(t.border_variant)
            .bg(t.editor)
            .overflow_hidden()
            .child(
                ghost_button("codex-top-summary", cx)
                    .h(px(20.))
                    .text_color(t.text_muted)
                    .gap_1()
                    .child(summary_label)
                    .child(icon(Icon::ChevronDown, t.text_placeholder).size_3())
                    .tooltip(Tooltip::text("Reasoning summary detail (auto, concise, detailed, or off)"))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.open_menu_at(Menu::Summary, ev.position(), Anchor::TopLeft, cx)
                    })),
            )
            .child(
                ghost_button("codex-top-review", cx)
                    .h(px(20.))
                    .text_color(t.text_muted)
                    .gap_1()
                    .child(icon(Icon::GitCommit, t.text_placeholder).size_3())
                    .child("Review")
                    .child(icon(Icon::ChevronDown, t.text_placeholder).size_3())
                    .tooltip(Tooltip::text("Run Codex's built-in code review (review/start)"))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.open_menu_at(Menu::Review, ev.position(), Anchor::TopLeft, cx)
                    })),
            )
            .child(div().flex_1())
            .children(turn_diff_pill)
            .children(mcp_reload)
            .into_any_element()
    }
}
