//! What the Git pane does to its files: a row's box stages it (a folder, all below it) or
//! unstages it, Stage all / Unstage all / Discard all, hover Undo/Delete buttons with inline
//! confirmation, and a row's right-click menu (stage, diff, open in editor, reveal, copy path,
//! discard/undo, delete file). Everything runs through the worktree's [`GitView`], so one
//! operation runs at a time and its errors show the same way.

use std::path::PathBuf;

use gpui::{
    AnyElement, ClipboardItem, Context, Entity, Pixels, Point, SharedString, anchored, deferred, div, prelude::*,
};
use kynex_core::git::{Change, Staged, Target, TreeStatus, files_of, stage_paths};

use super::{GitPane, GitPaneEvent};
use crate::git::GitView;
use crate::theme::theme;
use crate::ui::{Icon, Tooltip, divider, ghost_button, icon_button, menu_item, popover, px};

/// A row, by path: the rows may be rebuilt under a menu or a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Owned {
    File(String),
    Folder(String),
}

impl Owned {
    fn path(&self) -> &str {
        match self {
            Owned::File(p) | Owned::Folder(p) => p,
        }
    }
}

/// A row's right-click menu, where it was opened.
pub(super) struct RowMenu {
    what: Owned,
    at: Point<Pixels>,
}

/// What a menu item does.
type MenuAction = Box<dyn Fn(&mut GitPane, &mut Context<GitPane>)>;

/// Which destructive operation is awaiting a second click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ConfirmAction {
    /// Throws away unstaged changes only (deletes untracked files).
    DiscardUnstaged,
    /// Reverts both staged and unstaged changes back to `HEAD` (deletes untracked/added files).
    DiscardAll,
    /// Deletes the file(s) from disk.
    DeleteFile,
}

/// What a pending confirmation acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ConfirmTarget {
    Row(Owned),
    All,
}

/// A pending destructive action awaiting its confirmation click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Confirm {
    pub target: ConfirmTarget,
    pub action: ConfirmAction,
}

impl GitPane {
    /// The files `what` covers, as indices into `files`.
    fn covered(&self, what: &Owned) -> Vec<usize> {
        match what {
            Owned::File(p) => self.files.iter().position(|f| f.path == *p).into_iter().collect(),
            Owned::Folder(p) => files_of(&self.files, Target::Folder(p)),
        }
    }

    /// How much of `what` is staged (uses cached folder state when available).
    pub(super) fn staged_of(&self, what: &Owned) -> Staged {
        if let Owned::Folder(p) = what
            && let Some(&state) = self.folder_staged.get(p)
        {
            return state;
        }
        let states: Vec<Staged> = self.covered(what).into_iter().map(|i| self.files[i].staged()).collect();
        if states.iter().all(|s| *s == Staged::All) && !states.is_empty() {
            Staged::All
        } else if states.iter().all(|s| *s == Staged::No) {
            Staged::No
        } else {
            Staged::Partly
        }
    }

    /// Optimistically flips `indices` in `self.files` so checkboxes respond at 0 ms while
    /// the real git command runs in the background (reconciled once `load` completes).
    fn optimistic_stage(&mut self, indices: &[usize], unstage: bool, cx: &mut Context<Self>) {
        if indices.is_empty() {
            return;
        }
        let files = std::rc::Rc::make_mut(&mut self.files);
        let mut changed = false;
        for &i in indices {
            let Some(f) = files.get_mut(i) else { continue };
            if f.status == TreeStatus::Conflicted
                || f.worktree == Some(Change::Conflicted)
                || f.index == Some(Change::Conflicted)
            {
                continue;
            }
            if unstage {
                let next = f.worktree.or(f.index).map(|c| match c {
                    Change::Added | Change::Copied => Change::Untracked,
                    other => other,
                });
                if f.index.is_some() {
                    f.index = None;
                    f.worktree = next;
                    if f.worktree == Some(Change::Untracked) {
                        f.status = TreeStatus::Untracked;
                    }
                    changed = true;
                }
            } else {
                let next = f.index.or(f.worktree).map(|c| match c {
                    Change::Untracked => Change::Added,
                    other => other,
                });
                if f.worktree.is_some() {
                    f.index = next;
                    f.worktree = None;
                    if f.status == TreeStatus::Untracked {
                        f.status = TreeStatus::Added;
                    }
                    changed = true;
                }
            }
        }
        if changed {
            self.rebuild();
            cx.notify();
        }
    }

    /// A row's box: stages what isn't staged yet, or unstages it all if it all is.
    pub(super) fn click_box(&mut self, what: &Owned, cx: &mut Context<Self>) {
        let unstage = self.staged_of(what).unstages();
        self.stage(what, unstage, cx);
    }

    fn stage(&mut self, what: &Owned, unstage: bool, cx: &mut Context<Self>) {
        let target = match what {
            Owned::File(p) => match self.files.iter().position(|f| f.path == *p) {
                Some(i) => Target::File(i),
                None => return,
            },
            Owned::Folder(p) => Target::Folder(p),
        };
        let paths = stage_paths(&self.files, target, unstage);
        let covered = self.covered(what);
        self.confirm = None;
        self.optimistic_stage(&covered, unstage, cx);
        let view = self.view(cx);
        view.update(cx, |v, cx| v.stage_paths(paths, unstage, cx));
    }

    /// Executes a confirmed discard/undo/delete operation.
    pub(super) fn run_confirm(&mut self, confirm: Confirm, cx: &mut Context<Self>) {
        let indices: Vec<usize> = match &confirm.target {
            ConfirmTarget::Row(what) => self.covered(what),
            ConfirmTarget::All => (0..self.files.len()).collect(),
        };
        self.confirm = None;
        let view = self.view(cx);
        match confirm.action {
            ConfirmAction::DiscardUnstaged => {
                let files = indices
                    .into_iter()
                    .filter(|&i| self.files[i].discardable())
                    .map(|i| self.files[i].file_status())
                    .collect();
                view.update(cx, |v, cx| v.discard_files(files, cx));
            }
            ConfirmAction::DiscardAll => {
                let files = indices
                    .into_iter()
                    .filter(|&i| self.files[i].revertible())
                    .map(|i| self.files[i].file_status())
                    .collect();
                view.update(cx, |v, cx| v.discard_all_files(files, cx));
            }
            ConfirmAction::DeleteFile => {
                let files = indices
                    .into_iter()
                    .filter(|&i| self.files[i].exists_on_disk())
                    .map(|i| self.files[i].file_status())
                    .collect();
                view.update(cx, |v, cx| v.delete_files(files, cx));
            }
        }
        cx.notify();
    }

    /// The primary hover Undo/Delete button for a file or folder row.
    pub(super) fn hover_action(&self, what: &Owned) -> Option<(ConfirmAction, Icon, &'static str)> {
        let covered = self.covered(what);
        let revertible: Vec<usize> = covered.iter().copied().filter(|&i| self.files[i].revertible()).collect();
        if revertible.is_empty() {
            return None;
        }
        let all_new = revertible.iter().all(|&i| self.files[i].is_new());
        if all_new {
            let tip = match what {
                Owned::File(_) => "Delete new file",
                Owned::Folder(_) => "Delete new files in this folder",
            };
            return Some((ConfirmAction::DiscardAll, Icon::Trash, tip));
        }
        let any_unstaged = covered.iter().any(|&i| self.files[i].discardable());
        let any_staged = covered.iter().any(|&i| self.files[i].staged() != Staged::No);
        if any_unstaged {
            let tip = match (what, any_staged) {
                (Owned::File(_), true) => "Discard unstaged changes",
                (Owned::File(_), false) => "Discard changes",
                (Owned::Folder(_), true) => "Discard unstaged changes in this folder",
                (Owned::Folder(_), false) => "Discard changes in this folder",
            };
            Some((ConfirmAction::DiscardUnstaged, Icon::Undo, tip))
        } else {
            let tip = match what {
                Owned::File(_) => "Undo staged changes",
                Owned::Folder(_) => "Undo staged changes in this folder",
            };
            Some((ConfirmAction::DiscardAll, Icon::Undo, tip))
        }
    }

    /// Label and tooltip for the inline confirmation chip of `confirm`.
    pub(super) fn confirm_words(&self, confirm: &Confirm) -> Option<(&'static str, &'static str)> {
        match (&confirm.target, &confirm.action) {
            (ConfirmTarget::All, ConfirmAction::DiscardAll) => {
                let rev: Vec<usize> = (0..self.files.len()).filter(|&i| self.files[i].revertible()).collect();
                if rev.is_empty() {
                    return None;
                }
                let all_new = rev.iter().all(|&i| self.files[i].is_new());
                Some(if all_new {
                    ("Delete all?", "Delete every new file in this worktree")
                } else {
                    ("Discard all?", "Revert all changes and delete new files")
                })
            }
            (ConfirmTarget::Row(what), ConfirmAction::DeleteFile) => {
                let any = self.covered(what).into_iter().any(|i| self.files[i].exists_on_disk());
                if !any {
                    return None;
                }
                Some(match what {
                    Owned::File(_) => ("Delete file?", "Delete this file from disk"),
                    Owned::Folder(_) => ("Delete files?", "Delete these files from disk"),
                })
            }
            (ConfirmTarget::Row(what), ConfirmAction::DiscardUnstaged) => {
                let files: Vec<usize> =
                    self.covered(what).into_iter().filter(|&i| self.files[i].discardable()).collect();
                if files.is_empty() {
                    return None;
                }
                let all_new = files.iter().all(|&i| self.files[i].status == TreeStatus::Untracked);
                Some(match (what, all_new) {
                    (Owned::File(_), true) => ("Delete?", "Delete this new file"),
                    (Owned::File(_), false) => ("Discard?", "Discard unstaged changes"),
                    (Owned::Folder(_), true) => ("Delete?", "Delete the new files in this folder"),
                    (Owned::Folder(_), false) => ("Discard?", "Discard unstaged changes in this folder"),
                })
            }
            (ConfirmTarget::Row(what), ConfirmAction::DiscardAll) => {
                let files: Vec<usize> =
                    self.covered(what).into_iter().filter(|&i| self.files[i].revertible()).collect();
                if files.is_empty() {
                    return None;
                }
                let all_new = files.iter().all(|&i| self.files[i].is_new());
                let only_staged = files.iter().all(|&i| !self.files[i].discardable());
                Some(match (what, all_new, only_staged) {
                    (Owned::File(_), true, _) => ("Delete?", "Delete this new file"),
                    (Owned::Folder(_), true, _) => ("Delete?", "Delete the new files in this folder"),
                    (Owned::File(_), false, true) => ("Undo?", "Revert staged changes back to HEAD"),
                    (Owned::Folder(_), false, true) => ("Undo?", "Revert staged changes in this folder"),
                    (Owned::File(_), false, false) => ("Discard all?", "Revert all changes back to HEAD"),
                    (Owned::Folder(_), false, false) => ("Discard all?", "Revert all changes in this folder"),
                })
            }
            (ConfirmTarget::All, _) => None,
        }
    }

    pub(super) fn open_menu(&mut self, what: Owned, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.confirm = None;
        self.menu = Some(RowMenu { what, at });
        cx.notify();
    }

    /// Runs an OS opener (editor / file manager) off the UI thread, surfacing errors in the notice bar.
    fn open_external(&mut self, path: PathBuf, reveal: bool, cx: &mut Context<Self>) {
        let view = self.view(cx);
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_spawn(async move {
                    if reveal {
                        kynex_core::open::reveal(&path)
                    } else {
                        kynex_core::open::open_file(&path, None, None)
                    }
                })
                .await;
            if let Err(e) = res {
                view.update(cx, |v, cx| v.set_error(e, cx));
            }
        })
        .detach();
    }

    /// The open row menu: stage, unstage, diff/open/reveal/copy, discard/undo, delete file.
    pub(super) fn render_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let (what, at) = (menu.what.clone(), menu.at);
        let t = theme(cx).clone();
        let staged = self.staged_of(&what);
        let covered = self.covered(&what);
        let mut items: Vec<AnyElement> = Vec::new();
        let make_item = |id: &str, label: String, danger: bool, f: MenuAction, cx: &mut Context<Self>| {
            menu_item(SharedString::from(format!("git-pane-menu-{id}")), label, false, cx)
                .when(danger, |d| d.text_color(t.error))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.menu = None;
                    f(this, cx);
                    cx.notify();
                }))
                .into_any_element()
        };

        if staged != Staged::All {
            let w = what.clone();
            let label = if staged == Staged::Partly { "Stage the rest" } else { "Stage" };
            items.push(make_item(
                "stage",
                label.into(),
                false,
                Box::new(move |this, cx| this.stage(&w, false, cx)),
                cx,
            ));
        }
        if staged != Staged::No {
            let w = what.clone();
            items.push(make_item(
                "unstage",
                "Unstage".into(),
                false,
                Box::new(move |this, cx| this.stage(&w, true, cx)),
                cx,
            ));
        }

        if !items.is_empty() {
            items.push(div().my_1().child(divider(cx)).into_any_element());
        }

        let full_path = self.selected.join(what.path());
        if let Owned::File(path) = &what
            && let Some(f) = self.files.iter().find(|f| f.path == *path)
        {
            let (root, p, untracked, f_staged, on_disk) = (
                self.selected.clone(),
                path.clone(),
                f.status == TreeStatus::Untracked,
                f.staged(),
                f.exists_on_disk(),
            );
            items.push(make_item(
                "diff",
                "Open diff".into(),
                false,
                Box::new(move |_, cx| {
                    cx.emit(GitPaneEvent::OpenFile { root: root.clone(), path: p.clone(), untracked, staged: f_staged })
                }),
                cx,
            ));
            if on_disk {
                let editor_path = full_path.clone();
                items.push(make_item(
                    "editor",
                    "Open in editor".into(),
                    false,
                    Box::new(move |this, cx| this.open_external(editor_path.clone(), false, cx)),
                    cx,
                ));
            }
        }
        if covered.iter().any(|&i| self.files[i].exists_on_disk()) {
            let reveal_path = full_path.clone();
            items.push(make_item(
                "reveal",
                "Reveal in file manager".into(),
                false,
                Box::new(move |this, cx| this.open_external(reveal_path.clone(), true, cx)),
                cx,
            ));
        }
        {
            let rel = what.path().to_string();
            items.push(make_item(
                "copy-path",
                "Copy relative path".into(),
                false,
                Box::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(rel.clone()))),
                cx,
            ));
        }

        let revertible: Vec<usize> = covered.iter().copied().filter(|&i| self.files[i].revertible()).collect();
        let any_unstaged = covered.iter().any(|&i| self.files[i].discardable());
        let any_staged = covered.iter().any(|&i| self.files[i].staged() != Staged::No);
        let all_new = !revertible.is_empty() && revertible.iter().all(|&i| self.files[i].is_new());
        let any_tracked_on_disk = covered.iter().any(|&i| !self.files[i].is_new() && self.files[i].exists_on_disk());

        if !revertible.is_empty() || any_tracked_on_disk {
            items.push(div().my_1().child(divider(cx)).into_any_element());
        }

        if all_new {
            let w = what.clone();
            let label = match &what {
                Owned::File(_) => "Delete new file…",
                Owned::Folder(_) => "Delete new files…",
            };
            items.push(make_item(
                "discard-new",
                label.into(),
                true,
                Box::new(move |this, _| {
                    this.confirm =
                        Some(Confirm { target: ConfirmTarget::Row(w.clone()), action: ConfirmAction::DiscardAll });
                }),
                cx,
            ));
        } else if !revertible.is_empty() {
            if any_unstaged && any_staged {
                let w1 = what.clone();
                items.push(make_item(
                    "discard-unstaged",
                    "Discard unstaged changes…".into(),
                    true,
                    Box::new(move |this, _| {
                        this.confirm = Some(Confirm {
                            target: ConfirmTarget::Row(w1.clone()),
                            action: ConfirmAction::DiscardUnstaged,
                        });
                    }),
                    cx,
                ));
                let w2 = what.clone();
                items.push(make_item(
                    "discard-all",
                    "Discard all changes…".into(),
                    true,
                    Box::new(move |this, _| {
                        this.confirm =
                            Some(Confirm { target: ConfirmTarget::Row(w2.clone()), action: ConfirmAction::DiscardAll });
                    }),
                    cx,
                ));
            } else if any_unstaged {
                let w = what.clone();
                let label = match &what {
                    Owned::File(_) => "Discard changes…",
                    Owned::Folder(_) => "Discard changes in folder…",
                };
                items.push(make_item(
                    "discard",
                    label.into(),
                    true,
                    Box::new(move |this, _| {
                        this.confirm = Some(Confirm {
                            target: ConfirmTarget::Row(w.clone()),
                            action: ConfirmAction::DiscardUnstaged,
                        });
                    }),
                    cx,
                ));
            } else {
                let w = what.clone();
                let label = match &what {
                    Owned::File(_) => "Undo staged changes…",
                    Owned::Folder(_) => "Undo staged changes in folder…",
                };
                items.push(make_item(
                    "undo-staged",
                    label.into(),
                    true,
                    Box::new(move |this, _| {
                        this.confirm =
                            Some(Confirm { target: ConfirmTarget::Row(w.clone()), action: ConfirmAction::DiscardAll });
                    }),
                    cx,
                ));
            }
        }

        if any_tracked_on_disk {
            let w = what.clone();
            let label = match &what {
                Owned::File(_) => "Delete file from disk…",
                Owned::Folder(_) => "Delete files from disk…",
            };
            items.push(make_item(
                "delete-disk",
                label.into(),
                true,
                Box::new(move |this, _| {
                    this.confirm =
                        Some(Confirm { target: ConfirmTarget::Row(w.clone()), action: ConfirmAction::DeleteFile });
                }),
                cx,
            ));
        }

        Some(
            deferred(
                anchored().position(at).snap_to_window_with_margin(gpui::px(8.)).child(
                    popover(cx)
                        .id("git-pane-menu")
                        .w(px(230.))
                        .occlude()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            cx.notify();
                        }))
                        .children(items),
                ),
            )
            .into_any_element(),
        )
    }

    /// Above the tree: how many files changed, Collapse/Expand all, Stage all, Unstage all, Discard all.
    pub(super) fn render_tree_bar(&mut self, view: &Entity<GitView>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.loaded || self.files.is_empty() {
            return None;
        }
        let t = theme(cx).clone();
        let busy = view.read(cx).busy().is_some();
        let any_staged = self.files.iter().any(|f| f.staged() != Staged::No);
        let any_unstaged = self.files.iter().any(|f| f.staged() != Staged::All);
        let any_revertible = self.files.iter().any(|f| f.revertible());
        let has_folders = !self.all_folders.is_empty();
        let all_closed = self.all_folders_closed();
        let n = self.files.len();
        let button = |id: &'static str,
                      label: &'static str,
                      tip: &'static str,
                      unstage: bool,
                      on: bool,
                      cx: &mut Context<Self>| {
            let b = ghost_button(id, cx).text_xs().child(label);
            if !on {
                return b.opacity(0.5).cursor_default();
            }
            let view = view.clone();
            b.tooltip(Tooltip::text(tip)).on_click(cx.listener(move |this, _, _, cx| {
                this.confirm = None;
                let all: Vec<usize> = (0..this.files.len()).collect();
                this.optimistic_stage(&all, unstage, cx);
                view.update(cx, |v, cx| v.stage_everything(unstage, cx));
            }))
        };
        let confirming_all = self.confirm.as_ref().filter(|c| c.target == ConfirmTarget::All).cloned();
        let discard_all = any_revertible.then(|| match confirming_all.as_ref().and_then(|c| self.confirm_words(c)) {
            Some((label, tip)) => {
                let confirm = confirming_all.unwrap();
                div()
                    .id("git-pane-discard-all-confirm")
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(20.))
                    .px_1p5()
                    .rounded_sm()
                    .text_xs()
                    .text_color(t.error)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .child(label)
                    .tooltip(Tooltip::text(tip))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.run_confirm(confirm.clone(), cx);
                    }))
                    .into_any_element()
            }
            None => {
                let b = icon_button("git-pane-discard-all", Icon::Undo, cx).size(px(20.));
                if busy {
                    b.opacity(0.5).cursor_default().into_any_element()
                } else {
                    b.tooltip(Tooltip::text("Discard all changes"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm =
                                Some(Confirm { target: ConfirmTarget::All, action: ConfirmAction::DiscardAll });
                            cx.notify();
                        }))
                        .into_any_element()
                }
            }
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .h(px(30.))
                .pl_3()
                .pr_1()
                .text_xs()
                .text_color(t.text_muted)
                .child(div().flex_1().min_w_0().truncate().child(if n == 1 {
                    "1 changed file".to_string()
                } else {
                    format!("{n} changed files")
                }))
                .when(has_folders, |d| {
                    d.child(
                        icon_button(
                            "git-pane-fold-all",
                            if all_closed { Icon::ExpandAll } else { Icon::CollapseAll },
                            cx,
                        )
                        .size(px(20.))
                        .tooltip(Tooltip::text(if all_closed { "Expand all folders" } else { "Collapse all folders" }))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_all_folders(cx))),
                    )
                })
                .child(button("git-pane-stage-all", "Stage all", "Stage every change", false, any_unstaged, cx))
                .child(button(
                    "git-pane-unstage-all",
                    "Unstage all",
                    "Take everything out of the commit",
                    true,
                    any_staged,
                    cx,
                ))
                .children(discard_all)
                .into_any_element(),
        )
    }
}
