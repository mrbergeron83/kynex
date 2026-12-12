//! Action bindings for [`CodexPane`] using the shared actions in [`crate::chat_ui::keys`].

use gpui::{Context, Stateful, Window, prelude::*};

use super::CodexPane;
use crate::app::keys::Interrupt;
use crate::chat_ui::keys::*;
use crate::chat_ui::thread::Scroll;

impl CodexPane {
    pub(super) fn bind_actions(&self, d: Stateful<gpui::Div>, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        d.on_action(cx.listener(Self::interrupt_action))
            .on_action(cx.listener(Self::cycle_mode))
            .on_action(cx.listener(Self::search_history))
            .on_action(cx.listener(Self::stash_action))
            .on_action(cx.listener(|this, _: &PickModel, _, cx| this.open_model_menu(cx)))
            .on_action(cx.listener(Self::edit_in_editor_action))
            .on_action(cx.listener(|this, _: &Rewind, _, cx| this.open_rewind(cx)))
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(Self::toggle_timeline))
            .on_action(cx.listener(Self::prev_turn))
            .on_action(cx.listener(Self::next_turn))
            .on_action(cx.listener(Self::expand_tools_action))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.scroll_keys(Scroll::Page(-1.), cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.scroll_keys(Scroll::Page(1.), cx)))
            .on_action(cx.listener(|this, _: &ScrollTop, _, cx| this.scroll_keys(Scroll::Top, cx)))
            .on_action(cx.listener(|this, _: &ScrollBottom, _, cx| this.scroll_keys(Scroll::Bottom, cx)))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| this.scroll_keys(Scroll::Line(-1.), cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| this.scroll_keys(Scroll::Line(1.), cx)))
            .on_action(cx.listener(|_, _: &CopySelection, _, cx| match crate::ui::selectable::selected_text(cx) {
                Some(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
                None => cx.propagate(),
            }))
    }

    fn interrupt_action(&mut self, _: &Interrupt, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_rename(window, cx) {
            return;
        }
        if self.close_menu(cx) {
            return;
        }
        if self.session.busy {
            self.session.interrupt();
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn cycle_mode(&mut self, _: &CycleMode, _: &mut Window, cx: &mut Context<Self>) {
        let next = self.session.mode.cycle(self.session.can_bypass());
        self.session.set_mode(next);
        cx.notify();
    }

    fn search_history(&mut self, _: &SearchHistory, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_focused(window, cx) {
            return cx.propagate();
        }
        self.start_history_search(cx);
    }

    fn stash_action(&mut self, _: &StashDraft, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_focused(window, cx) {
            return cx.propagate();
        }
        self.toggle_stash(cx);
    }

    fn edit_in_editor_action(&mut self, _: &EditInEditor, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_focused(window, cx) {
            return cx.propagate();
        }
        self.edit_in_editor(cx);
    }

    fn expand_tools_action(&mut self, _: &ExpandTools, _: &mut Window, cx: &mut Context<Self>) {
        self.expand_tools = !self.expand_tools;
        if let Some(th) = &self.thread {
            th.list.remeasure();
        }
        cx.notify();
    }
}
