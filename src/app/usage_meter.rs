//! Usage-limit meters for Claude and Codex: rendered in each provider's own pane
//! header (`render_pane_usage`) AND in the bottom status footer (`render_usage`,
//! `render_codex_usage`). Both persist across launches (`usage.json` and `codex_usage.json`).

use std::time::Duration;

use gpui::{AnyElement, AppContext, Context};
use kynex_core::agent_cli;
use kynex_core::claude::usage::{self, Limits};
use kynex_core::codex::app_server;
use kynex_core::layout::PaneId;

use super::KynexApp;
use crate::chat_ui::widgets::usage_pill;
use crate::theme::theme;

/// How often the meter catches up with the clock: a window that resets empties.
const TICK: Duration = Duration::from_secs(60);

impl KynexApp {
    /// Repaints the meter every so often, so reset times and passed resets stay true.
    pub(super) fn watch_usage(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this
                    .update(cx, |this, cx| {
                        if this.usage.is_some() || this.codex_usage.is_some() {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// A Claude session's process reported the account's limits; kept for the next start.
    pub(super) fn limits_reported(&mut self, limits: Limits, cx: &mut Context<Self>) {
        let limits = match &self.usage {
            Some(older) => older.clone().then(limits),
            None => limits,
        };
        if self.usage.as_ref() == Some(&limits) {
            return;
        }
        self.usage = Some(limits.clone());
        cx.background_spawn(async move { limits.save() }).detach();
        cx.notify();
    }

    /// A Codex session or background probe reported the account's ChatGPT rate limits.
    pub(super) fn codex_limits_reported(&mut self, limits: Limits, cx: &mut Context<Self>) {
        let limits = match &self.codex_usage {
            Some(older) => older.clone().then(limits),
            None => limits,
        };
        if self.codex_usage.as_ref() == Some(&limits) {
            return;
        }
        self.codex_usage = Some(limits.clone());
        cx.background_spawn(async move { app_server::save_rate_limits(&limits) }).detach();
        cx.notify();
    }

    /// Probes `codex app-server`'s `account/rateLimits/read` off the UI thread (zero tokens).
    /// Called on startup and after `Codex CLI` terminal turns finish.
    pub(super) fn refresh_codex_usage(&mut self, cx: &mut Context<Self>) {
        if self.codex_usage_asking {
            return;
        }
        self.codex_usage_asking = true;
        cx.spawn(async move |this, cx| {
            let res = cx.background_spawn(async { app_server::read_rate_limits() }).await;
            this.update(cx, |this, cx| {
                this.codex_usage_asking = false;
                if let Ok(Some(limits)) = res {
                    this.codex_limits_reported(limits, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Usage pill shown directly inside a pane's header bar for its respective provider
    /// (`Codex` / `Codex CLI` -> Codex limits; `Claude Code` -> Claude limits).
    pub(super) fn render_pane_usage(
        &self,
        pane: PaneId,
        provider: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let provider = provider?;
        let t = theme(cx);
        let now = usage::now();
        let n = pane as usize;
        match provider {
            agent_cli::CODEX | agent_cli::CODEX_CLI => {
                let limits = self.codex_usage.as_ref()?;
                usage_pill(("pane-codex-usage", n), None, "Codex usage limits", limits, now, t)
            }
            agent_cli::CLAUDE | agent_cli::CLAUDE_CLI => {
                let limits = self.usage.as_ref()?;
                usage_pill(("pane-claude-usage", n), None, "Claude usage limits", limits, now, t)
            }
            _ => None,
        }
    }

    /// Codex account usage pill in the bottom status footer.
    pub(super) fn render_codex_usage(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let limits = self.codex_usage.as_ref()?;
        usage_pill("codex-usage", Some("Codex"), "Codex usage limits", limits, usage::now(), theme(cx))
    }

    /// Claude account usage pill in the bottom status footer.
    pub(super) fn render_usage(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let limits = self.usage.as_ref()?;
        usage_pill("usage", Some("Claude"), "Claude usage limits", limits, usage::now(), theme(cx))
    }
}
