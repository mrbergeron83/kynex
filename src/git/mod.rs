//! The Git view for one project: a top bar with the branch picker and
//! fetch / pull / push, a left column with the Changes tab (commit box, staged
//! and unstaged files), the History tab and the Branches tab, and a diff on
//! the right.
//!
//! | file            | what                                                       |
//! |-----------------|------------------------------------------------------------|
//! | `mod.rs`        | state, refreshing, running operations, the layout          |
//! | `top_bar.rs`    | branch picker, upstream, fetch / pull / push               |
//! | `changes.rs`    | commit box and the staged / unstaged file lists            |
//! | `history.rs`    | the commit list                                            |
//! | `branches.rs`   | the Branches tab: branch rows, their menu, picking         |
//! | `branch_ops.rs` | its name field, delete confirmation and undo, worktrees    |
//! | `diff_view.rs`  | a diff (a file, a commit, a branch) as numbered rows       |
//! | `parts.rs`      | what the Git pane hosts: staging by path, commit box, notices |
//!
//! Git itself is `kynex_core::git`; every call runs on the background executor.

mod branch_ops;
mod branches;
pub(crate) mod changes;
pub(crate) mod diff_view;
mod history;
pub(crate) mod overview_bar;
mod parts;
mod top_bar;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::ui::px;
use gpui::{Context, Entity, FontWeight, SharedString, UniformListScrollHandle, Window, div, prelude::*};
use kynex_core::git::{self, Branch, Change, Commit, CommitDetail, Status};

use self::diff_view::DiffState;
use crate::theme::theme;
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::wash::row_wash;

/// How often the working tree is re-read while the view exists.
const POLL_EVERY: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Changes,
    History,
    Branches,
}

/// What the right-hand side shows.
#[derive(Clone, PartialEq)]
enum Selection {
    File {
        path: String,
        staged: bool,
    },
    Commit(String),
    /// A branch against the default branch, as its pull request shows it.
    Compare(String),
}

/// What the Git view asks of the app.
pub enum GitEvent {
    /// Open this folder (a worktree) as a project tab.
    OpenFolder(PathBuf),
    /// An operation ran (staged, committed, switched…): what was read of the folder is old.
    Changed,
    /// A commit or a compare was picked in a hosted view: show it (`render_detail`).
    ShowDetail,
}

impl gpui::EventEmitter<GitEvent> for GitView {}

pub struct GitView {
    root: PathBuf,
    /// `None` until the first read finishes.
    status: Option<Status>,
    commits: Vec<Commit>,
    /// The history has been read once, so an empty one is really empty.
    history_read: bool,
    /// How many commits are read; more as the list scrolls (`git::more_history`).
    history_limit: usize,
    /// A read of more history is running.
    history_more: bool,
    branches: Vec<Branch>,
    tab: Tab,
    selected: Option<Selection>,
    diff: DiffState,
    detail: Option<CommitDetail>,
    /// An operation in flight ("Committing", "Pushing"…); the rest wait for it.
    busy: Option<SharedString>,
    /// Stops the operation in flight, for those that can be stopped (fetch / pull / push).
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The last thing that went wrong, until dismissed.
    error: Option<String>,
    /// A status read is running.
    polling: bool,
    /// Whether the periodic poll task is currently scheduled (stops when hidden or unfocused).
    poll_running: bool,
    /// When the view last drew; polling stops while it isn't on screen.
    drawn: Option<Instant>,
    message: Entity<TextInput>,
    amend: bool,
    branch_menu: bool,
    new_branch: Entity<TextInput>,
    /// A file whose discard button was clicked once and awaits a second click.
    confirm_discard: Option<String>,
    history_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    /// A file to show once the status has been read (`show_file`).
    show_pending: Option<PathBuf>,
    branch_tab: branches::BranchTab,
    /// The Branches tab's name field: rename, new branch, new worktree.
    name_input: Entity<TextInput>,
    /// Drawn in parts by the Git pane: what is picked (a commit, a compare) shows in a modal.
    hosted: bool,
}

impl GitView {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextInput::new(cx).multiline().placeholder("Message (Enter to commit, Shift+Enter for a new line)")
        });
        cx.subscribe(&message, |this, _, ev, cx| {
            if let InputEvent::Submit = ev {
                this.commit(cx);
            }
        })
        .detach();
        let new_branch = cx.new(|cx| TextInput::new(cx).placeholder("New branch name"));
        cx.subscribe(&new_branch, |this, _, ev, cx| {
            if let InputEvent::Submit = ev {
                this.create_branch(cx);
            }
        })
        .detach();
        let name_input = cx.new(|cx| TextInput::new(cx).placeholder("Name"));
        cx.subscribe(&name_input, |this, _, ev, cx| {
            if let InputEvent::Submit = ev {
                this.submit_naming(cx);
            }
        })
        .detach();
        let mut view = Self {
            root,
            status: None,
            commits: Vec::new(),
            history_read: false,
            history_limit: git::HISTORY_PAGE,
            history_more: false,
            branches: Vec::new(),
            tab: Tab::Changes,
            selected: None,
            diff: DiffState::default(),
            detail: None,
            busy: None,
            cancel: None,
            error: None,
            polling: false,
            poll_running: false,
            drawn: None,
            message,
            amend: false,
            branch_menu: false,
            new_branch,
            confirm_discard: None,
            history_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            show_pending: None,
            branch_tab: branches::BranchTab::default(),
            name_input,
            hosted: false,
        };
        view.refresh(cx);
        view
    }

    /// A Git view the Git pane draws in parts: a commit or a compare picked in it asks for a
    /// modal ([`GitEvent::ShowDetail`]) instead of showing beside the list.
    pub fn hosted(root: PathBuf, cx: &mut Context<Self>) -> Self {
        Self { hosted: true, ..Self::new(root, cx) }
    }

    /// Re-reads everything: status, history and branches.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Branches {
            self.load_branches(false, cx);
        }
        let (root, limit) = (self.root.clone(), self.history_limit);
        cx.spawn(async move |this, cx| {
            let (status, commits, branches) = cx
                .background_spawn(async move { (git::status(&root), git::log(&root, limit), git::branches(&root)) })
                .await;
            this.update(cx, |this, cx| {
                match status {
                    Ok(s) => this.set_status(s, cx),
                    Err(e) => this.error = Some(e),
                }
                if let Ok(c) = commits {
                    this.commits = c;
                }
                this.history_read = true;
                if let Ok(b) = branches {
                    this.branches = b;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Starts the periodic status poller while this view is visible and focused;
    /// the task exits on its own as soon as the view goes off-screen or unfocused.
    pub(crate) fn ensure_polling(&mut self, cx: &mut Context<Self>) {
        if self.poll_running || cx.active_window().is_none() {
            return;
        }
        self.poll_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let keep = this.update(cx, |this, cx| this.poll(cx));
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The cheap periodic check: status only, and everything else if HEAD moved.
    /// Returns `false` when the view is off-screen or unfocused so the poll loop stops.
    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let on_screen = self.drawn.is_some_and(|t| t.elapsed() < POLL_EVERY * 2);
        if !on_screen || cx.active_window().is_none() {
            self.poll_running = false;
            return false;
        }
        if self.polling || self.busy.is_some() {
            return true;
        }
        self.polling = true;
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let status = cx.background_spawn(async move { git::status(&root) }).await;
            this.update(cx, |this, cx| {
                this.polling = false;
                let Ok(status) = status else { return };
                let moved = this.status.as_ref().is_none_or(|s| s.oid != status.oid || s.head != status.head);
                if moved {
                    this.refresh(cx);
                } else {
                    this.set_status(status, cx);
                }
            })
            .ok();
        })
        .detach();
        true
    }

    fn set_status(&mut self, status: Status, cx: &mut Context<Self>) {
        if self.status.as_ref() == Some(&status) {
            return;
        }
        // Drop a file selection that no longer has changes on that side.
        if let Some(Selection::File { path, staged }) = &self.selected {
            let still = status
                .files
                .iter()
                .any(|f| &f.path == path && if *staged { f.staged.is_some() } else { f.unstaged.is_some() });
            if !still {
                self.selected = None;
                self.diff = DiffState::default();
            }
        }
        self.status = Some(status);
        if matches!(self.selected, Some(Selection::File { .. })) {
            self.load_diff(cx);
        }
        if let Some(path) = self.show_pending.take() {
            self.show_file(&path, cx);
        }
        cx.notify();
    }

    /// Shows the changes to the file at `path` (absolute, or as Claude wrote it),
    /// unstaged if it has any; once the status is read if it isn't yet.
    pub fn show_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(status) = &self.status else {
            self.show_pending = Some(path.to_path_buf());
            return;
        };
        if let Some(f) = git::find_file(status, path) {
            let staged = f.unstaged.is_none() && f.staged.is_some();
            let selection = Selection::File { path: f.path.clone(), staged };
            self.tab = Tab::Changes;
            self.select(selection, cx);
        }
    }

    fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        // Picked again after its modal closed: it opens again.
        if self.hosted && matches!(selection, Selection::Commit(_) | Selection::Compare(_)) {
            cx.emit(GitEvent::ShowDetail);
        }
        if self.selected.as_ref() == Some(&selection) {
            return;
        }
        self.selected = Some(selection);
        self.diff = DiffState::loading();
        self.detail = None;
        self.diff_scroll = UniformListScrollHandle::new();
        self.load_diff(cx);
        cx.notify();
    }

    /// Loads the diff for the current selection.
    fn load_diff(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.selected.clone() else { return };
        let root = self.root.clone();
        let untracked = match &selection {
            Selection::File { path, .. } => self
                .status
                .as_ref()
                .and_then(|s| s.files.iter().find(|f| &f.path == path))
                .is_some_and(|f| f.unstaged == Some(Change::Untracked)),
            Selection::Commit(_) | Selection::Compare(_) => false,
        };
        let base = self.branch_tab.overview.as_ref().and_then(|o| o.default.clone());
        cx.spawn(async move |this, cx| {
            let sel = selection.clone();
            let loaded = cx
                .background_spawn(async move {
                    match &sel {
                        Selection::File { path, staged } => {
                            git::file_diff(&root, path, *staged, untracked).map(|d| (vec![d], None))
                        }
                        Selection::Commit(sha) => git::commit_detail(&root, sha).map(|mut d| {
                            let files = std::mem::take(&mut d.files);
                            (files, Some(d))
                        }),
                        Selection::Compare(branch) => match &base {
                            Some(base) => git::compare_diff(&root, base, branch).map(|files| (files, None)),
                            None => Err("There's no default branch to compare with".into()),
                        },
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                // The selection may have moved on while this ran.
                if this.selected.as_ref() != Some(&selection) {
                    return;
                }
                let multi = matches!(selection, Selection::Commit(_) | Selection::Compare(_));
                match loaded {
                    Ok((files, detail)) => {
                        this.diff = DiffState::new(&files, multi);
                        this.detail = detail;
                    }
                    Err(e) => this.diff = DiffState::failed(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs a git operation in the background, then refreshes. `then` runs on
    /// success, back on the UI thread.
    fn run(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        op: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label.into());
        self.error = None;
        cx.notify();
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { op(&root) }).await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.cancel = None;
                match result {
                    Ok(()) => then(this, cx),
                    // Stopped on purpose: nothing went wrong.
                    Err(e) if e == git::CANCELLED => {}
                    Err(e) => this.error = Some(e),
                }
                this.refresh(cx);
                this.changed(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        let message = self.message.read(cx).text().to_string();
        let amend = self.amend;
        // The same rule as the Commit button: Enter must not stage everything
        // only for the commit to fail on an empty message.
        let changed = self.status.as_ref().is_some_and(|s| s.staged().chain(s.unstaged()).next().is_some());
        if message.trim().is_empty() || self.busy.is_some() || !(amend || changed) {
            return;
        }
        // Nothing staged: commit everything, like most git UIs do.
        let stage_all = self.status.as_ref().is_some_and(|s| s.staged().next().is_none());
        self.run(
            if amend { "Amending" } else { "Committing" },
            cx,
            move |root| {
                if stage_all && !amend {
                    git::stage_all(root)?;
                }
                git::commit(root, &message, amend).map(drop)
            },
            |this, cx| {
                this.amend = false;
                this.message.update(cx, |m, cx| m.set_text("", cx));
            },
        );
    }

    fn toggle_amend(&mut self, cx: &mut Context<Self>) {
        self.amend = !self.amend;
        cx.notify();
        // Start from the last message, the usual reason to amend being a typo in it.
        if self.amend && self.message.read(cx).text().trim().is_empty() {
            let root = self.root.clone();
            cx.spawn(async move |this, cx| {
                let message = cx.background_spawn(async move { git::last_message(&root) }).await;
                this.update(cx, |this, cx| {
                    if let Ok(m) = message
                        && this.amend
                    {
                        this.message.update(cx, |input, cx| input.set_text(m, cx));
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn create_branch(&mut self, cx: &mut Context<Self>) {
        let name = self.new_branch.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        self.branch_menu = false;
        self.run(
            "Creating branch",
            cx,
            move |root| git::create_branch(root, &name),
            |this, cx| {
                this.new_branch.update(cx, |i, cx| i.set_text("", cx));
            },
        );
    }
}

impl Render for GitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.touch(cx);
        let t = theme(cx).clone();
        let top = self.render_top_bar(false, true, window, cx);

        let tab_button = |id: &'static str, label: String, tab: Tab, cx: &mut Context<Self>| {
            let selected = self.tab == tab;
            let hover = t.hover;
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.))
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .text_color(if selected { t.text } else { t.text_muted })
                .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                .relative()
                .child(row_wash(selected, hover, t.active))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    if tab == Tab::Branches {
                        this.load_branches(false, cx);
                    }
                    cx.notify();
                }))
        };
        let changed = self.status.as_ref().map_or(0, |s| s.files.len());
        let tabs = div()
            .flex()
            .flex_none()
            .gap_1()
            .p_1p5()
            .border_b_1()
            .border_color(t.border_variant)
            .child(tab_button(
                "git-tab-changes",
                if changed > 0 { format!("Changes ({changed})") } else { "Changes".into() },
                Tab::Changes,
                cx,
            ))
            .child(tab_button("git-tab-history", "History".into(), Tab::History, cx))
            .child(tab_button("git-tab-branches", "Branches".into(), Tab::Branches, cx));
        let left = match self.tab {
            Tab::Changes => self.render_changes(window, cx).into_any_element(),
            Tab::History => self.render_history(cx),
            Tab::Branches => self.render_branches(window, cx),
        };
        let undo = self.render_undo(cx);
        let confirm = self.render_confirm(cx);

        let notices = self.render_notices(cx);

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(top)
            .children(notices)
            .children(undo)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(340.))
                            .flex_none()
                            .bg(t.panel)
                            .border_r_1()
                            .border_color(t.border)
                            .child(tabs)
                            .child(div().flex().flex_col().flex_1().min_h_0().child(left)),
                    )
                    .child(div().flex().flex_col().flex_1().min_w_0().bg(t.editor).child(self.render_diff(cx))),
            )
            .children(confirm)
    }
}
