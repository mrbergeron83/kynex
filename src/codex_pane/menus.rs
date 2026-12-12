//! Popup menus for [`CodexPane`]: Model, Reasoning Effort, Reasoning Summary,
//! Sandbox & Approval Mode, Built-in Code Review, and `#` Memory (`AGENTS.md`).

use std::path::PathBuf;

use gpui::{Anchor, AnyElement, Context, Focusable, Pixels, Point, SharedString, anchored, deferred, div, prelude::*};
use kynex_core::claude::input::input_mode::{InputMode, Submit};
use kynex_core::claude::input::memory::{self, Target};
use kynex_core::codex::app_server::ReviewTarget;
use kynex_core::project::Mode;
use kynex_core::toasts::Toast;

use super::CodexPane;
use super::options_bar::{sandbox_mode_label, summary_name};
use crate::theme::theme;
use crate::ui::motion::pop;
use crate::ui::{Tooltip, menu_item, popover, px};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Menu {
    Model,
    Mode,
    Effort,
    Summary,
    Review,
    Memory,
}

#[derive(Clone)]
pub struct OpenMenu {
    which: Menu,
    at: Point<Pixels>,
    anchor: Anchor,
}

impl CodexPane {
    pub(super) fn open_menu(&mut self, which: Menu, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.open_menu_at(which, at, Anchor::BottomLeft, cx);
    }

    pub(super) fn open_menu_at(&mut self, which: Menu, at: Point<Pixels>, anchor: Anchor, cx: &mut Context<Self>) {
        self.menu = if self.menu.as_ref().is_some_and(|m| m.which == which) {
            None
        } else {
            Some(OpenMenu { which, at, anchor })
        };
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    fn model_scope(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let own = self.session_model().is_some();
        let current = self.active_model();
        let hover = t.hover;
        let scope = |n: usize, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let pin = (n == 1).then(|| current.clone());
            div()
                .id(("codex-model-scope", n))
                .flex_1()
                .flex()
                .justify_center()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .text_color(if on { t.text } else { t.text_muted })
                .when(on, |d| d.bg(t.active))
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_session_model(pin.clone(), cx)))
        };
        div()
            .flex()
            .gap_1()
            .p_0p5()
            .mb_1()
            .rounded_md()
            .border_1()
            .border_color(t.border_variant)
            .child(scope(0, "This project", !own, cx))
            .child(scope(1, "This session", own, cx))
            .into_any_element()
    }

    fn mode_items(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.session.mode;
        let bypass = self.session.can_bypass();
        Mode::choices(bypass)
            .into_iter()
            .enumerate()
            .map(|(n, m)| {
                menu_item(("codex-mode", n), sandbox_mode_label(m), current == m, cx)
                    .h_auto()
                    .py_1()
                    .child(div())
                    .tooltip(Tooltip::text(m.help()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session.set_mode(m);
                        this.menu = None;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn summary_items(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.settings.codex_summary.clone();
        const LEVELS: [(&str, &str); 5] = [
            ("", "Use model's default reasoning summary"),
            ("auto", "Let Codex choose summary detail"),
            ("concise", "Short high-level reasoning summary"),
            ("detailed", "Full step-by-step reasoning summary"),
            ("none", "Hide reasoning summaries"),
        ];
        LEVELS
            .into_iter()
            .enumerate()
            .map(|(n, (id, tip))| {
                menu_item(("codex-summary", n), summary_name(id), current == id, cx)
                    .tooltip(Tooltip::text(tip))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.set_summary(id.to_string(), cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn review_items(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.session.busy;
        let entries: [(&str, &str, Option<ReviewTarget>); 4] = [
            (
                "Uncommitted changes",
                "Review staged, unstaged, and untracked changes in this workspace",
                Some(ReviewTarget::UncommittedChanges),
            ),
            (
                "Against main",
                "Review changes relative to the main branch",
                Some(ReviewTarget::BaseBranch("main".into())),
            ),
            (
                "Against master",
                "Review changes relative to the master branch",
                Some(ReviewTarget::BaseBranch("master".into())),
            ),
            ("Custom instructions…", "Type `/review <instructions>` in the composer", None),
        ];
        entries
            .into_iter()
            .enumerate()
            .map(|(n, (label, tip, target))| {
                menu_item(("codex-review", n), label, false, cx)
                    .tooltip(Tooltip::text(if busy { "Wait for the current turn to finish" } else { tip }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        match &target {
                            Some(t) => this.start_review(t.clone(), cx),
                            None => {
                                this.composer.update(cx, |c, cx| c.set_text("/review ", cx));
                                this.composer.read(cx).focus_handle(cx).focus(window, cx);
                                cx.notify();
                            }
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn memory_items(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let folder = self.session.cwd.clone();
        Target::ALL
            .into_iter()
            .enumerate()
            .map(|(n, target)| {
                let path = target.codex_file(&folder).unwrap_or_default();
                let folder = folder.clone();
                menu_item(("codex-memory", n), target.label(), false, cx)
                    .tooltip(Tooltip::text(path.display().to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.remember(target, folder.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn remember(&mut self, target: Target, folder: PathBuf, cx: &mut Context<Self>) {
        let raw = self.composer.read(cx).text().to_string();
        let (_, Submit::Memory(note)) = self.take_submit(&raw) else { return };
        self.remember_sent(&InputMode::Memory.prefixed(&note), cx);
        let task = cx.background_spawn(async move { memory::add_codex(target, &folder, &note) });
        cx.spawn(async move |this, cx| {
            let added = task.await;
            this.update(cx, |this, cx| {
                match added {
                    Ok(path) => {
                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        this.toast(Toast::success(format!("Added to {name}")).detail(path.display().to_string()), cx);
                        if this.composer.read(cx).text() == raw {
                            this.composer.update(cx, |c, cx| c.set_text("", cx));
                            this.reset_input_mode();
                        }
                    }
                    Err(e) => this.toast(Toast::error(e), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.menu.as_ref()?;
        let (which, at, anchor) = (open.which, open.at, open.anchor);
        let items: Vec<AnyElement> = match which {
            Menu::Model => {
                let mut items = vec![self.model_scope(cx)];
                items.extend(self.model_items(cx));
                items
            }
            Menu::Mode => self.mode_items(cx),
            Menu::Effort => self.effort_items(cx),
            Menu::Summary => self.summary_items(cx),
            Menu::Review => self.review_items(cx),
            Menu::Memory => self.memory_items(cx),
        };
        let min_w = match which {
            Menu::Model => 300.,
            Menu::Mode | Menu::Review => 240.,
            _ => 200.,
        };
        let y_shift = if anchor == Anchor::TopLeft { gpui::px(4.) } else { gpui::px(-4.) };
        Some(
            deferred(
                anchored().position(at).anchor(anchor).snap_to_window_with_margin(gpui::px(8.)).child(pop(
                    SharedString::from(format!("codex-menu-in-{which:?}")),
                    popover(cx)
                        .min_w(px(min_w))
                        .occlude()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            cx.notify();
                        }))
                        .children(items),
                    y_shift,
                    None,
                )),
            )
            .into_any_element(),
        )
    }
}
