//! One changed file as a whole, read-only, in a modal over the window. Text shows every
//! line (or compact hunks) with word-level diff highlights, a colour-coded overview
//! scrollbar, a clearly visible horizontal scrollbar, Prev/Next change navigation, and
//! a caret and selection to copy from (`file_text.rs`). Images show before / after,
//! PDFs their pages, other binaries a placeholder (`file_media.rs`).

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use crate::ui::px;
use gpui::{
    AnyElement, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, RenderImage, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, div, prelude::*,
};
use kynex_core::file_view::caret::Caret;
use kynex_core::file_view::{self, Loaded, Side};
use kynex_core::git::{self, DiffSide, FileDiff, Staged};

use super::file_media::{PdfPages, Prepared, Shown, prepare};
use super::file_text::TextMenu;
use crate::git::diff_view::{DiffState, chip, counts, split_path};
use crate::theme::theme;
use crate::ui::wash::row_wash;
use crate::ui::{Icon, Tooltip, icon, icon_button, spinner};

/// What the view asks of the app.
pub enum FileDiffEvent {
    Close,
    /// Open this picture in the image viewer; its own size in pixels.
    #[allow(dead_code)]
    ViewImage(Arc<RenderImage>, (u32, u32)),
}

impl EventEmitter<FileDiffEvent> for FileDiffView {}

/// Rows kept above a change when jumping to it.
const CONTEXT_ABOVE: usize = 3;
/// Unchanged lines kept around each change in compact ("Changes") mode.
const COMPACT_CONTEXT: usize = 3;

/// What the body shows.
pub(super) enum Body {
    Loading,
    Failed(String),
    /// The diff's rows, in `state`.
    Text,
    Pictures {
        before: Shown,
        after: Shown,
    },
    Pdf(PdfPages),
    Binary {
        size: u64,
    },
    TooLarge {
        size: u64,
    },
}

pub struct FileDiffView {
    pub(super) root: PathBuf,
    pub(super) path: String,
    untracked: bool,
    /// How much of the file is staged: partly, and the sides can be shown apart.
    staged: Staged,
    side: DiffSide,
    /// Show only changed hunks with 3 lines of context instead of the whole file.
    compact: bool,
    pub(super) state: DiffState,
    /// The whole-file diff kept so toggling Full / Changes is instant.
    raw_diff: Option<FileDiff>,
    pub(super) body: Body,
    /// Row ranges of each change block in the currently displayed `state`, in order.
    pub(super) blocks: Vec<Range<usize>>,
    pub(super) current: usize,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) caret: Caret,
    /// A drag-selection is under way.
    pub(super) dragging: bool,
    pub(super) menu: Option<TextMenu>,
    /// The PDF's zoom, 1 being the pane's width.
    pub(super) pdf_zoom: f32,
    pub(super) focus: FocusHandle,
    focused: bool,
    /// A file read from disk as it is, not a change: no sides, counts or change steps.
    plain: bool,
    /// The line a plain file opens on.
    line: Option<u32>,
}

impl FileDiffView {
    /// Any file on disk, read-only, opening at `line` when given.
    pub fn open_file(path: PathBuf, line: Option<u32>, cx: &mut Context<Self>) -> Self {
        Self::build(PathBuf::new(), path.display().to_string().replace('\\', "/"), false, Staged::No, true, line, cx)
    }

    pub fn new(root: PathBuf, path: String, untracked: bool, staged: Staged, cx: &mut Context<Self>) -> Self {
        Self::build(root, path, untracked, staged, false, None, cx)
    }

    fn build(
        root: PathBuf,
        path: String,
        untracked: bool,
        staged: Staged,
        plain: bool,
        line: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Pictures go back to the GPU's atlas when the modal closes.
        cx.on_release(|this, cx| this.release_images(cx)).detach();
        let mut view = Self {
            root,
            path,
            untracked,
            staged,
            side: DiffSide::All,
            compact: false,
            state: DiffState::default(),
            raw_diff: None,
            body: Body::Loading,
            blocks: Vec::new(),
            current: 0,
            scroll: UniformListScrollHandle::new(),
            caret: Caret::default(),
            dragging: false,
            menu: None,
            pdf_zoom: 1.,
            focus: cx.focus_handle(),
            focused: false,
            plain,
            line,
        };
        view.load(cx);
        view
    }

    fn set_body(&mut self, body: Body, cx: &mut Context<Self>) {
        self.release_images(cx);
        self.body = body;
    }

    fn release_images(&mut self, cx: &mut gpui::App) {
        let images: Vec<Arc<RenderImage>> = match &mut self.body {
            Body::Pictures { before, after } => [before, after].into_iter().filter_map(Shown::image).collect(),
            Body::Pdf(pages) => pages.take_images(),
            _ => Vec::new(),
        };
        for image in images {
            cx.drop_image(image, None);
        }
    }

    /// Reads the side of the file picked, prepares syntax/word-diff rows off the UI thread,
    /// and opens on its first change.
    fn load(&mut self, cx: &mut Context<Self>) {
        let (root, p, untracked, side) = (self.root.clone(), self.path.clone(), self.untracked, self.side);
        self.set_body(Body::Loading, cx);
        self.menu = None;
        let (plain, compact) = (self.plain, self.compact);
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let res = if plain {
                        file_view::load_file(&root.join(&p)).map(prepare)
                    } else {
                        file_view::load(&root, &p, untracked, side).map(prepare)
                    }?;
                    Ok::<_, String>(match res {
                        Prepared::Other(Loaded::Text(raw)) => {
                            let (blocks, state) = build_text_diff(&raw, compact, plain);
                            (Some((raw, blocks, state)), None)
                        }
                        other => (None, Some(other)),
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                // Another side was picked meanwhile.
                if this.side != side {
                    return;
                }
                this.blocks.clear();
                this.current = 0;
                this.raw_diff = None;
                this.state = DiffState::default();
                let body = match loaded {
                    Err(e) => Body::Failed(e),
                    Ok((Some((raw, blocks, state)), _)) => {
                        this.raw_diff = Some(raw);
                        if this.compact == compact {
                            this.apply_text_state(blocks, state, None);
                        } else {
                            this.rebuild_text(None);
                        }
                        Body::Text
                    }
                    Ok((_, Some(Prepared::Pictures(before, after)))) => Body::Pictures { before, after },
                    Ok((_, Some(Prepared::Other(Loaded::Pdf(Side::Ready(bytes)))))) => {
                        let pages = PdfPages::start(bytes, cx);
                        this.set_body(Body::Pdf(pages), cx);
                        cx.notify();
                        return;
                    }
                    Ok((_, Some(Prepared::Other(Loaded::Pdf(Side::TooLarge(size)))))) => Body::TooLarge { size },
                    Ok((_, Some(Prepared::Other(Loaded::Pdf(Side::Failed(e)))))) => Body::Failed(e),
                    Ok((_, Some(Prepared::Other(Loaded::Pdf(Side::Missing))))) => {
                        Body::Failed("The file isn't there".into())
                    }
                    Ok((_, Some(Prepared::Other(Loaded::Pictures { before, after })))) => {
                        Body::Pictures { before: before.into(), after: after.into() }
                    }
                    Ok((_, Some(Prepared::Other(Loaded::Binary { size })))) => Body::Binary { size },
                    Ok((_, Some(Prepared::Other(Loaded::TooLarge { size })))) => Body::TooLarge { size },
                    Ok((None, None)) | Ok((_, Some(Prepared::Other(Loaded::Text(_))))) => Body::Text,
                };
                this.set_body(body, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn rebuild_text(&mut self, target_block: Option<usize>) {
        let Some(raw) = self.raw_diff.as_ref() else { return };
        let (blocks, state) = build_text_diff(raw, self.compact, self.plain);
        self.apply_text_state(blocks, state, target_block);
    }

    fn apply_text_state(&mut self, blocks: Vec<Range<usize>>, state: DiffState, target_block: Option<usize>) {
        self.blocks = blocks;
        self.state = state;
        self.caret = Caret::start(&super::file_text::RowLines(&self.state.rows()));
        if self.plain {
            let last = self.state.rows().len().saturating_sub(1);
            let target = (self.line.unwrap_or(1).max(1) as usize - 1).min(last);
            self.scroll.scroll_to_item(target.saturating_sub(CONTEXT_ABOVE), ScrollStrategy::Top);
            self.caret = Caret::at(kynex_core::file_view::caret::Pos::new(target, 0));
        } else if !self.blocks.is_empty() {
            let idx = target_block.unwrap_or(0).min(self.blocks.len() - 1);
            self.goto(idx);
        } else {
            self.current = 0;
        }
    }

    fn show_side(&mut self, side: DiffSide, cx: &mut Context<Self>) {
        if self.side != side {
            self.side = side;
            self.load(cx);
            cx.notify();
        }
    }

    fn toggle_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact != compact {
            self.compact = compact;
            let cur = self.current;
            self.rebuild_text(Some(cur));
            cx.notify();
        }
    }

    /// All / Staged / Unstaged, for a file with changes on both sides.
    fn sides(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.plain || self.staged != Staged::Partly {
            return None;
        }
        let t = theme(cx).clone();
        let button =
            |id: &'static str, label: &'static str, side: DiffSide, tip: &'static str, cx: &mut Context<Self>| {
                let on = self.side == side;
                div()
                    .id(id)
                    .relative()
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px_2()
                    .rounded_md()
                    .text_xs()
                    .cursor_pointer()
                    .text_color(if on { t.text } else { t.text_muted })
                    .child(row_wash(on, t.hover, t.active))
                    .child(label)
                    .tooltip(Tooltip::text(tip))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_side(side, cx)))
            };
        Some(
            div()
                .flex()
                .flex_none()
                .gap_0p5()
                .child(button("file-diff-all", "All", DiffSide::All, "Every change since the last commit", cx))
                .child(button("file-diff-staged", "Staged", DiffSide::Staged, "What the next commit gets", cx))
                .child(button("file-diff-unstaged", "Unstaged", DiffSide::Unstaged, "What isn't staged yet", cx))
                .into_any_element(),
        )
    }

    /// Full file / Changes toggle for text diffs with edits.
    fn mode_toggle(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.plain || !matches!(self.body, Body::Text) || self.blocks.is_empty() {
            return None;
        }
        let t = theme(cx).clone();
        let pill = |id: &'static str, label: &'static str, compact: bool, tip: &'static str, cx: &mut Context<Self>| {
            let on = self.compact == compact;
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .h(px(22.))
                .px_2()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .text_color(if on { t.text } else { t.text_muted })
                .child(row_wash(on, t.hover, t.active))
                .child(label)
                .tooltip(Tooltip::text(tip))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_compact(compact, cx)))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .gap_0p5()
                .child(pill("file-diff-full", "Full", false, "Show the whole file with changes highlighted", cx))
                .child(pill(
                    "file-diff-changes",
                    "Changes",
                    true,
                    "Show only changed hunks with 3 lines of context",
                    cx,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn active_rows(&self) -> Option<Range<usize>> {
        self.blocks.get(self.current).cloned()
    }

    fn goto(&mut self, n: usize) {
        if let Some(block) = self.blocks.get(n) {
            self.current = n;
            let row = block.start;
            self.scroll.scroll_to_item(row.saturating_sub(CONTEXT_ABOVE), ScrollStrategy::Top);
            self.caret = Caret::at(kynex_core::file_view::caret::Pos::new(row, 0));
        }
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.blocks.len();
        if n == 0 {
            return;
        }
        self.goto(if forward { (self.current + 1) % n } else { (self.current + n - 1) % n });
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        if k.key == "escape" && self.menu.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let forward = match k.key.as_str() {
            "f7" if !m.control && !m.alt => Some(!m.shift),
            "down" if m.alt && !cfg!(target_os = "macos") => Some(true),
            "up" if m.alt && !cfg!(target_os = "macos") => Some(false),
            "n" | "j" if !m.control && !m.alt && !m.platform => Some(true),
            "p" | "k" if !m.control && !m.alt && !m.platform => Some(false),
            _ => None,
        };
        if let Some(forward) = forward {
            if matches!(self.body, Body::Text) {
                self.step(forward, cx);
            }
            cx.stop_propagation();
            return;
        }
        let handled = match self.body {
            Body::Text => self.text_key(ev, window, cx),
            Body::Pdf(_) => self.pdf_key(ev, cx),
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let (dir, name) = split_path(&self.path);
        let status = match (&self.raw_diff, &self.body) {
            (Some(d), _) if d.new_file => Some(("Added", t.success)),
            (Some(d), _) if d.deleted => Some(("Deleted", t.error)),
            (Some(d), _) if d.old_path.is_some() => Some(("Renamed", t.info)),
            (Some(_), _) => Some(("Modified", t.warning)),
            (None, Body::Pictures { before: Shown::Missing, .. }) => Some(("Added", t.success)),
            (None, Body::Pictures { after: Shown::Missing, .. }) => Some(("Deleted", t.error)),
            (None, Body::Pictures { .. }) => Some(("Modified", t.warning)),
            _ => None,
        };
        let text = matches!(self.body, Body::Text);
        let (added, removed) = self.raw_diff.as_ref().map_or((0, 0), |d| (d.added, d.removed));
        let status = status.filter(|_| !self.plain);
        let sides = self.sides(cx);
        let mode = self.mode_toggle(cx);
        let total = self.blocks.len();
        let counter: SharedString =
            if total == 0 { "No changes".into() } else { format!("{} of {total}", self.current + 1).into() };
        let pdf = self.pdf_controls(cx);

        let nav_button = |id: &'static str, ic: Icon, label: &'static str, forward: bool, tip_key: &'static str| {
            let title = if forward { "Next change" } else { "Previous change" };
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .h(px(24.))
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(t.border_variant)
                .text_xs()
                .text_color(if total > 0 { t.text } else { t.text_placeholder })
                .when(total > 0, |d| d.cursor_pointer().hover(|s| s.bg(t.hover)))
                .when(!forward, |d| d.child(icon(ic, t.text_muted).size_3()).child(label))
                .when(forward, |d| d.child(label).child(icon(ic, t.text_muted).size_3()))
                .tooltip(Tooltip::with_meta(title, tip_key))
                .on_click(cx.listener(move |this, _, _, cx| this.step(forward, cx)))
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(40.))
            .px_3()
            .border_b_1()
            .border_color(t.border_variant)
            .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(name))
            .child(div().min_w_0().truncate().text_xs().text_color(t.text_placeholder).child(dir))
            .when_some(status, |d, (label, color)| d.child(chip(label, color, &t)))
            .child(div().flex_1())
            .children(sides)
            .children(mode)
            .children(pdf)
            .when(text && !self.plain, |d| {
                d.child(counts(added, removed, &t))
                    .child(nav_button("file-diff-prev", Icon::ArrowUp, "Prev", false, "P · K · Shift+F7"))
                    .child(div().flex_none().text_xs().text_color(t.text_muted).child(counter))
                    .child(nav_button("file-diff-next", Icon::ArrowDown, "Next", true, "N · J · F7"))
            })
            .when(self.plain, |d| {
                let (path, line) = (self.root.join(&self.path), self.line);
                d.child(
                    icon_button("file-diff-editor", Icon::Code, cx)
                        .tooltip(Tooltip::text("Open in editor"))
                        .on_click(move |_, _, cx| crate::file_links::open(path.clone(), line, None, cx)),
                )
            })
            .child(
                icon_button("file-diff-close", Icon::Close, cx)
                    .tooltip(Tooltip::with_meta("Close", "Esc"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(FileDiffEvent::Close))),
            )
            .into_any_element()
    }
}

/// A message in the middle of the body.
pub(super) fn note(text: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
    div().flex_1().flex().items_center().justify_center().p_4().text_sm().text_color(color).child(text.into())
}

impl Focusable for FileDiffView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FileDiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        let t = theme(cx).clone();
        let header = self.header(cx);
        let body = match &self.body {
            Body::Failed(e) => note(e.clone(), t.error).into_any_element(),
            Body::Loading => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(spinner("file-diff-loading", t.text_placeholder, px(16.)))
                .into_any_element(),
            Body::Text if self.state.rows().is_empty() => note("Empty file", t.text_placeholder).into_any_element(),
            Body::Text => self.render_text(window, cx),
            Body::Pictures { .. } => self.render_pictures(cx),
            Body::Pdf(_) => self.render_pdf(cx),
            Body::Binary { size } => self.render_binary("Binary file", *size, cx),
            Body::TooLarge { size } => self.render_binary("Too large to show", *size, cx),
        };
        let menu = self.render_text_menu(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(header)
            .child(body)
            .children(menu)
    }
}

/// Builds the change-block index and highlighted diff rows for `raw` (safe to run off the UI thread).
fn build_text_diff(raw: &FileDiff, compact: bool, plain: bool) -> (Vec<Range<usize>>, DiffState) {
    let mut shown = if compact && !plain && (raw.added > 0 || raw.removed > 0) {
        git::compact_diff(raw, COMPACT_CONTEXT)
    } else {
        raw.clone()
    };
    if plain || !compact {
        // Whole-file view needs no `@@ ... @@` banner row at the top.
        shown.hunks.iter_mut().for_each(|h| h.header.clear());
    }
    let mut blocks = Vec::new();
    let mut row = 0;
    for h in &shown.hunks {
        if !h.header.is_empty() {
            row += 1;
        }
        for blk in git::extract_change_blocks(&h.lines) {
            blocks.push((row + blk.lines.start)..(row + blk.lines.end));
        }
        row += h.lines.len();
    }
    let state = DiffState::new(std::slice::from_ref(&shown), false);
    (blocks, state)
}
