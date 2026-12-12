//! Shared chat-pane actions and user-editable key bindings (`keymap.json`),
//! bound in the `"ChatPane"` context so both `ClaudePane` and `CodexPane`
//! share consistent keyboard shortcuts without coupling to each other.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{KeyBinding, actions};

actions!(
    kynex,
    [
        CycleMode,
        ToggleThinking,
        SearchHistory,
        StashDraft,
        PickModel,
        ExpandTools,
        EditInEditor,
        Rewind,
        FindInTranscript,
        ToggleTimeline,
        PrevTurn,
        NextTurn,
        PageUp,
        PageDown,
        ScrollTop,
        ScrollBottom,
        LineUp,
        LineDown,
        CopySelection
    ]
);

/// Key context shared by `ClaudePane` (`"ClaudePane ChatPane"`) and `CodexPane` (`"CodexPane ChatPane"`).
pub const CONTEXT: &str = "ChatPane";

/// Rebindable chat-pane shortcuts and their defaults (`keymap.json` overrides them by name).
pub(crate) const SHORTCUTS: [(&str, &str); 17] = [
    ("cycle_mode", "shift-tab"),
    ("toggle_thinking", "alt-t"),
    ("search_history", "ctrl-r"),
    ("stash_draft", "ctrl-s"),
    ("pick_model", "alt-p"),
    ("expand_tools", if cfg!(target_os = "macos") { "ctrl-o" } else { "ctrl-shift-o" }),
    ("edit_in_editor", "ctrl-g"),
    ("rewind", ESC_ESC),
    ("find", "secondary-f"),
    ("toggle_timeline", "secondary-shift-t"),
    ("prev_turn", "alt-up"),
    ("next_turn", "alt-down"),
    ("page_up", "pageup"),
    ("page_down", "pagedown"),
    ("scroll_top", "secondary-home"),
    ("scroll_bottom", "secondary-end"),
    ("copy_selection", "secondary-c"),
];

const TRANSCRIPT_KEYS: [&str; 4] = ["home", "end", "up", "down"];
const ESC_ESC: &str = "escape escape";

static ESC_ESC_REWINDS: AtomicBool = AtomicBool::new(true);

pub(crate) fn esc_esc_rewinds() -> bool {
    ESC_ESC_REWINDS.load(Ordering::Relaxed)
}

pub(crate) fn esc_esc(name: &str, keys: &str) -> bool {
    if name != "rewind" {
        return false;
    }
    let esc_esc = keys.split_whitespace().collect::<Vec<_>>().join(" ") == ESC_ESC;
    ESC_ESC_REWINDS.store(esc_esc, Ordering::Relaxed);
    esc_esc
}

pub(crate) fn binding(name: &str, keys: &'static str) -> Option<KeyBinding> {
    let c = Some(CONTEXT);
    Some(match name {
        "cycle_mode" => KeyBinding::new(keys, CycleMode, c),
        "toggle_thinking" => KeyBinding::new(keys, ToggleThinking, c),
        "search_history" => KeyBinding::new(keys, SearchHistory, c),
        "stash_draft" => KeyBinding::new(keys, StashDraft, c),
        "pick_model" => KeyBinding::new(keys, PickModel, c),
        "expand_tools" => KeyBinding::new(keys, ExpandTools, c),
        "edit_in_editor" => KeyBinding::new(keys, EditInEditor, c),
        "rewind" => KeyBinding::new(keys, Rewind, c),
        "find" => KeyBinding::new(keys, FindInTranscript, c),
        "toggle_timeline" => KeyBinding::new(keys, ToggleTimeline, c),
        "prev_turn" => KeyBinding::new(keys, PrevTurn, c),
        "next_turn" => KeyBinding::new(keys, NextTurn, c),
        "page_up" => KeyBinding::new(keys, PageUp, c),
        "page_down" => KeyBinding::new(keys, PageDown, c),
        "scroll_top" => KeyBinding::new(keys, ScrollTop, c),
        "scroll_bottom" => KeyBinding::new(keys, ScrollBottom, c),
        "copy_selection" => KeyBinding::new(keys, CopySelection, c),
        _ => return None,
    })
}

pub(crate) fn transcript_bindings() -> Vec<KeyBinding> {
    let c = Some(CONTEXT);
    TRANSCRIPT_KEYS
        .into_iter()
        .map(|key| match key {
            "home" => KeyBinding::new(key, ScrollTop, c),
            "end" => KeyBinding::new(key, ScrollBottom, c),
            "up" => KeyBinding::new(key, LineUp, c),
            _ => KeyBinding::new(key, LineDown, c),
        })
        .collect()
}
