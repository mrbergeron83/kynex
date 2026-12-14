//! The tree lives in the Agents pane. Child selection never mounts a chat
//! pane, switches the parent session, or creates an independent agent.

use std::collections::HashSet;
use std::time::Duration;

use gpui::{AnyElement, Context, Entity, ScrollHandle, div, prelude::*};
use kynex_core::codex::session::subagents::{Entry, Status, Subagent};
use kynex_core::fmt;

use super::{ChatView, KynexApp};
use crate::app::agent_cli::AgentId;
use crate::chat_ui::widgets::tool_preview;
use crate::codex_pane::CodexPane;
use crate::theme::{mono, theme};
use crate::ui::selectable::{Spot, selectable};
use crate::ui::{Icon, Lamp, Tooltip, ghost_button, icon, icon_button, lamp, px, scrollbar};

type Node = (AgentId, String);

#[derive(Default)]
pub(in crate::app) struct SubagentUi {
    collapsed: HashSet<Node>,
    selected: Option<Node>,
    expanded: HashSet<String>,
    scroll: ScrollHandle,
    ticking: bool,
}

impl SubagentUi {
    pub(super) fn inspecting(&self, id: AgentId) -> bool {
        self.selected.as_ref().is_some_and(|(owner, _)| *owner == id)
    }
}

impl KynexApp {
    fn codex_owner(&self, id: AgentId) -> Option<Entity<CodexPane>> {
        let ChatView::Codex(view) = &self.claude_chats.get(&id)?.view else { return None };
        Some(view.clone())
    }

    fn inspect_child(&mut self, key: Node, older: bool, cx: &mut Context<Self>) {
        let Some(view) = self.codex_owner(key.0) else { return };
        view.update(cx, |pane, _| pane.session.inspect_subagent(&key.1, older));
        if self.subagent_ui.selected.as_ref() != Some(&key) {
            self.subagent_ui.scroll = ScrollHandle::new();
            self.subagent_ui.expanded.clear();
            self.subagent_ui.selected = Some(key);
        }
        cx.notify();
    }

    fn branch_toggle(&self, key: Node, cx: &Context<Self>) -> AnyElement {
        let folded = self.subagent_ui.collapsed.contains(&key);
        let chevron = if folded { Icon::ChevronRight } else { Icon::ChevronDown };
        icon_button(format!("branch-{}-{}", key.0, key.1), chevron, cx)
            .size(px(19.))
            .tooltip(Tooltip::text(if folded { "Expand subagents" } else { "Collapse subagents" }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.subagent_ui.collapsed.remove(&key) {
                    this.subagent_ui.collapsed.insert(key.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn agent_tree(&mut self, id: AgentId, parent: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = self.codex_owner(id) else { return parent };
        let tree = &view.read(cx).session.subagents;
        if tree.is_empty() {
            return parent;
        }
        if tree.running() && !self.subagent_ui.ticking {
            self.subagent_ui.ticking = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                this.update(cx, |this, cx| {
                    this.subagent_ui.ticking = false;
                    if this.agents_pane_open() {
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        let tree = &view.read(cx).session.subagents;
        let t = theme(cx);
        let root = (id, String::new());
        let folded = self.subagent_ui.collapsed.contains(&root);
        let head = div()
            .flex()
            .items_center()
            .child(self.branch_toggle(root, cx))
            .child(div().flex_1().min_w_0().child(parent))
            .when(folded, |d| {
                d.child(div().mr_2().text_xs().text_color(t.text_muted).child(format!(
                    "{} {}",
                    tree.len(),
                    if tree.len() == 1 { "agent" } else { "agents" }
                )))
            });
        if folded {
            return head.into_any_element();
        }
        let mut children = div().ml_2().pl_1().border_l_1().border_color(t.border_variant).flex().flex_col();
        for (depth, child, branch) in tree.tree(|thread| self.subagent_ui.collapsed.contains(&(id, thread.into()))) {
            let key = (id, child.id.clone());
            children = children.child(self.child_row(key, child, depth, branch, cx));
        }
        div().flex().flex_col().child(head).child(children).into_any_element()
    }

    fn child_row(&self, key: Node, child: &Subagent, depth: usize, branch: bool, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        let (state, color) = match child.status() {
            Status::Waiting => (Lamp::NeedsYou, t.warning),
            Status::Working => (Lamp::Working, t.text_muted),
            Status::Completed => (Lamp::Done, t.text_muted),
            Status::Interrupted => (Lamp::Idle, t.text_placeholder),
            Status::Failed => (Lamp::Idle, t.error),
        };
        let selected = self.subagent_ui.selected.as_ref() == Some(&key);
        let tip = child.description();
        let hover = t.hover;
        div()
            .flex()
            .items_center()
            .pl(px(14. * depth.min(8) as f32))
            .child(if branch {
                self.branch_toggle(key.clone(), cx)
            } else {
                div().flex_none().w(px(19.)).into_any_element()
            })
            .child(
                div()
                    .id(format!("child-{}-{}", key.0, child.id))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .when(selected, |d| d.bg(t.active))
                    .child(lamp(format!("child-lamp-{}-{}", key.0, child.id), state, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_sm().text_color(t.text).child(tool_preview(child.name())))
                            .child(div().truncate().text_xs().text_color(color).child(child.activity())),
                    )
                    .child(
                        div().flex_none().text_xs().text_color(t.text_placeholder).child(fmt::elapsed(child.elapsed())),
                    )
                    .when(!tip.is_empty(), |d| d.tooltip(Tooltip::text(tip)))
                    .on_click(cx.listener(move |this, _, _, cx| this.inspect_child(key.clone(), false, cx))),
            )
    }

    pub(super) fn subagent_inspector(&mut self, cx: &Context<Self>) -> Option<AnyElement> {
        let key = self.subagent_ui.selected.clone()?;
        let view = self.codex_owner(key.0);
        let Some(child) = view.as_ref().and_then(|v| v.read(cx).session.subagents.get(&key.1)) else {
            self.subagent_ui.selected = None;
            return None;
        };
        let t = theme(cx);
        let log = &child.transcript;
        let parent = key.0;
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_y_1()
            .border_color(t.border_variant)
            .bg(t.panel)
            .child(icon(Icon::Bot, t.text_muted).size_4())
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(t.text).child(tool_preview(child.name())))
            .child(div().text_xs().text_color(t.text_placeholder).child("Read-only"))
            .child(
                icon_button("child-parent", Icon::ArrowUp, cx)
                    .tooltip(Tooltip::text("Go to parent chat"))
                    .on_click(cx.listener(move |this, _, window, cx| this.go_to_agent(parent, window, cx))),
            )
            .child(icon_button("child-close", Icon::Close, cx).tooltip(Tooltip::text("Close transcript")).on_click(
                cx.listener(|this, _, _, cx| {
                    this.subagent_ui.selected = None;
                    cx.notify();
                }),
            ));
        let scroll = self.subagent_ui.scroll.clone();
        if scroll.max_offset().y + scroll.offset().y <= gpui::px(3.) {
            scroll.scroll_to_bottom();
        }
        let area = div()
            .id("child-history")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .px_3()
            .py_2()
            .text_xs()
            .text_color(t.text_muted)
            .when(log.loading(), |d| d.child("Loading history…"))
            .when_some(log.error.clone(), |d, error| d.child(div().text_color(t.warning).child(error)))
            .when(!log.loading() && (log.has_older() || log.error.is_some()), |d| {
                d.child(
                    ghost_button("child-older", cx)
                        .text_xs()
                        .child(if log.error.is_some() { "Retry" } else { "Load earlier activity" })
                        .on_click(cx.listener(move |this, _, _, cx| this.inspect_child(key.clone(), true, cx))),
                )
            })
            .when(!log.loading() && log.error.is_none() && log.entries.is_empty(), |d| d.child("No messages yet"))
            .children(log.entries.iter().enumerate().map(|(i, entry)| self.child_entry(child.uid, i, entry, cx)));
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(head)
                .child(scrollbar::vertical_over("child-history-bar", scroll, area, |d| d.flex_1().min_h_0()))
                .into_any_element(),
        )
    }

    fn child_entry(&self, group: u64, i: usize, entry: &Entry, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        let tool = !matches!(entry.label, "Reply" | "Task" | "Plan" | "Review");
        let open = self.subagent_ui.expanded.contains(&entry.id);
        let color = if entry.failed {
            t.error
        } else if entry.label == "Task" {
            t.accent
        } else {
            t.text_muted
        };
        let body = div().py_1().text_color(color);
        if tool {
            let id = entry.id.clone();
            let hover = t.hover;
            let head = div()
                .id(("child-entry", i))
                .flex()
                .items_center()
                .gap_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }, color).size_3())
                .child(entry.label)
                .child(div().flex_1().min_w_0().truncate().font_family(mono()).child(tool_preview(&entry.text)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.subagent_ui.expanded.remove(&id) {
                        this.subagent_ui.expanded.insert(id.clone());
                    }
                    cx.notify();
                }));
            return body.child(head).when(open, |d| {
                let text = if entry.output.is_empty() {
                    entry.text.clone()
                } else {
                    format!("{}\n{}", entry.text, entry.output)
                };
                d.child(div().mt_1().p_2().rounded_md().bg(t.element).font_family(mono()).child(selectable(
                    group,
                    Spot::new(i, 0),
                    text,
                    t.text_selection,
                )))
            });
        }
        body.child(div().text_xs().child(entry.label)).child(div().text_sm().text_color(t.text).child(selectable(
            group,
            Spot::new(i, 0),
            entry.text.clone(),
            t.text_selection,
        )))
    }
}
