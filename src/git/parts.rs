//! The parts of the Git view the Git pane hosts: its state read from outside, staging and
//! discarding by path, the commit box and the notices (an error, conflicts). The pane keeps
//! one `GitView` per worktree and draws these pieces of it, so both act the same way.

use std::time::Instant;

use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*};
use kynex_core::git::{self, FileStatus, Status};

use super::{GitEvent, GitView, RefreshKind, Selection, Tab};
use crate::theme::theme;
use crate::ui::{Icon, icon, icon_button};

impl GitView {
    /// The operation in flight ("Committing", "Pushing"…), if any.
    pub fn busy(&self) -> Option<SharedString> {
        self.busy.clone()
    }

    /// Drawn somewhere: keeps the periodic re-read going while visible and focused.
    pub(crate) fn touch(&mut self, cx: &mut Context<Self>) {
        self.drawn = Some(Instant::now());
        self.ensure_polling(cx);
    }

    /// Stages `paths` (pathspecs: files or folders), or unstages them.
    pub fn stage_paths(&mut self, paths: Vec<String>, unstage: bool, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let label = if unstage { "Unstaging" } else { "Staging" };
        self.enqueue_op(
            label,
            RefreshKind::StatusOnly,
            cx,
            move |root| if unstage { git::unstage(root, &paths) } else { git::stage(root, &paths) },
            |_, _| {},
        );
    }

    /// Stages every change, or unstages everything.
    pub fn stage_everything(&mut self, unstage: bool, cx: &mut Context<Self>) {
        let label = if unstage { "Unstaging" } else { "Staging" };
        self.enqueue_op(
            label,
            RefreshKind::StatusOnly,
            cx,
            move |root| if unstage { git::unstage_all(root) } else { git::stage_all(root) },
            |_, _| {},
        );
    }

    /// Throws away the unstaged changes of `files` (batched); untracked ones are deleted.
    pub fn discard_files(&mut self, files: Vec<FileStatus>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.enqueue_op(
            "Discarding",
            RefreshKind::StatusOnly,
            cx,
            move |root| git::discard_many(root, &files),
            |_, _| {},
        );
    }

    /// Reverts both staged and unstaged changes of `files` back to `HEAD` (batched, deleting new files).
    pub fn discard_all_files(&mut self, files: Vec<FileStatus>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.enqueue_op(
            "Discarding",
            RefreshKind::StatusOnly,
            cx,
            move |root| git::discard_all_many(root, &files),
            |_, _| {},
        );
    }

    /// Deletes `files` from disk (batched, unstaging newly added staged files).
    pub fn delete_files(&mut self, files: Vec<FileStatus>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.enqueue_op(
            "Deleting",
            RefreshKind::StatusOnly,
            cx,
            move |root| git::delete_files(root, &files),
            |_, _| {},
        );
    }

    /// Reports a non-git error (such as opening an external editor) in the Git pane's notice banner.
    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    /// The commit box: message, Amend, and Commit (or Commit all with nothing staged).
    pub fn render_commit_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.touch(cx);
        let (staged, unstaged) = self.status.as_ref().map_or((0, 0), |s| (s.staged().count(), s.unstaged().count()));
        self.commit_box(staged, unstaged, window, cx).into_any_element()
    }

    /// The bar with the branch picker, how the branch stands against its upstream, and
    /// fetch / pull / push; `compact` folds it to icons for a narrow pane.
    pub fn render_sync_bar(&mut self, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.touch(cx);
        self.render_top_bar(compact, false, window, cx).into_any_element()
    }

    /// The commit list of the branch, narrow; a click asks for the commit's details
    /// ([`GitEvent::ShowDetail`]), drawn by [`Self::render_detail`].
    pub fn render_history_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.touch(cx);
        self.render_history(cx)
    }

    /// The Branches tab: local and remote branches with their menus (switch, rename,
    /// publish, compare, delete…), the worktrees, and a new branch or worktree.
    pub fn render_branches_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.touch(cx);
        if self.tab != Tab::Branches {
            self.tab = Tab::Branches;
            self.load_branches(false, cx);
        }
        self.render_branches(window, cx)
    }

    /// Over the hosting pane: "Deleted N branches · Undo", and a delete's confirmation.
    pub fn render_overlays(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.render_undo(cx).into_iter().chain(self.render_confirm(cx)).collect()
    }

    /// What is picked (a commit, a branch to compare) with its diff, for a modal.
    pub fn render_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_diff(cx)
    }

    /// What [`Self::render_detail`] shows, in a word.
    pub fn detail_title(&self) -> &'static str {
        match self.selected {
            Some(Selection::Compare(_)) => "Compare",
            _ => "Commit",
        }
    }

    /// What went wrong last (until dismissed), and a note while there are conflicts.
    pub fn render_notices(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let mut out = Vec::new();
        if let Some(e) = self.error.clone() {
            out.push(
                div()
                    .flex()
                    .flex_none()
                    .items_start()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(t.border_variant)
                    .bg(t.error.opacity(0.08))
                    .child(icon(Icon::Dot, t.error).size_3().mt_1())
                    .child(div().flex_1().min_w_0().text_sm().text_color(t.text).child(e))
                    .child(icon_button("git-dismiss-error", Icon::Close, cx).on_click(cx.listener(|this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    })))
                    .into_any_element(),
            );
        }
        if self.status.as_ref().is_some_and(Status::has_conflicts) {
            out.push(
                div()
                    .flex_none()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(t.border_variant)
                    .bg(t.warning.opacity(0.08))
                    .text_sm()
                    .child("Conflicts: resolve the files marked ! in your editor, then stage them to continue.")
                    .into_any_element(),
            );
        }
        out
    }

    /// Tells whoever hosts the view that the repository changed under it.
    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(GitEvent::Changed);
    }
}
