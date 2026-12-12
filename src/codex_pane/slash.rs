//! Codex slash commands & `skills/list` completion popup in the composer.

use std::rc::Rc;

use gpui::{AnyElement, Bounds, Context, Focusable, Pixels, Window, point, prelude::*};
use kynex_core::claude::commands::{self, Action, Commands, SlashCommand};
use kynex_core::codex::app_server::{self, ReviewTarget};
use kynex_core::toasts::Toast;

use super::menus::Menu;
use super::{CodexChatEvent, CodexPane, models};
use crate::ui::completions::{Completion, completions};
use crate::ui::px;

pub(crate) struct Slash {
    pub(super) commands: Rc<Commands>,
    matches: Option<Matches>,
    selected: usize,
    query: String,
    pub(super) dismissed: Option<String>,
    pub(super) composer: Option<Bounds<Pixels>>,
    pub(super) shown: Option<(Rc<Vec<Completion>>, usize)>,
}

impl Default for Slash {
    fn default() -> Self {
        let (initial, _) = app_server::parse_skills(&serde_json::Value::Null);
        Self {
            commands: Rc::new(Commands::new(commands::with_kynex_commands(initial))),
            matches: None,
            selected: 0,
            query: String::new(),
            dismissed: None,
            composer: None,
            shown: None,
        }
    }
}

struct Matches {
    commands: Rc<Commands>,
    query: String,
    found: Rc<Vec<SlashCommand>>,
}

impl CodexPane {
    fn slash_query(&self, cx: &Context<Self>) -> Option<String> {
        let text = self.composer.read(cx).text();
        let query = text.strip_prefix('/')?;
        let open = self.prompt.is_none()
            && !query.contains(char::is_whitespace)
            && self.slash.dismissed.as_deref() != Some(text);
        open.then(|| query.to_string())
    }

    fn slash_matches(&mut self, cx: &mut Context<Self>) -> Option<Rc<Vec<SlashCommand>>> {
        let query = self.slash_query(cx)?;
        let commands = self.slash.commands.clone();
        if let Some(m) = &self.slash.matches
            && m.query == query
            && Rc::ptr_eq(&m.commands, &commands)
        {
            return Some(m.found.clone());
        }
        let found = Rc::new(commands.matching(&query).into_iter().map(|i| commands.list[i].clone()).collect());
        self.slash.matches = Some(Matches { commands, query, found: Rc::clone(&found) });
        Some(found)
    }

    pub(super) fn skills_reported(&mut self, list: Vec<SlashCommand>) {
        if list.is_empty() {
            return;
        }
        let shown = commands::with_kynex_commands(list);
        if self.slash.commands.list != shown {
            self.slash.commands = Rc::new(Commands::new(shown));
            self.slash.matches = None;
        }
    }

    pub(super) fn render_slash(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let matches = self.slash_matches(cx)?;
        let query = self.slash_query(cx).unwrap_or_default();
        if self.slash.query != query {
            self.slash.query = query;
            self.slash.selected = 0;
        }
        self.slash.selected = self.slash.selected.min(matches.len().saturating_sub(1));
        if matches.is_empty() {
            return None;
        }
        let items: Rc<Vec<Completion>> = matches
            .iter()
            .map(|c| Completion {
                label: format!("/{}", c.name).into(),
                hint: c.argument_hint.clone().into(),
                detail: c.description.lines().next().unwrap_or("").to_string().into(),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .into();
        self.slash.shown = Some((items.clone(), self.slash.selected));
        let this = cx.entity().downgrade();
        let list = completions(&items, self.slash.selected, "Loading commands…", cx, move |i, window, cx| {
            this.update(cx, |this, cx| this.take_slash(i, false, window, cx)).ok();
        });
        Some(list.w_full().max_w(px(560.)).into_any_element())
    }

    pub(super) fn slash_move(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.slash_matches(cx).map(|m| m.len()).filter(|&n| n > 0) else { return false };
        self.slash.selected = if down { (self.slash.selected + 1) % n } else { (self.slash.selected + n - 1) % n };
        cx.notify();
        true
    }

    pub(super) fn slash_accept(&mut self, run: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.slash_matches(cx).is_none_or(|m| m.is_empty()) {
            return false;
        }
        self.take_slash(self.slash.selected, run, window, cx);
        true
    }

    pub(super) fn slash_dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.slash_matches(cx).is_none() {
            return false;
        }
        self.slash.dismissed = Some(self.composer.read(cx).text().to_string());
        cx.notify();
        true
    }

    fn take_slash(&mut self, i: usize, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.slash_matches(cx).and_then(|m| m.get(i).cloned()) else { return };
        let text = if c.argument_hint.is_empty() { format!("/{}", c.name) } else { format!("/{} ", c.name) };
        self.composer.update(cx, |input, cx| input.set_text(text.clone(), cx));
        self.slash.dismissed = Some(text);
        self.composer.read(cx).focus_handle(cx).focus(window, cx);
        if run && c.argument_hint.is_empty() {
            self.send(window, cx);
        }
        cx.notify();
    }

    pub(super) fn run_command(&mut self, text: &str, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((name, args)) = commands::parse(text) else { return false };
        if name.eq_ignore_ascii_case("compact") {
            self.compact(cx);
            cx.notify();
            return true;
        }
        if name.eq_ignore_ascii_case("review") {
            let trimmed = args.trim();
            let target = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("uncommitted") {
                ReviewTarget::UncommittedChanges
            } else if let Some(branch) = trimmed.strip_prefix("branch ").map(str::trim).filter(|s| !s.is_empty()) {
                ReviewTarget::BaseBranch(branch.to_string())
            } else if let Some(sha) = trimmed.strip_prefix("commit ").map(str::trim).filter(|s| !s.is_empty()) {
                ReviewTarget::Commit { sha: sha.to_string(), title: None }
            } else {
                ReviewTarget::Custom(trimmed.to_string())
            };
            self.start_review(target, cx);
            return true;
        }
        if name.eq_ignore_ascii_case("fast") {
            let arg = args.trim();
            match arg.to_ascii_lowercase().as_str() {
                "" => self.toggle_fast(cx),
                "on" | "true" | "1" => self.set_fast(true, cx),
                "off" | "false" | "0" => self.set_fast(false, cx),
                _ => self.toast(Toast::warning("Usage: /fast [on|off]"), cx),
            }
            cx.notify();
            return true;
        }
        if name.eq_ignore_ascii_case("mode") {
            self.open_menu_at_composer(Menu::Mode, cx);
            cx.notify();
            return true;
        }
        match commands::action(name, args) {
            Action::Send => return false,
            Action::NewSession => {
                if self.session.session_id.is_some() {
                    cx.emit(CodexChatEvent::NewSession);
                }
            }
            Action::Model(m) if m.is_empty() => self.open_menu_at_composer(Menu::Model, cx),
            Action::Model(m) => {
                let found = models::models()
                    .into_iter()
                    .find(|i| i.value.eq_ignore_ascii_case(&m) || i.name.eq_ignore_ascii_case(&m));
                let value = found.map_or(m, |i| i.value);
                self.set_model(if value == "default" { String::new() } else { value }, cx);
            }
            Action::Effort(e) if e.is_empty() => self.open_menu_at_composer(Menu::Effort, cx),
            Action::Effort(e) => {
                let allowed = models::current_model(&self.active_model())
                    .map(|m| m.efforts)
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| {
                        ["none", "minimal", "low", "medium", "high", "xhigh"].into_iter().map(str::to_string).collect()
                    });
                let normalized = if e.eq_ignore_ascii_case("max") { "xhigh" } else { e.as_str() };
                match allowed.iter().find(|id| id.eq_ignore_ascii_case(normalized)) {
                    Some(id) => self.set_effort(id.clone(), cx),
                    None => {
                        self.toast(Toast::warning(format!("Unknown effort \"{e}\"; try {}.", allowed.join(", "))), cx);
                    }
                }
            }
            Action::Rewind => self.open_rewind(cx),
            Action::Fork => {
                if let Some(id) = self.session.session_id.clone().filter(|_| !self.session.is_new()) {
                    cx.emit(CodexChatEvent::ForkRequested { from_session_id: id });
                }
            }
            Action::Extensions(_) => {
                self.toast(
                    Toast::warning(format!("/{name} isn't in Kynex yet; run it in the terminal CLI (`codex`).")),
                    cx,
                );
            }
            Action::Reconnect(server) => {
                if self.session.reload_mcp() {
                    self.toast(Toast::info(format!("Reloading MCP servers ({server})…")), cx);
                } else {
                    self.toast(Toast::warning("Codex isn't running in this session; its servers start with it."), cx);
                }
            }
            Action::Permissions => {
                self.toast(Toast::info("Codex sandbox and approval policy follow the composer mode (Shift+Tab)."), cx);
            }
            Action::Sessions => cx.emit(CodexChatEvent::ShowSessions),
            Action::TerminalOnly => {
                self.toast(
                    Toast::warning(format!(
                        "/{name} only works in the terminal CLI; Kynex has nothing to run it with."
                    )),
                    cx,
                );
            }
        }
        cx.notify();
        true
    }

    pub(super) fn open_model_menu(&mut self, cx: &mut Context<Self>) {
        self.open_menu_at_composer(Menu::Model, cx);
    }

    pub(super) fn open_menu_at_composer(&mut self, which: Menu, cx: &mut Context<Self>) {
        let at = self
            .slash
            .composer
            .map_or(point(gpui::px(200.), gpui::px(400.)), |b| point(b.left() + gpui::px(12.), b.top() - gpui::px(4.)));
        self.open_menu(which, at, cx);
    }
}
