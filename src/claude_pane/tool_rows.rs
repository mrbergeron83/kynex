//! Tool calls in the transcript, laid out by `kynex_core::claude::transcript`: each
//! call is one row with its result folded in, and a run of calls sits under
//! one summary row ("Edited app.rs ×3, read 2 files") that opens to them.

use std::time::Duration;

use crate::ui::px;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*};
use kynex_core::claude::session::{Item, Kind, PermState, Session};
use kynex_core::claude::transcript::{Call, Run, shows_result};
use kynex_core::claude::{mcp, why};
use kynex_core::project::{ClaudeSettings, Permissions};
use kynex_core::toasts::Toast;
use kynex_core::{fmt, links};

use super::ClaudeChatEvent;
use super::ClaudePane;
use super::Key;
use super::transcript_rows::{code_box, diff_box};
use crate::chat_ui::widgets::{disclosure_row, tool_preview};
use crate::prompt;
use crate::theme::mono;
use crate::theme::theme;
use crate::ui::{Icon, Tooltip, icon, icon_button, outline_button, spinner};

impl ClaudePane {
    /// A run of tool calls at transcript row `row`. While Claude is still in
    /// it (`live`), the latest call shows under the summary.
    pub(super) fn render_run(&self, key: Key, run: &Run, row: usize, live: bool, cx: &mut Context<Self>) -> AnyElement {
        if let [call] = run.calls.as_slice() {
            return self.render_call(key, call, row, cx);
        }
        let t = theme(cx).clone();
        let Some(session) = self.session_by_key(key) else { return div().into_any_element() };
        let busy = session.busy;
        let first = run.first();
        let open = self.expand_tools || self.open_runs.contains(&(key, first));
        let pending = busy && run.calls.iter().any(|c| c.result.is_none());
        let failed = run
            .calls
            .iter()
            .filter(|c| {
                c.result.is_some_and(|r| matches!(session.items.get(r), Some(Item::ToolResult { is_error: true, .. })))
            })
            .count();
        let (add, del) = run
            .calls
            .iter()
            .filter_map(|c| match session.items.get(c.ix) {
                Some(Item::ToolUse { name, input, .. }) => prompt::diff_stat(name, &serde_json::from_str(input).ok()?),
                _ => None,
            })
            .fold((0, 0), |(a, d), (add, del)| (a + add, d + del));
        let toggle = cx.listener(move |this, _, _, cx| {
            let k = (key, first);
            if !this.open_runs.remove(&k) {
                this.open_runs.insert(k);
            }
            this.remeasure_row(key, row);
            cx.notify();
        });
        // The live step spins in its own row, shown under the summary; folded
        // and not live, the summary spins for the run.
        let head = disclosure_row(("run", first), open, &t)
            .when(pending && !open && !live, |d| d.child(spinner(("run-spin", first), t.accent, px(12.))))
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
            .when(add + del > 0, |d| d.child(stat(add, del, &t)))
            .on_click(toggle);
        let shown = if open { run.calls.len() } else { usize::from(live) };
        let hidden = &run.calls[..run.calls.len() - shown];
        // Pictures the folded calls returned (a screenshot, a `Read` of an image) still show.
        let images: Vec<_> = hidden
            .iter()
            .filter_map(|c| match session.items.get(c.result?) {
                Some(Item::ToolResult { images, .. }) => Some(images.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect();
        let images = (!images.is_empty())
            .then(|| div().pl_6().pt_1().child(self.thumbnails(("run-images", first).into(), &images, 160., cx)));
        // Calls auto mode refused stay out of the fold, with their way to allow them.
        let calls: Vec<AnyElement> = hidden
            .iter()
            .filter(|c| refused(session, c))
            .chain(&run.calls[run.calls.len() - shown..])
            .map(|c| self.render_call(key, c, row, cx))
            .collect();
        div()
            .flex()
            .flex_col()
            .child(head)
            .children(images)
            .child(div().pl_4().flex().flex_col().children(calls))
            .into_any_element()
    }

    /// While the shown session works, repaints once a second so its clocks
    /// count up ("Thinking… 4s", a call's "1m 12s / max 2m", the pulse), even
    /// when no output comes; stops when it's done.
    pub(super) fn tick_clocks(&mut self, cx: &mut Context<Self>) {
        let busy = |this: &Self| this.session.busy;
        if self.clocks_ticking || !busy(self) {
            return;
        }
        self.clocks_ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |this, cx| {
                    this.clocks_ticking = busy(this);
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

    /// One tool call, with its result, at transcript row `row`. Collapsed it's
    /// one line, with a marker if it failed; open, it shows the diff or the
    /// input and output.
    fn render_call(&self, key: Key, call: &Call, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let Some(session) = self.session_by_key(key) else { return div().into_any_element() };
        let ix = call.ix;
        let Some(Item::ToolUse { name, summary, input, timing, .. }) = session.items.get(ix) else {
            return div().into_any_element();
        };
        let result = call.result.and_then(|r| match session.items.get(r) {
            Some(Item::ToolResult { content, images, is_error, .. }) => Some((r, content, images, *is_error)),
            _ => None,
        });
        let running = session.busy && result.is_none();
        let failed = result.is_some_and(|(_, _, _, e)| e);
        let expanded = self.expand_tools || self.expanded.contains(&(key, ix));
        let parsed = serde_json::from_str::<serde_json::Value>(input).ok();
        // MCP tools by what they do, "Edge · Click", not `mcp__playwright-edge__browser_click`.
        let label =
            parsed.as_ref().and_then(|v| mcp::describe(name, v)).map_or_else(|| name.clone(), |(label, _)| label);
        // Claude's description of the call reads as prose; a bare command or path stays mono.
        let described =
            parsed.as_ref().is_some_and(|v| v["description"].as_str().is_some_and(|d| !d.trim().is_empty()));
        // File edits show how many lines they change, and open as a diff.
        let stat_lines = parsed.as_ref().and_then(|v| prompt::diff_stat(name, v));
        // A call with a time limit (Bash's `timeout`, in ms) says how long it may
        // run, and when watched live how long it has: "1m 12s / max 2m".
        let timeout = parsed.as_ref().and_then(|v| v["timeout"].as_u64()).filter(|&ms| ms > 0).map(|ms| {
            let max = fmt::limit(ms);
            let ran = match (running, timing.elapsed()) {
                (true, Some(d)) => Some(fmt::elapsed(d)),
                (false, Some(d)) if timing.took.is_some() => Some(fmt::duration(d.as_millis() as u64)),
                _ => None,
            };
            let tip = match (&ran, running) {
                (Some(r), true) => format!("Running for {r}; will run for at most {max}"),
                (Some(r), false) => format!("Ran for {r}; could have run for {max}"),
                (None, _) => format!("Will run for at most {max}"),
            };
            div()
                .id(("tool-timeout", ix))
                .flex_none()
                .text_xs()
                .text_color(t.text_placeholder)
                .child(match ran {
                    Some(r) => format!("{r} / max {max}"),
                    None => format!("max {max}"),
                })
                .tooltip(Tooltip::text(tip))
        });
        // The prompt it raised: waiting, or how it was answered.
        let permission = call.permission.and_then(|p| match session.items.get(p) {
            Some(Item::Permission { state, .. }) => Some(match state {
                PermState::Pending => ("waiting for you below".to_string(), t.warning),
                PermState::Allowed(n) => (tool_preview(n), t.text_placeholder),
                PermState::Denied(n) => (tool_preview(n), t.error),
            }),
            _ => None,
        });
        // A failure stays visible collapsed: a marker, with the error's first line.
        let error_mark = result.filter(|_| failed).map(|(_, content, _, _)| {
            let first: String = content.lines().next().unwrap_or("").chars().take(160).collect();
            div()
                .id(("tool-error", ix))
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
            let k = (key, ix);
            if !this.expanded.remove(&k) {
                this.expanded.insert(k);
            }
            this.remeasure_row(key, row);
            cx.notify();
        });
        // Calls on a file (Read, Edit, Write…) open it in the file viewer, on hover.
        let open_file = parsed
            .as_ref()
            .and_then(|v| v["file_path"].as_str().or(v["notebook_path"].as_str()))
            .map(|p| links::resolve(&session.cwd, p))
            .map(|path| {
                let tip = path.display().to_string();
                div().flex_none().invisible().group_hover("tool-head", |s| s.visible()).child(
                    icon_button(("tool-open", ix), Icon::Code, cx)
                        .tooltip(Tooltip::with_meta("Open file", tip))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            crate::ui::selectable::open_in_viewer(path.clone(), None, window, cx);
                        }),
                )
            });
        let head = disclosure_row(("tool", ix), expanded, &t)
            .group("tool-head")
            .when(running, |d| d.child(spinner(("tool-spin", ix), t.accent, px(12.))))
            .child(div().flex_none().text_xs().font_weight(FontWeight::MEDIUM).text_color(t.text_muted).child(label))
            .child(summary_el)
            .children(permission.map(|(note, color)| {
                div().flex_none().max_w(px(240.)).truncate().text_xs().text_color(color).child(note)
            }))
            .children(timeout)
            .children(error_mark)
            .children(stat_lines.filter(|&(add, del)| add + del > 0).map(|(add, del)| stat(add, del, &t)))
            .children(open_file)
            .on_click(toggle);
        let mut body: Vec<AnyElement> = Vec::new();
        // Pictures it returned (a screenshot, a `Read` of an image) show even folded.
        if let Some((r, _, images, _)) = result.filter(|(_, _, images, _)| !images.is_empty()) {
            body.push(
                div()
                    .pl_6()
                    .pt_1()
                    .child(self.thumbnails(("result-images", r).into(), images, 160., cx))
                    .into_any_element(),
            );
        }
        // Auto mode refused it without asking: say so, and offer to allow it.
        let refused = result
            .filter(|_| failed)
            .and_then(|(_, content, _, _)| why::auto_denied(content))
            .map(|reason| self.render_refused(key, ix, row, name, parsed.as_ref(), &reason, cx));
        if expanded {
            match parsed.filter(|_| stat_lines.is_some()) {
                Some(v) => {
                    body.push(diff_box(("tool-diff", ix).into(), prompt::preview(name, &v, &t), &t).into_any_element())
                }
                None => body.push(code_box(("tool-body", ix).into(), input.clone(), (key, ix), &t).into_any_element()),
            }
            if let Some((r, content, _, _)) = result.filter(|&(_, _, _, e)| shows_result(name, e)) {
                body.push(code_box(("result-body", r).into(), content.clone(), (key, r), &t).into_any_element());
            }
        }
        div().flex().flex_col().child(head).children(refused).children(body).into_any_element()
    }

    /// Under a call auto mode refused: why, and buttons that save an allow
    /// rule in the project, reach the running process live and have Claude
    /// try again. Once used, it says what was allowed.
    #[allow(clippy::too_many_arguments)]
    fn render_refused(
        &self,
        key: Key,
        ix: usize,
        row: usize,
        tool: &str,
        input: Option<&serde_json::Value>,
        reason: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let code = self.session_by_key(key).is_some_and(|s| s.kind == Kind::Code);
        let what = if reason.is_empty() {
            "Auto mode blocked this without asking".to_string()
        } else {
            format!("Auto mode blocked this without asking: {reason}")
        };
        let line = div().pl_6().pt_1().flex().flex_wrap().items_center().gap_2().text_xs();
        if let Some(done) = self.unblocked.get(&(key, ix)) {
            return line
                .child(icon(Icon::Check, t.success).size_3())
                .child(div().text_color(t.text_muted).child(format!("Allowed {done} in this project")))
                .into_any_element();
        }
        let rules = if code { why::allow_rules(tool, input.unwrap_or(&serde_json::Value::Null)) } else { Vec::new() };
        let buttons = rules.into_iter().enumerate().map(|(i, rule)| {
            let label = rule_label(tool, &rule);
            outline_button(("refused-allow", ix * 4 + i), format!("Allow {label}"), cx)
                .h(px(20.))
                .text_xs()
                .tooltip(Tooltip::with_meta("Always allow in this project, and have Claude try again", rule.clone()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.allow_refused_rules(key, (ix, Some(row)), vec![rule.clone()], label.clone(), "", cx);
                }))
        });
        line.child(icon(Icon::Shield, t.warning).size_3())
            .child(div().text_color(t.warning).child(what))
            .children(buttons)
            .into_any_element()
    }

    /// Saves `rules` in the session's project, brings this session up to them,
    /// clears any matching auto-denied prompt, and asks Claude to try the
    /// refused call again (with an optional comment).
    pub(super) fn allow_refused_rules(
        &mut self,
        key: Key,
        (ix, row): (usize, Option<usize>),
        rules: Vec<String>,
        label: String,
        comment: &str,
        cx: &mut Context<Self>,
    ) {
        // A session in a workspace allows its project's rules, not its folder's own.
        let cwd = self.session.settings_folder().to_path_buf();
        let mut perms = Permissions::load(&cwd);
        if perms.allow(rules) {
            if let Err(e) = perms.save(&cwd) {
                self.toast(Toast::error(e), cx);
                return;
            }
            let claude = ClaudeSettings::load(&cwd);
            self.session.apply_settings(&perms, &claude);
            // The project's other sessions take the rule too.
            cx.emit(ClaudeChatEvent::ProjectSettingsChanged(cwd));
        }
        self.unblocked.insert((key, ix), label.clone());
        if let Some(s) = self.session_for(key) {
            s.dismiss_auto_denial_for_call(ix);
        }
        let model = self.active_model();
        let comment = comment.trim();
        let text = if comment.is_empty() {
            format!("I've allowed {label} in this project. Try that again.")
        } else {
            format!("I've allowed {label} in this project. Try that again. {comment}")
        };
        if let Some(s) = self.session_for(key) {
            if s.busy {
                s.queue.push(text, Vec::new());
            } else {
                s.use_model(model);
                s.send(text, Vec::new());
            }
        }
        if let Some(row) = row {
            self.remeasure_row(key, row);
        } else if let Some(th) = self.thread_of(key)
            && let Some(r) = kynex_core::claude::transcript::row_of(&th.rows, ix)
        {
            self.remeasure_row(key, r);
        }
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }
}

/// Whether auto mode refused `call` without asking.
fn refused(session: &Session, call: &Call) -> bool {
    matches!(call.result.and_then(|r| session.items.get(r)),
        Some(Item::ToolResult { content, is_error: true, .. }) if why::auto_denied(content).is_some())
}

/// What an allow rule covers, in words: "Edge · Click", "all Edge actions",
/// "`git push`".
fn rule_label(tool: &str, rule: &str) -> String {
    match mcp::split(rule) {
        Some(_) => mcp::describe(tool, &serde_json::Value::Null).map_or_else(|| rule.to_string(), |(l, _)| l),
        None if rule.starts_with("mcp__") => {
            let server = rule.trim_start_matches("mcp__");
            format!("all {} actions", mcp::server_label(server))
        }
        None => match rule.split_once('(').and_then(|(t, c)| Some((t, c.strip_suffix(')')?))) {
            Some(("WebFetch", c)) => format!("fetches from {}", c.trim_start_matches("domain:")),
            Some((_, c)) => format!("`{c}`"),
            None => rule.to_string(),
        },
    }
}

/// "+12 −3" in the diff colours.
fn stat(add: usize, del: usize, t: &crate::theme::Palette) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_none()
        .gap_1()
        .font_family(mono())
        .text_xs()
        .when(add > 0, |d| d.child(div().text_color(t.success).child(format!("+{add}"))))
        .when(del > 0, |d| d.child(div().text_color(t.error).child(format!("−{del}"))))
}
