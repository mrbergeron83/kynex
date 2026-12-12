//! Prompt recall (↑/↓), `Ctrl+R` search, `Ctrl+S` stash, `Esc Esc` draft clear / rewind,
//! `Ctrl+G` external editor, and per-session draft persistence for [`CodexPane`].

use std::cell::RefMut;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Window, prelude::*};
use kynex_core::claude::prompt_history::{History, Stash};
use kynex_core::toasts::Toast;

use super::CodexPane;
use crate::chat_ui::keys::esc_esc_rewinds;
use crate::ui::completions::{Completion, completions};
use crate::ui::px;

const DOUBLE_ESC: Duration = Duration::from_millis(600);
const DRAFT_SAVE_DELAY: Duration = Duration::from_millis(800);

pub(crate) struct HistorySearch {
    draft: String,
    selected: usize,
}

impl CodexPane {
    pub(super) fn load_history(&mut self, cx: &mut Context<Self>) {
        if self.history.borrow().is_some() {
            return self.restore_draft(cx);
        }
        let cwd = self.session.cwd.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_spawn(async move { History::load(&cwd) }).await;
            this.update(cx, |this, cx| {
                this.history.borrow_mut().get_or_insert(loaded);
                this.restore_draft(cx);
            })
            .ok();
        })
        .detach();
    }

    fn history(&self) -> RefMut<'_, History> {
        RefMut::map(self.history.borrow_mut(), |h| h.get_or_insert_default())
    }

    pub(super) fn restore_draft(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.session_id.as_deref() else { return };
        let Some(draft) = self.history().draft(id).map(str::to_string) else { return };
        if self.composer.read(cx).text().is_empty() {
            self.set_composer(draft, cx);
        }
    }

    fn save_history(&self, cx: &mut Context<Self>) {
        let h = self.history().clone();
        let cwd = self.session.cwd.clone();
        cx.background_spawn(async move {
            if let Err(e) = h.save(&cwd) {
                eprintln!("kynex: {e}");
            }
        })
        .detach();
    }

    pub(super) fn set_composer(&mut self, text: String, cx: &mut Context<Self>) {
        self.reset_input_mode();
        self.last_text = text.clone();
        self.composer.update(cx, |c, cx| c.set_text(text, cx));
    }

    pub(super) fn remember_sent(&mut self, text: &str, cx: &mut Context<Self>) {
        let id = self.session.session_id.clone();
        let mut h = self.history();
        h.push(text);
        if let Some(id) = &id {
            h.set_draft(id, "");
        }
        drop(h);
        self.save_history(cx);
    }

    pub(super) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        self.last_esc = None;
        if let Some(s) = &mut self.history_search {
            s.selected = 0;
        }
        if self.history_search.is_some() {
            return;
        }
        let id = self.session.session_id.clone();
        let raw = self.composer.read(cx).text().to_string();
        let text = self.input_mode.prefixed(&self.pastes.expand(&raw));
        if let Some(id) = id
            && self.history().set_draft(&id, &text)
        {
            self.draft_gen += 1;
            let draft_gen = self.draft_gen;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DRAFT_SAVE_DELAY).await;
                this.update(cx, |this, cx| {
                    if this.draft_gen == draft_gen {
                        this.save_history(cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    pub(super) fn history_up(&mut self, cx: &mut Context<Self>) -> bool {
        if self.take_back_queue(cx) {
            return true;
        }
        let raw = self.composer.read(cx).text().to_string();
        let current = self.input_mode.prefixed(&self.pastes.expand(&raw));
        let Some(text) = self.history().older(&current).map(str::to_string) else { return false };
        self.set_composer(text, cx);
        cx.notify();
        true
    }

    pub(super) fn history_down(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.history().newer() else { return false };
        self.set_composer(text, cx);
        cx.notify();
        true
    }

    pub(super) fn history_searching(&self) -> bool {
        self.history_search.is_some()
    }

    pub(super) fn start_history_search(&mut self, cx: &mut Context<Self>) {
        if self.history_search.is_some() {
            self.history_search_move(true, cx);
            return;
        }
        let raw = self.composer.read(cx).text().to_string();
        let draft = self.input_mode.prefixed(&self.pastes.expand(&raw));
        self.history_search = Some(HistorySearch { draft, selected: 0 });
        self.set_composer(String::new(), cx);
        cx.notify();
    }

    fn history_matches(&self, cx: &Context<Self>) -> Vec<String> {
        let query = self.composer.read(cx).text().to_string();
        self.history().search(&query).into_iter().map(str::to_string).collect()
    }

    pub(super) fn history_search_move(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        if self.history_search.is_none() {
            return false;
        }
        let n = self.history_matches(cx).len();
        if let Some(s) = &mut self.history_search
            && n > 0
        {
            s.selected = if down { (s.selected + 1) % n } else { (s.selected + n - 1) % n };
        }
        cx.notify();
        true
    }

    pub(super) fn history_search_accept(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.history_search.take() else { return false };
        let picked = self.history_matches(cx).into_iter().nth(s.selected);
        self.set_composer(picked.unwrap_or(s.draft), cx);
        cx.notify();
        true
    }

    pub(super) fn history_search_cancel(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.history_search.take() else { return false };
        self.set_composer(s.draft, cx);
        cx.notify();
        true
    }

    pub(super) fn render_history_search(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.history_search.as_ref()?;
        let found = self.history_matches(cx);
        let s = self.history_search.as_mut()?;
        s.selected = s.selected.min(found.len().saturating_sub(1));
        let selected = s.selected;
        let items: Vec<Completion> = found
            .iter()
            .map(|m| {
                let mut lines = m.lines();
                let first: String = lines.next().unwrap_or("").chars().take(120).collect();
                let more = lines.count();
                Completion {
                    label: first.into(),
                    hint: "".into(),
                    detail: if more > 0 { format!("+{more} lines").into() } else { "".into() },
                    ..Default::default()
                }
            })
            .collect();
        let this = cx.entity().downgrade();
        let list = completions(&items, selected, "No matching messages", cx, move |i, _, cx| {
            this.update(cx, |this, cx| {
                if let Some(s) = &mut this.history_search {
                    s.selected = i;
                }
                this.history_search_accept(cx);
            })
            .ok();
        });
        Some(list.w_full().max_w(px(560.)).into_any_element())
    }

    pub(super) fn toggle_stash(&mut self, cx: &mut Context<Self>) {
        let raw = self.composer.read(cx).text().to_string();
        let current = self.input_mode.prefixed(&self.pastes.expand(&raw));
        let outcome = self.history().toggle_stash(&current);
        match outcome {
            Stash::Stashed => {
                self.set_composer(String::new(), cx);
                self.toast(Toast::info("Draft stashed"), cx);
            }
            Stash::Restored(text) => {
                self.set_composer(text, cx);
                self.toast(Toast::info("Draft restored"), cx);
            }
            Stash::Nothing => return,
        }
        self.save_history(cx);
        cx.notify();
    }

    pub(super) fn composer_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.session.busy {
            return false;
        }
        let now = Instant::now();
        let second = self.last_esc.is_some_and(|t| now.duration_since(t) <= DOUBLE_ESC);
        let empty = self.composer.read(cx).text().is_empty() && self.attachments.is_empty();
        if empty {
            if !second {
                self.last_esc = Some(now);
                return false;
            }
            self.last_esc = None;
            if esc_esc_rewinds() {
                self.open_rewind(cx);
                return true;
            }
            return false;
        }
        if second {
            self.last_esc = None;
            self.attachments.clear();
            self.set_composer(String::new(), cx);
            cx.notify();
            return true;
        }
        self.last_esc = Some(now);
        true
    }

    pub(super) fn edit_in_editor(&mut self, cx: &mut Context<Self>) {
        if self.editing_outside {
            return;
        }
        let raw = self.composer.read(cx).text().to_string();
        let before = self.input_mode.prefixed(&self.pastes.expand(&raw));
        let sent = before.clone();
        self.toast(Toast::info("Editing in your editor; close it to bring the message back"), cx);
        self.editing_outside = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { kynex_core::open::edit_text(&before) }).await;
            this.update(cx, |this, cx| {
                this.editing_outside = false;
                match result {
                    Ok(edited) => {
                        let now = this.composer.read(cx).text().to_string();
                        let text = match now.strip_prefix(sent.as_str()) {
                            _ if now == sent => edited,
                            Some(added) => format!("{edited}{added}"),
                            None => format!("{edited}\n\n{now}"),
                        };
                        this.set_composer(text, cx);
                    }
                    Err(e) => this.toast(Toast::error(e), cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn composer_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.composer.read(cx).is_focused(window)
    }
}
