//! Stateless, provider-agnostic GPUI widgets shared by `ClaudePane` and `CodexPane`:
//! disclosure rows, scrollable diff/code boxes, diff stats, MCP health badge,
//! permission notes, `!` shell run cards, and composer mode/shortcut helpers.

use gpui::{AnyElement, ElementId, FontWeight, Stateful, div, prelude::*};
use kynex_core::claude::input::input_mode::InputMode;
use kynex_core::claude::input::shell::Run;
use kynex_core::claude::mcp;
use kynex_core::claude::session::PermState;
use kynex_core::claude::usage::{self, Level, Limits, Window};
use serde_json::Value;

use super::{Key, mode_colour};
use crate::prompt;
use crate::theme::{Palette, mono};
use crate::ui::selectable::{Spot, selectable};
use crate::ui::wash::wash;
use crate::ui::{Icon, Tooltip, icon, px, scrollbar, spinner};

/// GPUI's truncate handles width, but explicit newlines still lay out multiple
/// lines. Only shorten the header, keeping the original input for expansion.
pub fn tool_preview(text: &str) -> String {
    let text = text.trim();
    match text.split_once(['\r', '\n', '\u{0085}', '\u{2028}', '\u{2029}']) {
        Some((first, _)) => format!("{} …", first.trim_end()),
        None => text.to_owned(),
    }
}

/// A clickable flat disclosure row with a chevron and subtle hover wash.
pub fn disclosure_row(id: impl Into<ElementId>, expanded: bool, t: &Palette) -> Stateful<gpui::Div> {
    let hover = t.hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .h(px(22.))
        .overflow_hidden()
        .px_1()
        .rounded_md()
        .cursor_pointer()
        .relative()
        .child(wash(hover, None))
        .child(icon(if expanded { Icon::ChevronDown } else { Icon::ChevronRight }, t.text_placeholder).size_3())
}

/// A file edit drawn as a scrollable diff box.
pub fn diff_box<E: IntoElement>(id: ElementId, diff: E, t: &Palette) -> impl IntoElement + use<E> {
    let scroll = scrollbar::handle(id.clone());
    let bar = ElementId::NamedChild(std::sync::Arc::new(id.clone()), "bar".into());
    let area = div().id(id).max_h(px(420.)).overflow_scroll().track_scroll(&scroll).py_1().child(diff);
    scrollbar::vertical_over(bar, scroll, area, |d| {
        d.ml_6().mt_1().rounded_md().overflow_hidden().border_1().border_color(t.border_variant).bg(t.panel)
    })
}

/// A tool's input or output, selectable as item `item` of transcript `group`.
pub fn code_box(id: ElementId, text: String, (group, item): (Key, usize), t: &Palette) -> impl IntoElement + use<> {
    let text = selectable(group, Spot::new(item, 0), text, t.text_selection);
    let scroll = scrollbar::handle(id.clone());
    let bar = ElementId::NamedChild(std::sync::Arc::new(id.clone()), "bar".into());
    let area = div()
        .id(id)
        .max_h(px(320.))
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .px_3()
        .py_2()
        .font_family(mono())
        .text_xs()
        .text_color(t.text_muted)
        .child(text);
    scrollbar::vertical_over(bar, scroll, area, |d| {
        d.ml_6().mt_1().rounded_md().overflow_hidden().border_1().border_color(t.border_variant).bg(t.panel)
    })
}

/// `+12 -3` line-change counter in mono.
pub fn diff_stat_badge(add: usize, del: usize, t: &Palette) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .font_family(mono())
        .text_xs()
        .when(add > 0, |d| d.child(div().text_color(t.success).child(format!("+{add}"))))
        .when(del > 0, |d| d.child(div().text_color(t.error).child(format!("-{del}"))))
}

/// High-visibility bordered usage-limit pill (`5h ████ 42% · 7d ████ 53%`) used in pane headers
/// and the bottom status footer. Turns amber near the cap (`>= 80%`) and red when limited.
pub fn usage_pill(
    id: impl Into<ElementId>,
    provider: Option<&'static str>,
    title: &'static str,
    limits: &Limits,
    now: u64,
    t: &Palette,
) -> Option<AnyElement> {
    let at = limits.at(now);
    let windows: Vec<(&'static str, Window)> = [("5h", at.five_hour), ("7d", at.seven_day), ("Fable", at.fable)]
        .into_iter()
        .filter_map(|(name, w)| Some((name, w?)))
        .collect();
    if windows.is_empty() {
        return None;
    }
    let worst = windows.iter().map(|(_, w)| w.level()).max().unwrap_or(Level::Ok);
    let (pill_bg, pill_border) = match worst {
        Level::Ok => (t.panel, t.border),
        Level::Near => (t.warning.opacity(0.12), t.warning.opacity(0.55)),
        Level::Limited => (t.error.opacity(0.14), t.error.opacity(0.65)),
    };
    let bar_w = 36.0_f32;
    let meters = windows.into_iter().map(|(name, w)| {
        let level = w.level();
        let (bar_color, text_color) = match level {
            Level::Ok => (t.accent, t.text),
            Level::Near => (t.warning, t.warning),
            Level::Limited => (t.error, t.error),
        };
        let text = match level {
            Level::Limited => format!("Limited · {}", usage::until(w.resets_at.saturating_sub(now))),
            _ => w.percent(),
        };
        let clamped = w.used.clamp(0.0, 1.0) as f32;
        let fill = if clamped > 0.0 { (clamped * bar_w).max(2.0) } else { 0.0 };
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().font_family(mono()).text_color(t.text_muted).child(name))
            .child(
                div()
                    .w(px(bar_w))
                    .h(px(5.))
                    .rounded_full()
                    .bg(t.border_variant)
                    .when(fill > 0.0, |d| d.child(div().h_full().w(px(fill)).rounded_full().bg(bar_color))),
            )
            .child(div().font_family(mono()).font_weight(FontWeight::MEDIUM).text_color(text_color).child(text))
    });
    Some(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(20.))
            .px_2()
            .rounded_md()
            .border_1()
            .border_color(pill_border)
            .bg(pill_bg)
            .text_xs()
            .when_some(provider, |d, p| {
                d.child(div().font_weight(FontWeight::MEDIUM).text_color(t.text_muted).child(p))
            })
            .children(meters)
            .tooltip(Tooltip::with_meta(title, at.describe(now)))
            .into_any_element(),
    )
}

/// The session's MCP servers as a status dot with hover details.
pub fn mcp_status_badge(servers: &[mcp::Server], agent: &str, t: &Palette) -> Option<AnyElement> {
    let health = mcp::health(servers)?;
    let color = match health {
        mcp::Health::Ok => t.success,
        mcp::Health::Waiting => t.warning,
        mcp::Health::Failed => t.error,
    };
    let list = servers
        .iter()
        .filter(|s| s.status != mcp::Status::Disabled)
        .map(|s| format!("{} ({}): {}", mcp::server_label(&s.name), s.name, s.status.label()))
        .collect::<Vec<_>>()
        .join("\n");
    let title = match health {
        mcp::Health::Ok => "MCP servers connected".to_string(),
        mcp::Health::Waiting => "Some MCP servers are connecting or need auth".to_string(),
        mcp::Health::Failed => format!("An MCP server failed; {agent} can't use its tools"),
    };
    Some(
        div()
            .id("session-mcp")
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_1p5()
            .h(px(20.))
            .text_xs()
            .text_color(t.text_muted)
            .child(div().size(px(6.)).rounded_full().bg(color))
            .child("MCP")
            .rounded_md()
            .tooltip(Tooltip::with_meta(title, list))
            .into_any_element(),
    )
}

/// One-line record of a permission prompt in the transcript.
pub fn permission_record_row(agent: &str, tool: &str, input: &Value, state: &PermState, t: &Palette) -> AnyElement {
    let (which, note, color) = match state {
        PermState::Pending => (Icon::Dot, "waiting for you below".to_string(), t.warning),
        PermState::Allowed(n) => (Icon::Check, n.clone(), t.success),
        PermState::Denied(n) => (Icon::Close, n.clone(), t.error),
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .text_xs()
        .child(icon(which, color).size_3p5())
        .child(div().text_color(t.text_muted).child(prompt::title_for(agent, tool, input)))
        .child(div().text_color(color).child(note))
        .into_any_element()
}

/// A `!` shell run card rendered in the transcript.
pub fn shell_run_card(key: Key, ix: usize, run: &Run, t: &Palette) -> AnyElement {
    let running = run.output.is_none() && !run.sent;
    let failed = run.output.as_ref().is_some_and(|o| o.failed());
    let head = div()
        .flex()
        .items_start()
        .gap_2()
        .font_family(mono())
        .text_sm()
        .child(div().flex_none().text_color(t.warning).child("!"))
        .child(div().flex_1().min_w_0().child(selectable(key, Spot::new(ix, 0), run.command.clone(), t.text_selection)))
        .when(running, |d| d.child(spinner(("shell-run", ix), t.warning, px(12.))))
        .when_some(run.output.as_ref().and_then(|o| o.code).filter(|_| failed), |d, code| {
            d.child(div().flex_none().text_xs().text_color(t.error).child(format!("exit {code}")))
        });
    let output = run.output.as_ref().filter(|o| !o.stdout.is_empty() || !o.stderr.is_empty()).map(|o| {
        div()
            .id(("shell-output", ix))
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .font_family(mono())
            .text_xs()
            .when(!o.stdout.is_empty(), |d| {
                d.child(div().text_color(t.text_muted).child(selectable(
                    key,
                    Spot::new(ix, 1),
                    o.stdout.clone(),
                    t.text_selection,
                )))
            })
            .when(!o.stderr.is_empty(), |d| {
                d.child(div().text_color(if failed { t.error } else { t.text_muted }).child(selectable(
                    key,
                    Spot::new(ix, 2),
                    o.stderr.clone(),
                    t.text_selection,
                )))
            })
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_lg()
        .border_1()
        .border_color(t.border_variant)
        .bg(t.element)
        .child(head)
        .children(output)
        .into_any_element()
}

/// The composer's input-mode badge (`! Shell · Backspace to leave`, `# Memory…`).
pub fn mode_badge_view(mode: InputMode, t: &Palette) -> Option<AnyElement> {
    let colour = mode_colour(mode, t)?;
    let prefix = mode.prefix()?;
    Some(
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_xs()
            .text_color(colour)
            .child(div().font_family(mono()).font_weight(gpui::FontWeight::BOLD).child(prefix.to_string()))
            .child(mode.label())
            .child(div().text_color(t.text_placeholder).child("· Backspace to leave"))
            .into_any_element(),
    )
}

/// Composer shortcut rows for the `?` reference card.
pub fn composer_shortcuts_list(agent: &str, memory_file: &'static str, show_thinking: bool) -> Vec<(String, String)> {
    let show = |keys: &str| kynex_core::shortcuts::display(keys, cfg!(target_os = "macos"));
    let bound = |name: &str, fallback: &str| {
        show(crate::app::keys::in_effect().iter().find(|(n, _)| *n == name).map_or(fallback, |(_, k)| k.as_str()))
    };
    let fixed = |s: &str| s.to_string();
    let mut rows = vec![
        (fixed("!"), "Shell mode: run a command".into()),
        (fixed("#"), format!("Memory: add a line to {memory_file}")),
        (fixed("/"), "Commands".into()),
        (fixed("@"), "Mention a file or image".into()),
        (fixed("Enter"), "Send".into()),
        (show("shift-enter"), "New line".into()),
        (show("ctrl-enter"), "Send now, with the queue".into()),
        (bound("cycle_mode", "shift-tab"), "Next permission mode".into()),
    ];
    if show_thinking {
        rows.push((bound("toggle_thinking", "alt-t"), "Thinking on / off".into()));
    }
    rows.extend([
        (bound("pick_model", "alt-p"), "Pick a model".into()),
        (fixed("↑ / ↓"), "Earlier messages".into()),
        (bound("search_history", "ctrl-r"), "Search what you've sent".into()),
        (bound("stash_draft", "ctrl-s"), "Stash the draft".into()),
        (bound("edit_in_editor", "ctrl-g"), "Edit in your editor".into()),
        (bound("interrupt", "escape"), format!("Stop {agent}")),
        (fixed("Esc Esc"), "Go back to an earlier message".into()),
    ]);
    rows
}

#[cfg(test)]
mod tests {
    use super::tool_preview;

    #[test]
    fn multiline_tool_headers_show_one_line_and_indicate_more() {
        let script = "\r\n  pwsh -Command \"cargo build --release\r\nGet-Content README.md\r\ncargo test\"";
        assert_eq!(tool_preview(script), "pwsh -Command \"cargo build --release …");
        for separator in ["\n", "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}"] {
            assert_eq!(tool_preview(&format!("Montréal  {separator}next")), "Montréal …");
        }
    }

    #[test]
    fn tool_headers_preserve_inline_spacing_and_ignore_blank_lines() {
        assert_eq!(tool_preview("  echo 'a  b'\r\n"), "echo 'a  b'");
        assert_eq!(tool_preview("\r\n \n"), "");
    }
}
