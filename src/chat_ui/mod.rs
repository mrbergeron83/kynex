//! Shared, provider-agnostic UI utilities used by both `ClaudePane` and `CodexPane`:
//! key actions, virtualized transcript scrolling/gliding, prompt history handle,
//! and stateless transcript/composer widgets.
//!
//! Neither `claude_pane` nor `codex_pane` imports the other — they share only
//! the pure helpers in this module so changes to one pane cannot break the other.

pub(crate) mod keys;
pub(crate) mod thread;
pub(crate) mod widgets;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gpui::{Hsla, Image};
use kynex_core::claude::attach;
use kynex_core::claude::input::input_mode::InputMode;
use kynex_core::claude::prompt_history::History;
use kynex_core::claude::session::Item;

use crate::theme::Palette;

/// The app settings pages a native chat pane can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Providers,
    Keyboard,
}

/// A session's unique id among this run's panes: keys transcript selection groups
/// and expanded-row state.
pub(crate) type Key = u64;

/// A project's prompt history & unsent drafts, shared across every chat pane on its folder.
pub type SharedHistory = Rc<RefCell<Option<History>>>;

/// How many characters of the first message make a pane's fallback title.
const TITLE_CHARS: usize = 60;

/// The name of `project`'s colour, if it has one.
pub(crate) fn project_colour(project: &Path) -> Option<String> {
    kynex_core::project::Appearance::load(project).colour(project).map(str::to_string)
}

/// The first non-empty line of the first user message, truncated for pane titles.
pub(crate) fn first_line(items: &[Item]) -> Option<String> {
    let text = items.iter().find_map(|i| match i {
        Item::User { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    })?;
    let line = text.lines().find(|l| !l.trim().is_empty())?.trim();
    let mut title: String = line.chars().take(TITLE_CHARS).collect();
    if line.chars().count() > TITLE_CHARS {
        title.push('…');
    }
    Some(title)
}

/// What the current turn is doing in a few words, for the pane header and Agents pane.
pub(crate) fn doing_status(items: &[Item]) -> String {
    let turn = items.iter().rev().take_while(|i| !matches!(i, Item::User { .. }));
    for item in turn {
        match item {
            Item::ToolUse { name, timing, .. } if timing.is_running() => return format!("Running {name}…"),
            Item::Thinking(t) if t.is_live() => return "Thinking…".into(),
            Item::Assistant(_) => return "Responding…".into(),
            _ => {}
        }
    }
    "Working…".into()
}

/// What the session last said, for `knx pane read` and `wait`.
pub(crate) fn last_assistant_text(items: &[Item]) -> &str {
    items
        .iter()
        .rev()
        .find_map(|i| if let Item::Assistant(t) = i { Some(t.as_str()) } else { None })
        .unwrap_or_default()
}

/// The accent colour for a composer input mode (`!`, `#`, `?`).
pub(crate) fn mode_colour(mode: InputMode, t: &Palette) -> Option<Hsla> {
    match mode {
        InputMode::Prompt => None,
        InputMode::Shell => Some(t.warning),
        InputMode::Memory => Some(t.info),
        InputMode::Shortcuts => Some(t.accent),
    }
}

thread_local! {
    /// Cached decoded header dimensions by `Image::id`, so frames don't re-parse headers.
    static IMAGE_SIZES: RefCell<HashMap<u64, Option<(u32, u32)>>> = RefCell::default();
}

/// An image's pixel dimensions from its header (cached per `Image::id`).
pub(crate) fn image_size_of(image: &Image) -> Option<(u32, u32)> {
    IMAGE_SIZES.with_borrow_mut(|sizes| *sizes.entry(image.id).or_insert_with(|| attach::dimensions(&image.bytes)))
}
