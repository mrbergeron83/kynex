//! Codex composer: message input, clipboard image paste, drag-drop & `@image` attachment chips,
//! model / reasoning-effort / mode pickers, `!` shell mode, `#` AGENTS.md memory, and `?` shortcuts.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, ClickEvent, Context, ExternalPaths, Focusable, FontWeight, Image, ImageFormat, KeyDownEvent,
    MouseButton, PathPromptOptions, Window, canvas, deferred, div, img, prelude::*,
};
use kynex_core::claude::attach::{is_image, prepare_image};
use kynex_core::claude::input::input_mode::{InputMode, Submit};
use kynex_core::claude::input::shell;
use kynex_core::claude::session::Attachment;
use kynex_core::codex::app_server::ReviewTarget;
use kynex_core::project::Mode;
use kynex_core::toasts::Toast;

use super::menus::Menu;
use super::state::SettingsPage;
use super::{CodexChatEvent, CodexPane, models};
use crate::app::keys::Interrupt;
use crate::chat_ui::keys::CycleMode;
use crate::chat_ui::mode_colour;
use crate::chat_ui::widgets::{composer_shortcuts_list, mode_badge_view};
use crate::theme::{mono, theme};
use crate::ui::completions::completions;
use crate::ui::ease_height::ease_height;
use crate::ui::input::Mark;
use crate::ui::motion::{self, fade, fade_in, pop};
use crate::ui::{Icon, Tooltip, ghost_button, icon, icon_button, input, popover, px, spinner};

impl CodexPane {
    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.composer.read(cx).text().to_string();
        self.slash.dismissed = None;
        self.mentions.dismissed = None;
        self.last_esc = None;
        let text = match self.take_submit(&raw) {
            (_, Submit::Send(text)) => text,
            (mode, Submit::Shell(command)) => {
                self.remember_sent(&mode.prefixed(&command), cx);
                return self.run_shell(command, cx);
            }
            (_, Submit::Memory(_)) => return self.open_menu_at_composer(Menu::Memory, cx),
            (_, Submit::Nothing) => return,
        };
        self.remember_sent(&text, cx);
        if self.attachments.is_empty() && self.run_command(&text, window, cx) {
            self.composer.update(cx, |c, cx| c.set_text("", cx));
            self.reset_input_mode();
            return;
        }
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        if self.session.busy {
            return self.queue_message(text, cx);
        }
        let atts = std::mem::take(&mut self.attachments);
        let model = self.active_model();
        self.session.use_model(model);
        self.session.send(text, atts);
        self.composer.update(cx, |c, cx| c.set_text("", cx));
        self.reset_input_mode();
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }

    pub(super) fn compact(&mut self, cx: &mut Context<Self>) {
        if !self.session.busy && !self.session.compact() {
            self.toast(Toast::info("Start a conversation before compacting."), cx);
        }
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }

    pub(super) fn start_review(&mut self, target: ReviewTarget, cx: &mut Context<Self>) {
        if self.session.busy {
            self.toast(Toast::info("Wait for the current turn to finish before starting a review."), cx);
            return;
        }
        let model = self.active_model();
        self.session.use_model(model);
        self.session.start_review(target);
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }

    pub(super) fn accept_prediction(&mut self, cx: &mut Context<Self>) -> bool {
        if self.input_mode != InputMode::Prompt || !self.composer.read(cx).text().is_empty() {
            return false;
        }
        let Some(pred) = self.session.take_prediction() else { return false };
        self.composer.update(cx, |c, cx| c.set_text(pred, cx));
        cx.notify();
        true
    }

    fn render_guardian_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme(cx).clone();
        if self.session.guardian_reviewing {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(t.warning.opacity(0.4))
                    .bg(t.warning.opacity(0.08))
                    .child(spinner("codex-guardian-spin", t.warning, px(12.)))
                    .child(icon(Icon::Shield, t.warning).size_3())
                    .child(div().text_xs().text_color(t.text_muted).child("Guardian is reviewing this action…"))
                    .into_any_element(),
            );
        }
        let denial = self.session.guardian_denial.as_ref()?;
        let risk = denial.risk_level.clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(t.warning.opacity(0.5))
                .bg(t.warning.opacity(0.1))
                .child(icon(Icon::Shield, t.warning).size_4().flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .truncate()
                                        .child(format!("Guardian blocked: {}", denial.summary)),
                                )
                                .when_some(risk, |d, r| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .px_1p5()
                                            .rounded_sm()
                                            .bg(t.warning.opacity(0.2))
                                            .text_xs()
                                            .font_family(mono())
                                            .text_color(t.warning)
                                            .child(r),
                                    )
                                }),
                        )
                        .child(div().text_xs().text_color(t.text_muted).child(denial.rationale.clone())),
                )
                .child(
                    ghost_button("codex-guardian-approve", cx)
                        .h(px(24.))
                        .px_2()
                        .bg(t.warning.opacity(0.18))
                        .text_color(t.text)
                        .font_weight(FontWeight::MEDIUM)
                        .child("Approve & continue")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.session.approve_guardian_denied() {
                                this.follow_tail(cx);
                                this.sync(cx);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    icon_button("codex-guardian-dismiss", Icon::Close, cx)
                        .size(px(22.))
                        .tooltip(Tooltip::text("Dismiss"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.dismiss_guardian_denial();
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn run_shell(&mut self, command: String, cx: &mut Context<Self>) {
        let cwd = self.session.cwd.clone();
        let id = self.session.start_shell(command.clone());
        let task = cx.background_spawn(async move { shell::run(&cwd, &command) });
        cx.spawn(async move |this, cx| {
            let output = task.await;
            this.update(cx, |this, cx| {
                this.session.finish_shell(id, output);
                this.follow_tail(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.composer.update(cx, |c, cx| c.set_text("", cx));
        self.reset_input_mode();
        self.follow_tail(cx);
        cx.notify();
    }

    pub(super) fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).text().to_string();
        let prev = std::mem::replace(&mut self.last_text, text.clone());
        if prev == text {
            return;
        }
        if let Some(switch) = self.input_mode.on_change(&prev, &text, true) {
            self.input_mode = switch.mode;
            self.last_text = switch.text.clone();
            self.composer.update(cx, |c, cx| c.set_text(switch.text, cx));
        }
        cx.notify();
    }

    fn leave_input_mode(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.composer.read(cx).text().to_string();
        match self.input_mode.on_backspace(&text) {
            Some(mode) => {
                self.input_mode = mode;
                cx.notify();
                true
            }
            None => false,
        }
    }

    pub(super) fn reset_input_mode(&mut self) {
        self.input_mode = InputMode::Prompt;
        self.last_text.clear();
        self.pastes.clear();
    }

    pub(super) fn take_submit(&self, raw: &str) -> (InputMode, Submit) {
        let (mode, text) = match self.input_mode {
            InputMode::Prompt => match InputMode::Prompt.on_change("", raw.trim_start(), true) {
                Some(s) if s.mode != InputMode::Shortcuts => (s.mode, s.text),
                _ => (InputMode::Prompt, raw.to_string()),
            },
            mode => (mode, raw.to_string()),
        };
        (mode, mode.submit(&self.pastes.expand(&text)))
    }

    pub(super) fn fold_paste(&mut self, text: String, cx: &mut Context<Self>) {
        let chip = self.pastes.fold(text);
        self.composer.update(cx, |c, cx| c.insert(&chip, cx));
    }

    pub(super) fn expand_chip(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).text().to_string();
        let Some(chip) = self.pastes.chips(&text).into_iter().find(|c| c.range == range) else { return };
        let Some(paste) = self.pastes.text(chip.id).map(str::to_string) else { return };
        self.composer.update(cx, |c, cx| c.replace(range, &paste, cx));
    }

    fn mark_composer(&mut self, cx: &mut Context<Self>) {
        let t = theme(cx).clone();
        let text = self.composer.read(cx).text().to_string();
        let marks: Vec<Mark> = self
            .pastes
            .chips(&text)
            .into_iter()
            .map(|c| Mark { range: c.range, color: t.accent, background: Some(t.active), atomic: true })
            .collect();
        self.composer.update(cx, |c, cx| c.set_marks(marks, cx));
    }

    fn queue_message(&mut self, text: String, cx: &mut Context<Self>) {
        let atts = std::mem::take(&mut self.attachments);
        self.session.queue.push(text, atts);
        self.composer.update(cx, |c, cx| c.set_text("", cx));
        self.reset_input_mode();
        cx.notify();
    }

    fn take_queued_text(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let raw = self.composer.read(cx).text().to_string();
        let text = match self.take_submit(&raw) {
            (_, Submit::Send(text)) => text,
            (mode, Submit::Shell(command)) => {
                self.remember_sent(&mode.prefixed(&command), cx);
                self.run_shell(command, cx);
                return None;
            }
            (_, Submit::Memory(_)) => {
                self.open_menu_at_composer(Menu::Memory, cx);
                return None;
            }
            (_, Submit::Nothing) => String::new(),
        };
        self.remember_sent(&text, cx);
        if !text.is_empty() || !self.attachments.is_empty() {
            self.queue_message(text.clone(), cx);
        }
        Some(text)
    }

    pub(super) fn send_queue_now(&mut self, cx: &mut Context<Self>) {
        if self.take_queued_text(cx).is_none() {
            return;
        }
        let model = self.active_model();
        self.session.use_model(model);
        self.session.send_queue_now();
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }

    pub(super) fn steer_now(&mut self, cx: &mut Context<Self>) {
        if self.take_queued_text(cx).is_none() {
            return;
        }
        let model = self.active_model();
        if !self.session.busy {
            self.session.use_model(model);
        }
        self.session.steer_queue();
        self.follow_tail(cx);
        self.sync(cx);
        cx.notify();
    }

    pub(super) fn edit_queued(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = self.session.queue.remove(i) else { return };
        self.take_back_queued(m, cx);
    }

    pub(super) fn take_back_queue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.session.queue.take_all() else { return false };
        self.take_back_queued(m, cx);
        true
    }

    fn take_back_queued(&mut self, m: kynex_core::claude::queue::Queued, cx: &mut Context<Self>) {
        let raw = self.composer.read(cx).text().to_string();
        let current = self.input_mode.prefixed(&self.pastes.expand(&raw));
        self.reset_input_mode();
        let text = if current.trim().is_empty() { m.text } else { format!("{}\n\n{current}", m.text) };
        self.composer.update(cx, |c, cx| c.set_text(text, cx));
        self.attachments.splice(0..0, m.attachments);
        cx.notify();
    }

    fn attach_files(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update(cx, |this, cx| {
                    for p in paths {
                        this.drop_path(p, cx);
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn drop_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if is_image(&path) && !path.is_dir() {
            self.attach_image_file(path, cx);
        } else {
            self.composer.update(cx, |c, cx| {
                let mut text = c.text().to_string();
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                }
                text.push_str(&path.display().to_string());
                c.set_text(text, cx);
            });
        }
    }

    pub(super) fn attach_image_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self
            .attachments
            .iter()
            .any(|a| a.path.as_deref().is_some_and(|p| kynex_core::workspace::same_folder(p, &path)))
        {
            return;
        }
        match std::fs::read(&path) {
            Ok(bytes) => self.attach_bytes_with_path(&bytes, Some(path), cx),
            Err(e) => {
                self.toast(Toast::error(format!("Couldn't read image {}: {e}", path.display())), cx);
                cx.notify();
            }
        }
    }

    pub(super) fn on_drop(&mut self, paths: &ExternalPaths, _window: &mut Window, cx: &mut Context<Self>) {
        for p in paths.paths() {
            self.drop_path(p.clone(), cx);
        }
        cx.notify();
    }

    pub(super) fn attach_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.attach_bytes_with_path(bytes, None, cx);
    }

    fn attach_bytes_with_path(&mut self, bytes: &[u8], path: Option<PathBuf>, cx: &mut Context<Self>) {
        match prepare_image(bytes) {
            Ok(png) => self.attachments.push(Attachment {
                media_type: "image/png".into(),
                base64: png.base64,
                preview: Arc::new(Image::from_bytes(ImageFormat::Png, png.bytes)),
                path,
            }),
            Err(e) => self.toast(Toast::error(e), cx),
        }
        cx.notify();
    }

    fn render_shortcuts_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let rows = composer_shortcuts_list("Codex", "AGENTS.md", false).into_iter().map(|(keys, what)| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_0p5()
                .child(div().w(px(110.)).flex_none().font_family(mono()).text_xs().text_color(t.text).child(keys))
                .child(div().text_xs().text_color(t.text_muted).child(what))
        });
        let (left, right): (Vec<_>, Vec<_>) = rows.enumerate().partition(|(n, _)| n % 2 == 0);
        let column =
            |rows: Vec<(usize, gpui::Div)>| div().flex_1().flex().flex_col().children(rows.into_iter().map(|r| r.1));
        let hover = t.hover;
        popover(cx)
            .p_3()
            .gap_2()
            .child(div().flex().gap_6().child(column(left)).child(column(right)))
            .child(
                div()
                    .id("codex-shortcuts-all")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .rounded_md()
                    .text_xs()
                    .text_color(t.accent)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child("All shortcuts in Settings → Keyboard")
                    .child(icon(Icon::ChevronRight, t.accent).size_3())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.input_mode = InputMode::Prompt;
                        cx.emit(CodexChatEvent::OpenSettings(SettingsPage::Keyboard));
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    pub(super) fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx).clone();
        let queued = self.render_queue(cx);
        let todos = self.render_todos(cx);
        let guardian = self.render_guardian_banner(cx);
        let questions = self.render_async_questions(window, cx);
        self.slash.shown = None;
        let popup = match () {
            _ if self.prompt.is_some() => None,
            _ if self.input_mode == InputMode::Shortcuts => Some(self.render_shortcuts_card(cx)),
            _ if self.rewinding() => self.render_rewind(cx),
            _ if self.history_searching() => self.render_history_search(cx),
            _ => self.render_slash(cx).or_else(|| self.render_mentions(cx)),
        };
        let slash = self.slash.shown.clone();
        let slash_leaving = self.slash_exit.track(slash.as_ref(), window, cx);
        let (popup, popup_leaving) = match (popup, slash_leaving) {
            (Some(p), _) => (Some(p), None),
            (None, Some(((items, selected), t))) => {
                let list = completions(&items, selected, "", cx, |_, _, _| {});
                (Some(list.w_full().max_w(px(560.)).into_any_element()), Some(t))
            }
            (None, None) => (None, None),
        };
        let prompt = self.prompt.as_ref().map(|p| p.view.clone());
        let prompt_out = self.prompt_exit.track(prompt.as_ref(), window, cx).map(|(view, gone)| {
            let layer = div().absolute().inset_0().p_3().rounded_lg().overflow_hidden().bg(t.panel).child(view);
            fade("codex-prompt-out", layer, motion::QUICK, Some(gone))
        });
        self.mark_composer(cx);
        let this = cx.entity().downgrade();
        let bypass = self.session.mode == Mode::Bypass;
        let colour = if bypass {
            Some(t.error)
        } else {
            mode_colour(self.input_mode, &t).or_else(|| self.colour.as_deref().map(|c| t.project_colour(c)))
        };
        let max_prose = self.column.max_prose();
        let shell = |child: AnyElement, focused: bool, needs_you: bool| {
            div().flex_none().w_full().min_w_0().flex().justify_center().px_4().pb_3().pt_1().child(
                div()
                    .w_full()
                    .min_w_0()
                    .when_some(max_prose, |d, w| d.max_w(px(w)))
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(guardian)
                    .children(todos)
                    .children(queued)
                    .children(questions)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .min_w_0()
                            .child(
                                canvas(
                                    move |bounds, _, cx| {
                                        this.update(cx, |this, _| this.slash.composer = Some(bounds)).ok();
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full(),
                            )
                            .when_some(popup, |d, popup| {
                                d.child(deferred(pop(
                                    "codex-popup-in",
                                    div().absolute().bottom_full().left_0().w_full().pb_1().occlude().child(popup),
                                    gpui::px(4.),
                                    popup_leaving,
                                )))
                            })
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(match colour {
                                _ if needs_you => t.warning,
                                Some(c) if focused => c,
                                Some(c) => c.opacity(0.5),
                                None if focused => t.border_focused,
                                None => t.border,
                            })
                            .bg(t.panel)
                            .shadow_sm()
                            .child(ease_height("codex-composer-ease", child))
                            .children(prompt_out),
                    ),
            )
        };
        if let Some(p) = &self.prompt {
            let focused = p.view.read(cx).focus_handle(cx).contains_focused(window, cx);
            let id = ("codex-prompt-in", p.view.entity_id().as_u64() as usize);
            let view = fade_in(id, div().child(p.view.clone()), motion::QUICK);
            return shell(view.into_any_element(), focused, true);
        }

        models::fetch_models(cx);
        let busy = self.session.busy;
        let mode = self.session.mode;
        let model_label = self.active_model_name();
        let own_model = self.session_model().is_some();
        let effort_label = if self.settings.codex_effort.is_empty() {
            "Effort".to_string()
        } else {
            models::effort_name(&self.settings.codex_effort)
        };
        let fast = self.settings.codex_fast;
        let chip_tip = if own_model {
            "Model pinned to this session; applies from the next turn"
        } else {
            "Model for this project's Codex sessions; applies from the next turn"
        };
        let mode_color = match mode {
            Mode::Plan => t.info,
            Mode::Bypass => t.error,
            Mode::Auto => t.accent,
            _ => t.text_muted,
        };
        let is_empty = self.composer.read(cx).text().is_empty();
        let prediction =
            (self.input_mode == InputMode::Prompt && is_empty).then(|| self.session.prediction.clone()).flatten();
        let placeholder: String = if self.input_mode != InputMode::Prompt {
            self.input_mode.placeholder().into()
        } else if self.rewinding() {
            "Pick a message to go back to · Esc to cancel".into()
        } else if self.history_searching() {
            "Search what you've sent…".into()
        } else if let Some(pred) = &prediction {
            format!("{pred}  · Tab to accept")
        } else {
            "Ask Codex to do something in this project…".into()
        };
        self.composer.update(cx, |c, _| c.set_placeholder(placeholder));
        let mode_badge = mode_badge_view(self.input_mode, &t);
        let focused = self.composer.read(cx).is_focused(window);
        let has_message = !self.composer.read(cx).text().trim().is_empty() || !self.attachments.is_empty();
        let can_send = !busy && has_message;
        let can_queue = busy && has_message;
        let action = match (busy, can_queue) {
            (true, false) => icon_button("codex-stop", Icon::Stop, cx)
                .size(px(26.))
                .rounded_md()
                .bg(t.error)
                .text_color(t.on_accent)
                .hover(|s| s.opacity(0.9))
                .tooltip(Tooltip::for_action("Stop Codex", Interrupt, ""))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.session.interrupt();
                    cx.notify();
                }))
                .into_any_element(),
            (true, true) => div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    icon_button("codex-stop", Icon::Stop, cx)
                        .size(px(26.))
                        .rounded_md()
                        .bg(t.error)
                        .text_color(t.on_accent)
                        .hover(|s| s.opacity(0.9))
                        .tooltip(Tooltip::for_action("Stop Codex", Interrupt, ""))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.session.interrupt();
                            cx.notify();
                        })),
                )
                .child(
                    icon_button("codex-queue", Icon::ArrowUp, cx)
                        .size(px(26.))
                        .rounded_md()
                        .bg(t.element)
                        .text_color(t.text)
                        .hover(|s| s.bg(t.hover))
                        .tooltip(Tooltip::with_meta("Queue behind this turn", "Enter"))
                        .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                )
                .into_any_element(),
            (false, _) => icon_button("codex-send", Icon::ArrowUp, cx)
                .size(px(26.))
                .rounded_md()
                .when(can_send, |d| d.bg(t.accent).text_color(t.on_accent).hover(|s| s.opacity(0.9)))
                .when(!can_send, |d| d.text_color(t.text_placeholder))
                .tooltip(Tooltip::text("Send (Enter)"))
                .when(can_send, |d| d.on_click(cx.listener(|this, _, window, cx| this.send(window, cx))))
                .into_any_element(),
        };
        let chips = (!self.attachments.is_empty()).then(|| {
            div().flex().flex_wrap().gap_1p5().pb_1().children(self.attachments.iter().enumerate().map(|(i, a)| {
                let preview = a.preview.clone().downcast::<Image>().ok();
                let open = preview
                    .clone()
                    .map(|p| cx.listener(move |this, _, window, cx| this.open_image(p.clone(), window, cx)));
                let tip = a
                    .path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| format!("{} · Click to view", n.to_string_lossy()))
                    .unwrap_or_else(|| "Click to view".into());
                div()
                    .id(("codex-att", i))
                    .relative()
                    .size(px(52.))
                    .rounded_md()
                    .border_1()
                    .border_color(t.border)
                    .overflow_hidden()
                    .cursor_pointer()
                    .tooltip(Tooltip::text(tip))
                    .when_some(open, |d, f| d.on_click(f))
                    .children(preview.map(|p| img(p).size_full()))
                    .child(
                        div()
                            .id(("codex-att-rm", i))
                            .absolute()
                            .top(px(2.))
                            .right(px(2.))
                            .size(px(16.))
                            .rounded_full()
                            .bg(t.panel)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(t.error))
                            .child(icon(Icon::Close, t.text).size(px(10.)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if i < this.attachments.len() {
                                    this.attachments.remove(i);
                                    cx.notify();
                                }
                            })),
                    )
            }))
        });
        let composer_scroll = self.composer.read(cx).scroll_handle().clone();
        let field = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .children(chips)
            .children(mode_badge)
            .child(
                div()
                    .id("codex-composer-scroll")
                    .w_full()
                    .min_h(px(28.))
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .track_scroll(&composer_scroll)
                    .text_sm()
                    .text_color(t.text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.composer.read(cx).focus_handle(cx).focus(window, cx);
                        }),
                    )
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        let k = &ev.keystroke;
                        if k.key == "enter" && !k.modifiers.shift {
                            let ctl =
                                if cfg!(target_os = "macos") { k.modifiers.platform } else { k.modifiers.control };
                            if ctl && !k.modifiers.alt {
                                this.send_queue_now(cx);
                                return cx.stop_propagation();
                            }
                            if k.modifiers.alt && !ctl {
                                this.steer_now(cx);
                                return cx.stop_propagation();
                            }
                        }
                        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
                            return;
                        }
                        if k.key == "escape" && this.input_mode == InputMode::Shortcuts {
                            this.input_mode = InputMode::Prompt;
                            cx.stop_propagation();
                            return cx.notify();
                        }
                        if k.key == "backspace" && this.leave_input_mode(cx) {
                            return cx.stop_propagation();
                        }
                        let handled = match k.key.as_str() {
                            "up" => {
                                this.rewind_move(false, cx)
                                    || this.history_search_move(false, cx)
                                    || this.slash_move(false, cx)
                                    || this.mention_move(false, cx)
                            }
                            "down" => {
                                this.rewind_move(true, cx)
                                    || this.history_search_move(true, cx)
                                    || this.slash_move(true, cx)
                                    || this.mention_move(true, cx)
                            }
                            "tab" => {
                                this.rewind_accept(cx)
                                    || this.history_search_accept(cx)
                                    || this.slash_accept(false, window, cx)
                                    || this.mention_accept(window, cx)
                                    || this.accept_prediction(cx)
                            }
                            "enter" if !k.modifiers.shift => {
                                this.rewind_accept(cx)
                                    || this.history_search_accept(cx)
                                    || this.slash_accept(true, window, cx)
                                    || this.mention_accept(window, cx)
                            }
                            "escape" => {
                                this.rewind_back(cx)
                                    || this.history_search_cancel(cx)
                                    || this.slash_dismiss(cx)
                                    || this.mention_dismiss(cx)
                                    || this.leave_input_mode(cx)
                                    || this.composer_escape(cx)
                            }
                            _ => false,
                        };
                        if handled {
                            cx.stop_propagation();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &input::Up, _, cx| {
                        if !this.history_up(cx) {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &input::Down, _, cx| {
                        if !this.history_down(cx) {
                            cx.propagate();
                        }
                    }))
                    .child(self.composer.clone()),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(
                                icon_button("codex-attach", Icon::Paperclip, cx)
                                    .tooltip(Tooltip::with_meta("Attach images or files", "or paste / drop them"))
                                    .on_click(cx.listener(|this, _, _, cx| this.attach_files(cx))),
                            )
                            .child(
                                ghost_button("codex-model", cx)
                                    .text_color(t.text_muted)
                                    .gap_1()
                                    .when(own_model, |d| d.child(icon(Icon::Message, t.accent).size_3()))
                                    .child(model_label)
                                    .child(icon(Icon::ChevronDown, t.text_placeholder).size_3())
                                    .tooltip(Tooltip::text(chip_tip))
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        this.open_menu(Menu::Model, ev.position(), cx)
                                    })),
                            )
                            .child(
                                ghost_button("codex-effort", cx)
                                    .text_color(t.text_muted)
                                    .gap_1()
                                    .child(effort_label)
                                    .child(icon(Icon::ChevronDown, t.text_placeholder).size_3())
                                    .tooltip(Tooltip::text("How hard Codex thinks in this project"))
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        this.open_menu(Menu::Effort, ev.position(), cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("codex-fast")
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap_1()
                                    .h(px(22.))
                                    .px_1p5()
                                    .rounded_md()
                                    .border_1()
                                    .cursor_pointer()
                                    .text_xs()
                                    .when(fast, |d| {
                                        d.bg(t.accent.opacity(0.14))
                                            .border_color(t.accent.opacity(0.45))
                                            .text_color(t.accent)
                                            .font_weight(FontWeight::MEDIUM)
                                    })
                                    .when(!fast, |d| {
                                        let hover = t.hover;
                                        d.border_color(gpui::transparent_black())
                                            .text_color(t.text_muted)
                                            .hover(move |s| s.bg(hover))
                                    })
                                    .child(
                                        icon(Icon::Play, if fast { t.accent } else { t.text_placeholder })
                                            .size(px(10.)),
                                    )
                                    .child("Fast")
                                    .tooltip(Tooltip::text(if fast {
                                        "Fast mode is ON (serviceTier: fast) · Click to switch to standard"
                                    } else {
                                        "Enable Fast mode (serviceTier: fast) for lower-latency turns"
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_fast(cx))),
                            )
                            .child(
                                ghost_button("codex-mode", cx)
                                    .text_color(mode_color)
                                    .gap_1()
                                    .child(icon(Icon::Shield, mode_color).size_3())
                                    .child(mode.label())
                                    .child(icon(Icon::ChevronDown, t.text_placeholder).size_3())
                                    .tooltip(Tooltip::for_action(mode.help(), CycleMode, "next mode"))
                                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                        this.open_menu(Menu::Mode, ev.position(), cx)
                                    })),
                            ),
                    )
                    .when(prediction.is_some(), |d| {
                        d.child(div().flex_none().pr_1().text_xs().text_color(t.accent).child("Tab to accept"))
                    })
                    .when(self.editing_outside, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .pr_1()
                                .text_xs()
                                .text_color(t.text_placeholder)
                                .child(spinner("codex-editing-outside", t.accent, px(12.)))
                                .child("Editing in your editor…"),
                        )
                    })
                    .child(action),
            )
            .into_any_element();
        shell(field, focused, false)
    }
}
