//! Settings → Providers → Codex: native CLI status, install, update, and sign-in.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{Context, div, prelude::*};
use kynex_core::cli::Login;
use kynex_core::codex::setup::{self, Status};

use super::KynexApp;
use super::app_settings::heading;
use crate::theme::Palette;
use crate::ui::{Tooltip, outline_button, primary_button};

#[derive(Clone, Default)]
pub struct CodexView {
    status: Option<Status>,
    login: Option<Rc<RefCell<Login>>>,
    busy: Option<&'static str>,
    error: Option<String>,
}

impl KynexApp {
    fn codex_view(&mut self) -> Option<&mut CodexView> {
        self.app_settings.as_mut().map(|s| &mut s.providers.codex)
    }

    pub(super) fn load_codex_status(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let status = cx.background_spawn(async { setup::status() }).await;
            this.update(cx, |this, cx| {
                if let Some(c) = this.codex_view() {
                    c.status = Some(status);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn codex_job(
        &mut self,
        label: &'static str,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.codex_view().filter(|c| c.busy.is_none()) else { return };
        c.busy = Some(label);
        c.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { job() }).await;
            this.update(cx, |this, cx| {
                if let Some(c) = this.codex_view() {
                    c.busy = None;
                    c.error = result.err();
                }
                this.load_codex_status(cx);
                this.refresh_provider_catalog(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn codex_sign_in(&mut self, cx: &mut Context<Self>) {
        let login = match setup::login() {
            Ok(login) => Rc::new(RefCell::new(login)),
            Err(e) => {
                if let Some(c) = self.codex_view() {
                    c.error = Some(e);
                }
                return cx.notify();
            }
        };
        if let Some(c) = self.codex_view() {
            c.login = Some(login.clone());
            c.error = None;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let done = this.update(cx, |this, cx| {
                    let Some(c) = this.codex_view().filter(|c| c.login.is_some()) else { return true };
                    cx.notify();
                    let Some(result) = login.borrow_mut().finished() else { return false };
                    c.login = None;
                    c.error = result.err();
                    this.load_codex_status(cx);
                    true
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn render_codex(&self, t: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let Some(c) = self.app_settings.as_ref().map(|s| &s.providers.codex) else { return div() };
        let section = div().flex().flex_col().gap_2().child(heading(
            "Codex",
            "OpenAI's native `codex` CLI. Opens in Kynex's native chat & composer with its own sign-in, sandbox, approvals, and auto-updates.",
            t,
        ));
        let (line, color) = match (&c.status, &c.login) {
            (_, Some(login)) => (
                login.borrow().url().map_or("Opening the browser to sign in…".into(), |url| {
                    format!("Finish signing in in your browser. If it didn't open: {url}")
                }),
                t.text_muted,
            ),
            (None, _) => ("Checking…".to_string(), t.text_placeholder),
            (Some(s @ Status::Ready(_)), _) => (s.describe(), t.text_muted),
            (Some(s), _) => (s.describe(), t.warning),
        };
        let idle = c.busy.is_none() && c.login.is_none();
        let status = c.status.clone();
        let update = self.cli_update_control(super::setup::ManagedCli::Codex, t, cx);
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .children(update)
            .when(idle && status == Some(Status::Missing), |d| {
                d.child(primary_button("codex-install", "Install Codex", cx).on_click(cx.listener(|this, _, _, cx| {
                    this.codex_job("Installing Codex… (a minute or so)", setup::install, cx)
                })))
            })
            .when(idle && matches!(status, Some(Status::SignedOut(_))), |d| {
                d.child(
                    primary_button("codex-sign-in", "Sign in", cx)
                        .on_click(cx.listener(|this, _, _, cx| this.codex_sign_in(cx))),
                )
            })
            .when(idle && matches!(status, Some(Status::Ready(_))), |d| {
                d.child(
                    outline_button("codex-sign-out", "Sign out", cx)
                        .tooltip(Tooltip::text("Run `codex logout`"))
                        .on_click(cx.listener(|this, _, _, cx| this.codex_job("Signing out…", setup::logout, cx))),
                )
            })
            .when(c.login.is_some(), |d| {
                d.child(outline_button("codex-sign-in-cancel", "Cancel", cx).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(c) = this.codex_view() {
                        c.login = None;
                    }
                    cx.notify();
                })))
            });
        section
            .child(
                div()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(t.border_variant)
                    .bg(t.editor)
                    .text_sm()
                    .text_color(color)
                    .child(line),
            )
            .child(buttons)
            .children(c.busy.map(|b| div().text_xs().text_color(t.text_placeholder).child(b)))
            .children(c.error.clone().map(|e| div().text_xs().text_color(t.error).child(e)))
    }
}
