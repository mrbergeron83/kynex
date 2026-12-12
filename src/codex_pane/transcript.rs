//! Transcript, session header, todo strip, queued messages, and image lightbox viewer
//! for [`CodexPane`]. Uses [`crate::chat_ui::thread::Thread`] and [`crate::chat_ui::widgets`].

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Context, DismissEvent, ElementId, FontWeight, Image, ScrollEvent, Window, anchored,
    canvas, deferred, div, img, list, prelude::*,
};
use kynex_core::claude::attach;
use kynex_core::claude::commands;
use kynex_core::claude::session::{Item, Preview};
use kynex_core::claude::todos::{self, Status};
use kynex_core::claude::transcript::{self, Row};
use kynex_core::paths::project_name;
use kynex_core::{fmt, links};

use super::CodexPane;
use crate::chat_ui::image_size_of;
use crate::chat_ui::thread::{ROW_PADDING, Scroll, Thread};
use crate::chat_ui::widgets::{code_box, disclosure_row, mcp_status_badge, permission_record_row, shell_run_card};
use crate::markdown;
use crate::theme::{Palette, label_font, mono, theme};
use crate::ui::ease_height::ease_height;
use crate::ui::image_viewer::ImageViewer;
use crate::ui::motion::{self, fade, fade_in, pop_in};
use crate::ui::selectable::{Spot, selectable};
use crate::ui::{Icon, Tooltip, ghost_button, icon, icon_button, px, scrollbar, spinner};

const TODO_ROWS: usize = 8;

impl CodexPane {
    pub(super) fn render_session_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let name = self.given_name.clone().or_else(|| self.name.clone());
        let stand_in = self.session.items.iter().find_map(|i| match i {
            Item::User { text, .. } if !text.trim().is_empty() => {
                Some(fmt::first_words(text, kynex_core::claude::titles::FIRST_WORDS))
            }
            _ => None,
        });
        let (turns, handed) = self.session.counts();
        let (context, busy) = (self.session.context, self.session.busy);
        let servers = mcp_status_badge(&self.session.mcp, "Codex", &t);

        let meter = (context.tokens > 0).then(|| {
            let fraction = context.fraction();
            let color = match fraction {
                Some(f) if f >= 0.9 => t.error,
                Some(f) if f >= 0.7 => t.warning,
                _ => t.text_placeholder,
            };
            let tokens = match context.window {
                Some(w) => format!("{} / {} tokens", fmt::tokens(context.tokens), fmt::tokens(w)),
                None => format!("{} tokens", fmt::tokens(context.tokens)),
            };
            let label = match fraction {
                Some(f) => format!("{:.0}%", f * 100.0),
                None => tokens.clone(),
            };
            let can_compact = !busy && fraction.is_some_and(|f| f >= 0.5);
            let hover = t.hover;
            div()
                .id("codex-context-meter")
                .flex()
                .flex_none()
                .items_center()
                .gap_1p5()
                .px_1p5()
                .h(px(20.))
                .rounded_md()
                .text_xs()
                .font_family(mono())
                .text_color(color)
                .when_some(fraction, |d, f| {
                    d.child(
                        div()
                            .w(px(36.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(t.border_variant)
                            .child(div().h_full().rounded_full().bg(color).w(px(((36. * f) as f32).max(2.)))),
                    )
                })
                .child(label)
                .map(|d| {
                    let what = match fraction {
                        Some(f) => format!("Context {:.0}% full: {tokens}", f * 100.0),
                        None => "Context in use".to_string(),
                    };
                    if can_compact {
                        d.tooltip(Tooltip::with_meta(
                            what,
                            "Click to compact: Codex summarizes the conversation so far",
                        ))
                    } else {
                        d.tooltip(Tooltip::text(what))
                    }
                })
                .when(can_compact, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| this.compact(cx)))
                })
        });

        let mut stats = Vec::new();
        if turns > 0 {
            stats.push(format!("{turns} turn{}", if turns == 1 { "" } else { "s" }));
        }
        if handed > 0 {
            stats.push(format!("{handed} subagent{}", if handed == 1 { "" } else { "s" }));
        }
        let title: AnyElement = if self.renaming {
            crate::ui::name_field(self.rename_input.clone(), &t)
                .flex_1()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.commit_rename(None, cx)))
                .into_any_element()
        } else {
            let current_title = name.clone().or_else(|| stand_in.clone()).unwrap_or_default();
            let title = div().id("codex-session-title").flex_1().min_w_0().truncate().text_sm();
            let title = match (name, stand_in) {
                (Some(name), _) => title.text_color(t.text).child(name),
                (None, Some(words)) => title.text_color(t.text_muted).child(words),
                (None, None) => title.text_color(t.text_placeholder).child("New session"),
            };
            title
                .tooltip(Tooltip::text("Double-click to rename"))
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if ev.click_count() == 2 {
                        cx.stop_propagation();
                        this.start_rename(current_title.clone(), window, cx);
                    }
                }))
                .into_any_element()
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px_3()
            .border_b_1()
            .border_color(t.border_variant)
            .child(title)
            .children(servers)
            .children(meter)
            .when(!stats.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .font_family(mono())
                        .text_color(t.text_placeholder)
                        .child(stats.join(" · ")),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let count = self.session.items.len();
        let busy = self.session.busy;
        if count == 0 && self.session.loading() {
            if !self.session.is_running() {
                self.warm();
            }
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(t.text_placeholder)
                .child(fade_in("codex-loading", div().child("Loading the conversation…"), motion::NORMAL))
                .into_any_element();
        }
        if count == 0 {
            let project = self.session.settings_folder().to_path_buf();
            let colour = self.colour.as_deref().map(|c| t.project_colour(c)).unwrap_or(t.text_muted);
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_2()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(t.text_placeholder)
                .child(
                    div()
                        .text_size(px(22.))
                        .font_family(label_font())
                        .font_weight(FontWeight::BOLD)
                        .text_color(colour)
                        .child(project_name(&project)),
                )
                .child("Ask Codex to work on this project.")
                .into_any_element();
        }
        crate::markdown::set_streaming(busy);
        self.tick_clocks(cx);
        let revision = self.session.revision();
        let stale = self.thread.as_ref().is_none_or(|th| th.items != count || th.revision != revision);
        let rows = stale.then(|| transcript::rows(&self.session.items));
        let thread = self.thread.get_or_insert_with(Thread::new);
        if let Some(rows) = rows {
            thread.sync_rows(rows, count, revision);
        }
        let n = thread.rows.len();
        if busy && n > 0 {
            thread.list.remeasure_items(n - 1..n);
        }
        if std::mem::take(&mut thread.turn_ended) && !thread.at_latest() {
            thread.glide.stop();
            thread.follow_after = true;
        }
        if (busy || thread.follow_after) && !cx.reduce_motion() && !crate::ui::motion::reduced() {
            thread.trail(busy);
        } else if thread.follow_after && !thread.glide.is_moving() {
            thread.follow_after = false;
            thread.list.scroll_to_end();
            thread.list.set_follow_mode(gpui::FollowMode::Tail);
        }
        if thread.glide.is_moving() {
            thread.glide_frame();
            window.request_animation_frame();
        }
        let (state, width) = (thread.list.clone(), thread.width.clone());
        let at_latest = thread.at_latest();
        let uid = self.key() as usize;
        let measure = state.clone();
        let probe = canvas(
            move |bounds, window, _| {
                let w = f32::from(bounds.size.width);
                if (width.get() - w).abs() >= 0.5 {
                    width.set(w);
                    measure.remeasure();
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let bar = scrollbar::vertical(("codex-thread-bar", uid), state.clone());
        let pulse = busy.then(|| self.render_pulse(&t));
        let list_el = list(state, cx.processor(|this, ix, _, cx| this.render_item(ix, cx))).flex_1().size_full();
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .py_2()
            .child(probe)
            .child(fade_in(("codex-thread-in", uid), list_el, motion::NORMAL))
            .children(pulse)
            .child(bar)
            .when(!at_latest, |d| d.child(self.render_jump_to_latest(uid, &t, cx)))
            .into_any_element()
    }

    fn render_pulse(&self, t: &Palette) -> impl IntoElement + use<> {
        let label = self.session.pulse().map(|p| p.label("Codex"));
        let column = self.row_columns();
        let line = div()
            .flex()
            .items_center()
            .h(px(22.))
            .px_1()
            .text_xs()
            .italic()
            .text_color(t.text_placeholder)
            .children(label)
            .map(|d| match column {
                Some(c) => d.flex_none().w(px(c.prose)),
                None => d.w_full().when_some(self.column.max_prose(), |d, w| d.max_w(px(w))),
            });
        div().flex_none().w_full().flex().justify_center().px(px(ROW_PADDING)).child(line)
    }

    fn render_jump_to_latest(&self, uid: usize, t: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = ghost_button("codex-jump-to-latest", cx)
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_md()
            .text_xs()
            .text_color(t.text_muted)
            .child(icon(Icon::ArrowDown, t.text_muted).size_3())
            .child("Jump to latest")
            .occlude()
            .on_click(cx.listener(|this, _, _, cx| this.follow_tail(cx)));
        div().absolute().bottom_3().left_0().right_0().flex().justify_center().child(pop_in(
            ("codex-jump-in", uid),
            button,
            gpui::px(6.),
        ))
    }

    fn render_item(&mut self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(th) = &self.thread else { return div().into_any_element() };
        let last = row + 1 == th.rows.len();
        let (body, compact, wide) = match th.rows.get(row).cloned() {
            Some(Row::Tools(run)) => (self.render_run(&run, row, last && self.session.busy, cx), true, true),
            Some(Row::Item(ix)) => {
                let item = self.session.items.get(ix);
                let compact =
                    matches!(item, Some(Item::ToolResult { .. } | Item::Permission { .. } | Item::Thinking(_)));
                let wide = matches!(item, Some(Item::ToolResult { .. }));
                (self.render_entry(ix, row, cx), compact, wide)
            }
            None => return div().into_any_element(),
        };
        let t = theme(cx).clone();
        let body = match compact {
            true => ease_height(("codex-row-ease", row), body).into_any_element(),
            false => body,
        };
        let setting = self.column;
        let inner = match self.row_columns() {
            Some(c) => div().flex_none().w(px(c.prose)).map(|d| match wide {
                true => d.child(div().flex_none().w(px(c.tools)).child(body)),
                false => d.child(body),
            }),
            None => div().w_full().when_some(setting.max_prose(), |d, w| d.max_w(px(w))).child(body),
        };
        let el = div()
            .id(("codex-row", row))
            .w_full()
            .flex()
            .justify_center()
            .px(px(ROW_PADDING))
            .map(|d| if compact { d.py_0p5() } else { d.py_2() })
            .child(inner)
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, _| this.scrolled()));
        self.flash_row(row, el, &t)
    }

    fn render_entry(&mut self, ix: usize, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let key = self.key();
        let Some(item) = self.session.items.get(ix) else { return div().into_any_element() };
        let expanded = self.expand_tools || self.expanded.contains(&ix);
        let toggle = cx.listener(move |this, _, _, cx| {
            if !this.expanded.remove(&ix) {
                this.expanded.insert(ix);
            }
            this.remeasure_row(row);
            cx.notify();
        });
        match item {
            Item::User { text, images } => div()
                .flex()
                .flex_col()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(t.element)
                .when(!images.is_empty(), |d| d.child(self.thumbnails(("codex-user-img", ix).into(), images, 120., cx)))
                .when(!text.is_empty(), |d| match commands::parse(text) {
                    Some((name, args)) => d.child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .flex_none()
                                    .px_1p5()
                                    .rounded_md()
                                    .bg(t.active)
                                    .font_family(mono())
                                    .text_color(t.accent)
                                    .child(format!("/{name}")),
                            )
                            .when(!args.is_empty(), |d| {
                                d.child(div().flex_1().min_w_0().child(selectable(
                                    key,
                                    Spot::new(ix, 0),
                                    args.to_string(),
                                    t.text_selection,
                                )))
                            }),
                    ),
                    None => d.child(div().text_sm().child(selectable(
                        key,
                        Spot::new(ix, 0),
                        text.clone(),
                        t.text_selection,
                    ))),
                })
                .into_any_element(),
            Item::Assistant(text) => {
                let this = cx.entity().downgrade();
                let run: markdown::RunCommand = Rc::new(move |shell, command, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.run_in_terminal(Some(shell), command, window, cx)).ok();
                });
                let wide = self.row_columns().map(|c| c.tools).filter(|_| self.column.max_prose().is_some());
                div()
                    .text_sm()
                    .child(markdown::render_wide(
                        ("codex-md", ix),
                        text,
                        key,
                        ix,
                        Some(run),
                        Some(&self.session.cwd),
                        wide,
                        cx,
                    ))
                    .into_any_element()
            }
            Item::Thinking(thought) => {
                let label = div().text_xs().text_color(t.text_placeholder).child(thought.label());
                let plain = |label: gpui::Div| div().flex().items_center().h(px(22.)).px_1().child(label);
                if thought.is_live() {
                    return plain(label.italic()).into_any_element();
                }
                if thought.text.trim().is_empty() {
                    return plain(label).into_any_element();
                }
                let head = disclosure_row(("codex-thought", ix), expanded, &t).child(label).on_click(toggle);
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .when(expanded, |d| {
                        d.child(div().pl_6().pr_1().pt_1().text_sm().text_color(t.text_muted).child(selectable(
                            key,
                            Spot::new(ix, 0),
                            thought.text.clone(),
                            t.text_selection,
                        )))
                    })
                    .into_any_element()
            }
            Item::ToolUse { .. } => div().into_any_element(),
            Item::ToolResult { content, images, is_error, .. } => {
                let first: String = content.lines().next().unwrap_or("").chars().take(160).collect();
                let color = if *is_error { t.error } else { t.text_placeholder };
                let head = disclosure_row(("codex-result", ix), expanded, &t)
                    .pl_6()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono())
                            .text_xs()
                            .text_color(color)
                            .child(first),
                    )
                    .on_click(toggle);
                div()
                    .flex()
                    .flex_col()
                    .child(head)
                    .when(!images.is_empty(), |d| {
                        d.child(div().pl_6().pt_1().child(self.thumbnails(
                            ("codex-res-img", ix).into(),
                            images,
                            160.,
                            cx,
                        )))
                    })
                    .when(expanded, |d| {
                        d.child(code_box(("codex-res-body", ix).into(), content.clone(), (key, ix), &t))
                    })
                    .into_any_element()
            }
            Item::Permission { tool, input, state, .. } => permission_record_row("Codex", tool, input, state, &t),
            Item::Result { duration_ms, is_error, tools, files, .. } => {
                const MAX_CHIPS: usize = 6;
                let mut recap = vec![fmt::duration(*duration_ms)];
                if *tools > 0 {
                    recap.push(format!("{tools} tool{}", if *tools == 1 { "" } else { "s" }));
                }
                let color = if *is_error { t.error } else { t.text_placeholder };
                let cwd = self.session.cwd.clone();
                let chips = files.iter().take(MAX_CHIPS).enumerate().map(|(n, f)| {
                    let path = links::resolve(&cwd, f);
                    let cwd = cwd.clone();
                    div()
                        .id(("codex-turn-file", ix * 64 + n))
                        .flex_none()
                        .flex()
                        .items_center()
                        .h(px(18.))
                        .px_1p5()
                        .rounded_sm()
                        .bg(t.element)
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover).text_color(t.text))
                        .font_family(mono())
                        .text_size(px(11.))
                        .text_color(t.text_muted)
                        .child(fmt::file_name(f).to_string())
                        .tooltip(Tooltip::with_meta("Show its changes", path.display().to_string()))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_file_changes(cwd.clone(), path.clone(), cx)),
                        )
                });
                let more = files.len().saturating_sub(MAX_CHIPS);
                let rule = || div().flex_1().min_w(px(16.)).h(px(1.)).bg(t.border_variant);
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .text_xs()
                    .child(rule())
                    .when(*is_error, |d| {
                        d.child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(color).child("Stopped"))
                    })
                    .child(div().flex_none().text_color(color).child(recap.join(" · ")))
                    .when(!files.is_empty(), |d| {
                        d.child(div().flex().flex_wrap().gap_1().children(chips).when(more > 0, |d| {
                            d.child(div().text_color(t.text_placeholder).child(format!("+{more} more")))
                        }))
                    })
                    .child(rule())
                    .into_any_element()
            }
            Item::Shell(run) => shell_run_card(key, ix, run, &t),
            Item::Task(n) => {
                div().px_1().text_xs().text_color(t.text_muted).child(n.summary.clone()).into_any_element()
            }
            Item::Error(e) => div()
                .px_1()
                .text_sm()
                .text_color(t.error)
                .child(selectable(key, Spot::new(ix, 0), e.clone(), t.text_selection))
                .into_any_element(),
        }
    }

    pub(super) fn render_todos(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.session.todos();
        if list.is_empty() {
            return None;
        }
        let busy = self.session.busy;
        let (done, all) = todos::progress(&list);
        if !busy && done == all {
            return None;
        }
        let open = busy || self.todos_open;
        let t = theme(cx).clone();
        let header = div()
            .id("codex-todos-header")
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .text_xs()
            .text_color(t.text_placeholder)
            .when(!busy, |d| {
                d.cursor_pointer()
                    .hover(|s| s.text_color(t.text_muted))
                    .tooltip(Tooltip::text(if open { "Fold the plan" } else { "Show the plan" }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.todos_open = !this.todos_open;
                        cx.notify();
                    }))
                    .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, t.text_placeholder).size_3())
            })
            .child(format!("Plan · {done} / {all} done"));
        if !open {
            return Some(header.into_any_element());
        }
        let rows = list.iter().take(TODO_ROWS).enumerate().map(|(i, todo)| {
            let (mark, colour) = match todo.status {
                Status::InProgress if busy => {
                    (spinner(("codex-todo-spin", i), t.accent, px(12.)).into_any_element(), t.text)
                }
                Status::InProgress => (icon(Icon::Dot, t.accent).size_3().into_any_element(), t.text),
                Status::Done => (icon(Icon::Check, t.text_placeholder).size_3().into_any_element(), t.text_placeholder),
                Status::Pending => (div().size_3().flex_none().into_any_element(), t.text_muted),
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_1()
                .text_sm()
                .text_color(colour)
                .child(div().w(px(12.)).flex().flex_none().justify_center().child(mark))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(todo.status == Status::Done, |d| d.line_through())
                        .child(todo.label().to_string()),
                )
        });
        let hidden = list.len().saturating_sub(TODO_ROWS);
        let more = (hidden > 0)
            .then(|| div().px_1().pl(px(24.)).text_xs().text_color(t.text_placeholder).child(format!("{hidden} more")));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(t.border_variant)
                .bg(t.panel)
                .child(header)
                .children(rows)
                .children(more)
                .into_any_element(),
        )
    }

    pub(super) fn render_queue(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let items = self.session.queue.items();
        if items.is_empty() {
            return None;
        }
        let (busy, can_steer) = (self.session.busy, self.session.can_steer());
        let t = theme(cx).clone();
        let rows = items.iter().enumerate().map(|(i, m)| {
            let first_line = m.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
            let images = m.attachments.iter().filter_map(|a| a.preview.clone().downcast::<Image>().ok());
            div()
                .flex()
                .items_center()
                .gap_2()
                .pl_3()
                .pr_1()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(t.border_variant)
                .bg(t.panel)
                .children(images.map(|p| img(p).h(px(18.)).max_w(px(32.)).rounded_sm()))
                .child(
                    div()
                        .id(("codex-queued-edit", i))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.text_color(t.text))
                        .child(first_line)
                        .tooltip(Tooltip::with_meta("Edit in the message box", "↑ takes them all back"))
                        .on_click(cx.listener(move |this, _, _, cx| this.edit_queued(i, cx))),
                )
                .child(
                    icon_button(("codex-queued-rm", i), Icon::Close, cx)
                        .tooltip(Tooltip::text("Remove from the queue"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.session.queue.remove(i);
                            cx.notify();
                        })),
                )
        });
        let n = items.len();
        let what = if n == 1 { "1 message queued".to_string() } else { format!("{n} messages queued") };
        let when = if busy { "sent when Codex finishes or is stopped" } else { "not sent yet" };
        let keys = |mods| kynex_core::fmt::keystroke(mods, "enter", cfg!(target_os = "macos"));
        let steer = can_steer.then(|| {
            ghost_button("codex-queue-steer", cx)
                .h(px(20.))
                .text_xs()
                .text_color(t.text_muted)
                .child("Steer")
                .tooltip(Tooltip::with_meta(
                    "Send these into the turn now: Codex reads them at its next step, without stopping",
                    keys(kynex_core::fmt::Mods { alt: true, ..Default::default() }),
                ))
                .on_click(cx.listener(|this, _, _, cx| this.steer_now(cx)))
        });
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_1()
            .child(div().flex_1().text_xs().text_color(t.text_placeholder).child(format!("{what} · {when}")))
            .children(steer)
            .child(
                ghost_button("codex-queue-now", cx)
                    .h(px(20.))
                    .text_xs()
                    .text_color(t.text_muted)
                    .child("Send now")
                    .tooltip(Tooltip::with_meta(
                        if busy { "Stop Codex and send these right away" } else { "Send these now" },
                        keys(kynex_core::fmt::Mods { control: true, ..Default::default() }),
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.send_queue_now(cx))),
            );
        Some(div().flex().flex_col().gap_1().child(header).children(rows).into_any_element())
    }

    pub(super) fn thumbnails(
        &self,
        id: ElementId,
        images: &[Preview],
        max_h: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = theme(cx).clone();
        let thumbs = images.iter().enumerate().filter_map(|(n, p)| {
            let image = p.clone().downcast::<Image>().ok()?;
            let sized = match image_size_of(&image) {
                Some(size) => {
                    let (w, h) = attach::fit(size, max_h * 2., max_h);
                    img(image.clone()).w(px(w)).h(px(h))
                }
                None => img(image.clone()).max_h(px(max_h)).max_w(px(max_h * 2.)),
            };
            let open = cx.listener(move |this, _, window, cx| this.open_image(image.clone(), window, cx));
            Some(
                div()
                    .id(n)
                    .rounded_md()
                    .border_1()
                    .border_color(t.border_variant)
                    .overflow_hidden()
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .tooltip(Tooltip::text("Click to view"))
                    .child(sized)
                    .on_click(open),
            )
        });
        div().id(id).flex().flex_wrap().gap_2().children(thumbs)
    }

    pub(super) fn open_image(&mut self, image: Arc<Image>, window: &mut Window, cx: &mut Context<Self>) {
        let viewer = cx.new(|cx| ImageViewer::new(image, window, cx));
        cx.subscribe_in(&viewer, window, |this, _, _: &DismissEvent, window, cx| this.close_image(window, cx)).detach();
        self.viewer = Some(viewer);
        cx.notify();
    }

    pub(super) fn close_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn render_image_viewer(&self, window: &Window) -> Option<AnyElement> {
        let viewer = self.viewer.clone()?;
        let id = ("codex-viewer-in", viewer.entity_id().as_u64() as usize);
        let size = window.viewport_size();
        let cover = div().w(size.width).h(size.height).child(viewer);
        let over =
            anchored().position(gpui::point(gpui::px(0.), gpui::px(0.))).child(fade(id, cover, motion::QUICK, None));
        Some(deferred(over).with_priority(2).into_any_element())
    }

    pub(super) fn follow_tail(&mut self, cx: &mut Context<Self>) {
        let reduce = cx.reduce_motion() || crate::ui::motion::reduced();
        if let Some(th) = self.thread.as_mut()
            && th.follow_tail(reduce)
        {
            cx.notify();
        }
    }

    pub(super) fn scroll_keys(&mut self, by: Scroll, cx: &mut Context<Self>) {
        if self.viewer.is_some() {
            return cx.propagate();
        }
        if by == Scroll::Bottom {
            return self.follow_tail(cx);
        }
        let reduce = cx.reduce_motion();
        let Some(th) = self.thread.as_mut() else { return cx.propagate() };
        th.scroll_by_key(by, reduce);
        cx.notify();
    }

    pub(super) fn turn_ended(&mut self) {
        if let Some(th) = self.thread.as_mut() {
            th.turn_ended = true;
        }
    }

    pub(super) fn scrolled(&mut self) {
        if let Some(th) = self.thread.as_mut() {
            th.glide.stop();
            th.follow_after = false;
        }
    }

    pub(super) fn remeasure_row(&self, row: usize) {
        if let Some(th) = &self.thread {
            th.list.remeasure_items(row..row + 1);
        }
    }

    pub(super) fn row_columns(&self) -> Option<kynex_core::claude::column::Columns> {
        self.thread.as_ref()?.columns(self.column, self.zoom)
    }
}
