//! The right-hand side: a diff as fixed-height rows (file headers, hunk
//! headers, numbered lines) in a virtualized list, under a header for the
//! selected file or commit.

use std::ops::Range;
use std::sync::Arc;

use crate::ui::px;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, ListHorizontalSizingBehavior, SharedString, StyledText, div, prelude::*,
    uniform_list,
};
use kynex_core::fmt::ago_unix;
use kynex_core::git::{self, FileDiff, LineKind};
use kynex_core::highlight::{self, Lang, Side, Token};

use super::overview_bar::{HBAR_HEIGHT, MarkKind, OVERVIEW_WIDTH, OverviewMark, horizontal_bar, overview_bar};
use super::{GitView, Selection};
use crate::theme::{Palette, mono, theme};
use crate::ui::{Icon, Tooltip, code, icon, outline_button, spinner};

pub(crate) const ROW_HEIGHT: f32 = 20.;
/// Left diff indicator bar, two line-number columns, and the +/- sign.
pub(crate) const GUTTER: f32 = 108.;
/// The code's font size, in pixels.
pub(crate) const TEXT_SIZE: f32 = 12.5;

#[derive(Clone)]
pub(crate) enum Row {
    File {
        path: SharedString,
        old_path: Option<SharedString>,
        added: usize,
        removed: usize,
    },
    Hunk(SharedString),
    Line {
        kind: LineKind,
        old: Option<u32>,
        new: Option<u32>,
        text: SharedString,
        tokens: Arc<[(Range<usize>, Token)]>,
        word_diffs: Arc<[Range<usize>]>,
    },
    Note(SharedString),
}

/// A loaded diff, flattened into rows.
#[derive(Default)]
pub struct DiffState {
    rows: Arc<Vec<Row>>,
    marks: Arc<Vec<OverviewMark>>,
    /// The row with the most characters, which sizes the list's width.
    widest: usize,
    added: usize,
    removed: usize,
    loading: bool,
    error: Option<String>,
}

impl DiffState {
    pub fn loading() -> Self {
        Self { loading: true, ..Default::default() }
    }

    pub fn failed(error: String) -> Self {
        Self { error: Some(error), ..Default::default() }
    }

    pub(crate) fn rows(&self) -> Arc<Vec<Row>> {
        self.rows.clone()
    }

    pub(crate) fn marks(&self) -> Arc<Vec<OverviewMark>> {
        self.marks.clone()
    }

    /// Index of the row with the most characters, which sizes the list's width.
    pub(crate) fn widest(&self) -> usize {
        self.widest
    }

    /// `headers` adds a row naming each file, for diffs with more than one.
    pub fn new(files: &[FileDiff], headers: bool) -> Self {
        let mut rows = Vec::new();
        for f in files {
            if headers {
                rows.push(Row::File {
                    path: f.path.clone().into(),
                    old_path: f.old_path.clone().map(Into::into),
                    added: f.added,
                    removed: f.removed,
                });
            }
            if f.binary {
                rows.push(Row::Note("Binary file".into()));
            } else if f.hunks.is_empty() {
                rows.push(Row::Note(
                    if f.old_path.is_some() { "Renamed, no content changes" } else { "No content changes" }.into(),
                ));
            }
            let lang = Lang::from_path(&f.path);
            for h in &f.hunks {
                // A hunk without a header (a plain file) has no row for it.
                if !h.header.is_empty() {
                    rows.push(Row::Hunk(h.header.clone().into()));
                }
                // Tabs would render as nothing.
                let texts: Vec<String> = h.lines.iter().map(|l| l.text.replace('\t', "    ")).collect();
                let mut tokens = lang
                    .map(|lang| {
                        let sides = h.lines.iter().zip(&texts).map(|(l, t)| (side(l.kind), t.as_str()));
                        highlight::diff(lang, sides)
                    })
                    .unwrap_or_default()
                    .into_iter();
                let pairs: Vec<(LineKind, &str)> =
                    h.lines.iter().zip(&texts).map(|(l, t)| (l.kind, t.as_str())).collect();
                let mut word_diffs = git::compute_hunk_word_diffs(&pairs).into_iter();
                rows.extend(h.lines.iter().zip(texts).map(|(l, text)| Row::Line {
                    kind: l.kind,
                    old: l.old,
                    new: l.new,
                    text: text.into(),
                    tokens: tokens.next().unwrap_or_default().into(),
                    word_diffs: word_diffs.next().unwrap_or_default().into(),
                }));
            }
        }
        let marks = collect_marks(&rows);
        let width = |r: &Row| match r {
            Row::Line { text, .. } | Row::Hunk(text) | Row::Note(text) => text.len(),
            Row::File { path, .. } => path.len(),
        };
        let widest = rows.iter().enumerate().max_by_key(|(_, r)| width(r)).map_or(0, |(i, _)| i);
        Self {
            widest,
            added: files.iter().map(|f| f.added).sum(),
            removed: files.iter().map(|f| f.removed).sum(),
            rows: Arc::new(rows),
            marks: Arc::new(marks),
            loading: false,
            error: None,
        }
    }
}

fn collect_marks(rows: &[Row]) -> Vec<OverviewMark> {
    let mut marks: Vec<OverviewMark> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let kind = match row {
            Row::Line { kind: LineKind::Added, .. } => MarkKind::Added,
            Row::Line { kind: LineKind::Removed, .. } => MarkKind::Removed,
            _ => continue,
        };
        if let Some(last) = marks.last_mut()
            && last.kind == kind
            && last.end == i
        {
            last.end = i + 1;
        } else {
            marks.push(OverviewMark { start: i, end: i + 1, kind });
        }
    }
    marks
}

impl GitView {
    pub(super) fn render_diff(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let Some(selection) = self.selected.clone() else {
            let hint = match self.tab {
                super::Tab::Changes => "Select a file to see its changes",
                super::Tab::History => "Select a commit to see what it changed",
                super::Tab::Branches => "Select a branch to see what it changes",
            };
            return centered(hint, &t).into_any_element();
        };
        let header = match &selection {
            Selection::File { path, staged } => self.file_header(path, *staged, cx).into_any_element(),
            Selection::Commit(_) => self.commit_header(cx),
            Selection::Compare(branch) => self.compare_header(branch, cx),
        };
        let body = if let Some(e) = &self.diff.error {
            centered(e.clone(), &t).text_color(t.error).into_any_element()
        } else if self.diff.loading {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(spinner("diff-loading", t.text_placeholder, px(16.)))
                .into_any_element()
        } else if self.diff.rows.is_empty() {
            centered("No changes", &t).into_any_element()
        } else {
            let rows = self.diff.rows.clone();
            let total = rows.len();
            let marks = self.diff.marks.clone();
            let t2 = t.clone();
            let scroll = self.diff_scroll.clone();
            let list = uniform_list("git-diff", total, move |range, _, _| {
                // Rows are drawn after this frame's scroll is settled, so the
                // gutter can stay put by moving back as far as the list moved.
                let scrolled = -f32::from(scroll.0.borrow().base_handle.offset().x);
                range.map(|i| render_row(&rows[i], scrolled, false, &t2)).collect()
            })
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(Some(self.diff.widest))
            .track_scroll(&self.diff_scroll)
            .flex_1();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(div().flex().flex_col().flex_1().min_w_0().min_h_0().child(list))
                        .child(overview_bar("git-diff-overview", self.diff_scroll.clone(), total, marks, None)),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .h(px(HBAR_HEIGHT))
                        .child(
                            div().flex_1().min_w_0().child(horizontal_bar("git-diff-hbar", self.diff_scroll.clone())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(OVERVIEW_WIDTH))
                                .h_full()
                                .bg(t.panel)
                                .border_t_1()
                                .border_l_1()
                                .border_color(t.border_variant),
                        ),
                )
                .into_any_element()
        };
        div().flex().flex_col().size_full().child(header).child(body).into_any_element()
    }

    fn file_header(&mut self, path: &str, staged: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx).clone();
        let (dir, name) = split_path(path);
        let (added, removed) = (self.diff.added, self.diff.removed);
        let file = path.to_string();
        let toggle = outline_button("diff-stage-toggle", if staged { "Unstage" } else { "Stage" }, cx)
            .tooltip(Tooltip::text(if staged {
                "Take this file out of the next commit"
            } else {
                "Add this file to the next commit"
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let paths = vec![file.clone()];
                let label = if staged { "Unstaging" } else { "Staging" };
                this.run(
                    label,
                    cx,
                    move |root| if staged { git::unstage(root, &paths) } else { git::stage(root, &paths) },
                    |_, _| {},
                );
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(36.))
            .px_3()
            .border_b_1()
            .border_color(t.border_variant)
            .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(name))
            .child(div().min_w_0().truncate().text_xs().text_color(t.text_placeholder).child(dir))
            .child(chip(if staged { "Staged" } else { "Unstaged" }, if staged { t.success } else { t.text_muted }, &t))
            .child(div().flex_1())
            .child(counts(added, removed, &t))
            .child(toggle)
    }

    /// `main ← feature`: what the branch changed since it left the default branch.
    fn compare_header(&mut self, branch: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let base = self.branch_tab.overview.as_ref().and_then(|o| o.default.clone()).unwrap_or_default();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(36.))
            .px_3()
            .border_b_1()
            .border_color(t.border_variant)
            .child(icon(Icon::GitBranch, t.text_muted).size_3p5())
            .child(div().font_family(mono()).text_sm().text_color(t.text_muted).child(base))
            .child(div().text_sm().text_color(t.text_placeholder).child("←"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono())
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(branch.to_string()),
            )
            .child(div().flex_1())
            .child(files_label(&self.diff))
            .child(counts(self.diff.added, self.diff.removed, &t))
            .into_any_element()
    }

    fn commit_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let Some(d) = &self.detail else { return div().into_any_element() };
        let c = &d.commit;
        let sha = c.sha.clone();
        let parents = c.parents.iter().map(|p| p.chars().take(7).collect::<String>()).collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1p5()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(t.border_variant)
            .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(c.subject.clone()))
            .when(!d.body.is_empty(), |el| {
                el.child(
                    div()
                        .id("commit-body")
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .text_sm()
                        .text_color(t.text_muted)
                        .child(d.body.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_2()
                    .gap_y_1()
                    .pt_0p5()
                    .text_xs()
                    .text_color(t.text_muted)
                    .child(div().text_color(t.text).child(c.author.clone()))
                    .child(div().text_color(t.text_placeholder).child(d.email.clone()))
                    .child("·")
                    .child(ago_unix(c.time))
                    .child("·")
                    .child(
                        div()
                            .id("commit-sha")
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover))
                            .font_family(mono())
                            .child(c.short.clone())
                            .child(icon(Icon::Copy, t.text_placeholder).size_3())
                            .tooltip(Tooltip::text("Copy the full hash"))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(sha.clone()))
                            }),
                    )
                    .when(parents.len() > 1, |el| el.child(format!("merge of {}", parents.join(" + "))))
                    .child(div().flex_1())
                    .child(files_label(&self.diff))
                    .child(counts(self.diff.added, self.diff.removed, &t)),
            )
            .into_any_element()
    }
}

fn files_label(diff: &DiffState) -> String {
    let n = diff.rows.iter().filter(|r| matches!(r, Row::File { .. })).count();
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// `scrolled`: how far the list is scrolled sideways.
/// `active`: whether this row belongs to the currently focused change hunk.
pub(crate) fn render_row(row: &Row, scrolled: f32, active: bool, t: &Palette) -> AnyElement {
    // The font is set here, not on the list: the list measures its widest row
    // outside its own text style, and that width is how far it scrolls.
    let base = div()
        .flex()
        .items_center()
        .h(px(ROW_HEIGHT))
        .min_w_full()
        .whitespace_nowrap()
        .font_family(mono())
        .text_size(px(TEXT_SIZE));
    match row {
        Row::File { path, old_path, added, removed } => base
            .mt_px()
            .px_3()
            .gap_2()
            .bg(t.panel)
            .border_t_1()
            .border_color(t.border_variant)
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text)
            .child(icon(Icon::Code, t.text_muted).size_3())
            .child(match old_path {
                Some(old) => format!("{old} → {path}"),
                None => path.to_string(),
            })
            .child(counts(*added, *removed, t))
            .into_any_element(),
        Row::Hunk(header) => base
            .pl(px(GUTTER))
            .bg(t.info.opacity(0.07))
            .text_color(t.info.opacity(0.85))
            .child(header.clone())
            .into_any_element(),
        Row::Note(text) => {
            base.pl(px(GUTTER)).text_color(t.text_placeholder).italic().child(text.clone()).into_any_element()
        }
        Row::Line { kind, old, new, text, tokens, word_diffs } => {
            let (bg, gutter_tint, bar_color, word_bg, sign, fg) = match kind {
                LineKind::Added => (
                    Some(t.diff_add),
                    Some(t.success.opacity(0.12)),
                    Some(if active { t.accent } else { t.success }),
                    Some(t.diff_add_word()),
                    "+",
                    t.text,
                ),
                LineKind::Removed => (
                    Some(t.diff_del),
                    Some(t.error.opacity(0.12)),
                    Some(if active { t.accent } else { t.error }),
                    Some(t.diff_del_word()),
                    "-",
                    t.text,
                ),
                LineKind::Context => (None, None, None, None, " ", t.text_muted),
                LineKind::NoNewline => (None, None, None, None, " ", t.text_placeholder),
            };
            let number = |n: Option<u32>| {
                div()
                    .w(px(44.))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr_2()
                    .text_color(t.text_placeholder)
                    .when_some(gutter_tint, |d, g| d.bg(g))
                    .child(n.map(|n| n.to_string()).unwrap_or_default())
            };
            // Numbers, diff indicator bar and sign stay at the left edge while code scrolls
            // under them, so they need an opaque background: the editor's, then the row's.
            let gutter = div().absolute().top_0().left(px(scrolled)).h_full().bg(t.editor).child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .when_some(bg, |d, bg| d.bg(bg))
                    .child(div().w(px(4.)).h_full().flex_none().when_some(bar_color, |d, c| d.bg(c)))
                    .child(number(*old))
                    .child(number(*new))
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_color(match kind {
                                LineKind::Added => t.success,
                                LineKind::Removed => t.error,
                                _ => t.text_placeholder,
                            })
                            .child(sign),
                    ),
            );
            let highlights = match word_bg {
                Some(wbg) if !word_diffs.is_empty() => {
                    code::diff_styles(tokens, word_diffs, text.len(), &t.syntax, wbg)
                }
                _ => code::styles(tokens, &t.syntax),
            };
            base.relative()
                .pl(px(GUTTER))
                .when_some(bg, |d, bg| d.bg(bg))
                .child(
                    div()
                        .pr_4()
                        .text_color(fg)
                        .when(*kind == LineKind::NoNewline, |d| d.italic())
                        .child(StyledText::new(text.clone()).with_highlights(highlights)),
                )
                .child(gutter)
                .into_any_element()
        }
    }
}

/// Which side of the diff a line is on, for highlighting each side's code.
fn side(kind: LineKind) -> Side {
    match kind {
        LineKind::Added => Side::New,
        LineKind::Removed => Side::Old,
        LineKind::Context | LineKind::NoNewline => Side::Both,
    }
}

/// `+12 −3` in green and red.
pub(crate) fn counts(added: usize, removed: usize, t: &Palette) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_none()
        .gap_1p5()
        .font_family(mono())
        .text_xs()
        .when(added > 0, |d| d.child(div().text_color(t.success).child(format!("+{added}"))))
        .when(removed > 0, |d| d.child(div().text_color(t.error).child(format!("−{removed}"))))
}

pub(crate) fn chip(label: &'static str, color: Hsla, t: &Palette) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .px_1p5()
        .rounded_sm()
        .border_1()
        .border_color(t.border_variant)
        .text_xs()
        .text_color(color)
        .child(label)
}

fn centered(text: impl Into<SharedString>, t: &Palette) -> gpui::Div {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .text_sm()
        .text_color(t.text_placeholder)
        .child(text.into())
}

/// `src/app/mod.rs` → (`src/app`, `mod.rs`).
pub(crate) fn split_path(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (dir.to_string(), name.to_string()),
        None => (String::new(), path.to_string()),
    }
}
