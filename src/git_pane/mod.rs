//! The Git pane: the changes of a workspace's worktrees next to the session that made
//! them. A compact worktree list on top, the selected worktree's changed files as a
//! folder tree below, each with a box that stages it, and the commit box at the foot; the
//! History and Branches tabs beside Changes. A click on a file asks the app for its
//! whole-file diff in a modal, a commit (or a branch compared) for its details.
//!
//! Each worktree's operations go through a [`GitView`] of its own that the pane hosts
//! without showing it whole: staging, the commit box, the bar's sync and branch picker,
//! history and branches act as they do in the Git view (still whole in chat's Git modal).
//!
//! | file            | what                                                     |
//! |-----------------|----------------------------------------------------------|
//! | `mod.rs`        | state, reading and polling, the pane's layout            |
//! | `bar.rs`        | the title bar and the tabs                               |
//! | `worktrees.rs`  | the worktree list on top                                 |
//! | `tree.rs`       | the file tree's rows and their stage boxes               |
//! | `actions.rs`    | staging, discarding, a row's menu                        |
//! | `file_modal.rs` | `FileDiffView`: one changed file, read-only, in a modal     |
//! | `file_text.rs`  | its text: caret, selection, copy, right-click menu       |
//! | `file_media.rs` | its pictures before / after, PDF pages, binary placeholder |
//! | `detail_modal.rs` | `DetailView`: a commit picked in History, in a modal |

mod actions;
mod bar;
pub mod detail_modal;
mod file_media;
pub mod file_modal;
mod file_text;
mod tree;
mod worktrees;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Context, Entity, EventEmitter, UniformListScrollHandle, Window, div, prelude::*};
use kynex_core::git::{self, Change, Staged, Status, TreeFile, TreeRow, tree_files, tree_rows};
use kynex_core::tiling::GitTab;
use kynex_core::watch::{WorktreeSignal, WorktreeWatch, watch_worktree};
use kynex_core::workspace::same_folder;

use self::actions::{Confirm, RowMenu};
use crate::app::worktrees::Worktrees;
use crate::git::{GitEvent, GitView};
use crate::theme::theme;

/// Fallback poll interval when OS filesystem watching isn't available.
const POLL_EVERY: Duration = Duration::from_secs(3);

/// Slow safety fallback interval while OS filesystem signals (`WorktreeWatch`) are active.
const FALLBACK_POLL_EVERY: Duration = Duration::from_secs(60);

/// Under this width (in pixels) the bars fold their buttons to icons.
const COMPACT_UNDER: f32 = 400.;

/// What the pane asks of the app.
pub enum GitPaneEvent {
    /// Show this file's whole diff (`staged`: how much of it is staged).
    OpenFile { root: PathBuf, path: String, untracked: bool, staged: Staged },
    /// Open this folder (a worktree, from Branches) as a workspace.
    OpenFolder(PathBuf),
    /// Something was done to this worktree (staged, committed…): other views of it are old.
    #[allow(dead_code)]
    Changed(PathBuf),
    /// A commit was picked in History: show it, as this view has it, in a modal.
    OpenDetail(Entity<GitView>),
    /// A tab was picked, for the workspace to remember.
    Tab(GitTab),
    /// Close the pane.
    Close,
}

impl EventEmitter<GitPaneEvent> for GitPane {}

pub struct GitPane {
    /// The workspace's folder: the worktree selected to begin with.
    root: PathBuf,
    selected: PathBuf,
    worktrees: Entity<Worktrees>,
    /// Each worktree's Git view, for its operations and the parts drawn here.
    views: HashMap<PathBuf, Entity<GitView>>,
    files: Rc<Vec<TreeFile>>,
    rows: Rc<Vec<TreeRow>>,
    /// Cached folder paths and per-folder staged states, rebuilt whenever `files` changes.
    all_folders: HashSet<String>,
    folder_staged: HashMap<String, Staged>,
    /// The selected worktree has been read, so an empty list is really empty.
    loaded: bool,
    error: Option<String>,
    /// Collapsed folders, per worktree.
    closed: HashMap<PathBuf, HashSet<String>>,
    /// A read is running; `again` asks for another once it's done.
    busy: bool,
    again: bool,
    /// OS filesystem watcher on `selected` (working tree + git metadata); `None` falls back to polling.
    wt_watch: Option<WorktreeWatch>,
    watch_tx: async_channel::Sender<WorktreeSignal>,
    /// Signal received while the pane was off-screen or unfocused, replayed on next render.
    dirty_signal: Option<WorktreeSignal>,
    /// Most recently read `Status` for `selected`, forwarded to a newly created `GitView`.
    last_status: Option<Status>,
    /// Whether the periodic poll task is running (stops when hidden or unfocused).
    poll_running: bool,
    /// When the pane last drew; polling stops while it isn't on screen.
    drawn: Option<Instant>,
    scroll: UniformListScrollHandle,
    /// A row's right-click menu.
    menu: Option<RowMenu>,
    /// A row whose discard was asked for and awaits a second click.
    confirm: Option<Confirm>,
    /// How wide the pane is, as the app last laid it out.
    width: f32,
    /// The tab shown.
    tab: GitTab,
    /// The pane it fills, whose handle its title bar is.
    pane: Option<kynex_core::layout::PaneId>,
}

/// Status and line counts of every changed file in `root`. Blocking.
/// Skips `git diff HEAD --numstat` completely when the working tree is clean.
fn read(root: &Path) -> Result<(Status, Vec<TreeFile>), String> {
    let status = git::status(root)?;
    if status.files.is_empty() {
        return Ok((status, Vec::new()));
    }
    let untracked: Vec<&str> = status
        .files
        .iter()
        .filter(|f| f.staged == Some(Change::Untracked) || f.unstaged == Some(Change::Untracked))
        .map(|f| f.path.as_str())
        .collect();
    let stats = git::file_stats(root, &untracked)?;
    let files = tree_files(&status, &stats);
    Ok((status, files))
}

impl GitPane {
    pub fn new(root: PathBuf, worktrees: Entity<Worktrees>, cx: &mut Context<Self>) -> Self {
        // Repaint the worktree list when its summary updates; the selected worktree's own
        // `WorktreeWatch` handles refreshing `files`, avoiding a double-load bounce.
        cx.observe(&worktrees, |_, _, cx| cx.notify()).detach();
        let (watch_tx, watch_rx) = async_channel::bounded::<WorktreeSignal>(4);
        cx.spawn(async move |this, cx| {
            while let Ok(mut sig) = watch_rx.recv().await {
                while let Ok(more) = watch_rx.try_recv() {
                    if more == WorktreeSignal::Refs {
                        sig = WorktreeSignal::Refs;
                    }
                }
                if this.update(cx, |this, cx| this.on_watch_signal(sig, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut pane = Self {
            selected: root.clone(),
            root,
            worktrees,
            views: HashMap::new(),
            files: Rc::default(),
            rows: Rc::default(),
            all_folders: HashSet::new(),
            folder_staged: HashMap::new(),
            loaded: false,
            error: None,
            closed: HashMap::new(),
            busy: false,
            again: false,
            wt_watch: None,
            watch_tx,
            dirty_signal: None,
            last_status: None,
            poll_running: false,
            drawn: None,
            scroll: UniformListScrollHandle::new(),
            menu: None,
            confirm: None,
            width: f32::MAX,
            tab: GitTab::Changes,
            pane: None,
        };
        pane.attach_watch();
        pane.load(cx);
        pane
    }

    fn attach_watch(&mut self) {
        let tx = self.watch_tx.clone();
        self.wt_watch = watch_worktree(&self.selected, move |sig| {
            let _ = tx.try_send(sig);
        });
    }

    fn on_watch_signal(&mut self, sig: WorktreeSignal, cx: &mut Context<Self>) {
        let on_screen = self.drawn.is_some_and(|t| t.elapsed() < FALLBACK_POLL_EVERY);
        if !on_screen || cx.active_window().is_none() {
            self.dirty_signal = Some(match (self.dirty_signal, sig) {
                (Some(WorktreeSignal::Refs), _) | (_, WorktreeSignal::Refs) => WorktreeSignal::Refs,
                _ => WorktreeSignal::Worktree,
            });
            return;
        }
        self.load(cx);
        if sig == WorktreeSignal::Refs
            && let Some(v) = self.views.get(&self.selected).cloned()
        {
            v.update(cx, |v, cx| v.refresh_history_and_branches(cx));
        }
    }

    /// Shows worktree `path`'s changes.
    pub fn select(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !same_folder(&self.selected, &path) {
            self.selected = path;
            self.files = Rc::default();
            self.rows = Rc::default();
            self.all_folders.clear();
            self.folder_staged.clear();
            self.loaded = false;
            self.error = None;
            self.menu = None;
            self.confirm = None;
            self.last_status = None;
            self.dirty_signal = None;
            self.attach_watch();
        }
        self.load(cx);
        cx.notify();
    }

    /// Shows tab `tab`: as the workspace last had it.
    pub fn set_tab(&mut self, tab: GitTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.menu = None;
            cx.notify();
        }
    }

    /// How wide the app lays the pane out, for folding its bars.
    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    /// Makes its title bar the handle that drags pane pane.
    pub fn set_pane(&mut self, pane: kynex_core::layout::PaneId) {
        self.pane = Some(pane);
    }

    /// Re-reads the selected worktree now.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        let view = self.view(cx);
        view.update(cx, |v, cx| v.refresh_history_and_branches(cx));
    }

    /// The selected worktree's Git view, made the first time it's needed.
    fn view(&mut self, cx: &mut Context<Self>) -> Entity<GitView> {
        if let Some(v) = self.views.get(&self.selected) {
            return v.clone();
        }
        let root = self.selected.clone();
        let initial_status = self.last_status.clone();
        let view = cx.new(|cx| {
            let mut v = GitView::hosted(root.clone(), cx);
            if let Some(st) = initial_status {
                v.apply_status(st, cx);
            }
            v
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&view, move |this, view, ev: &GitEvent, cx| match ev {
            GitEvent::Changed => {
                this.load(cx);
                this.worktrees.update(cx, |w, cx| w.refresh(cx));
                cx.emit(GitPaneEvent::Changed(root.clone()));
            }
            GitEvent::ShowDetail => cx.emit(GitPaneEvent::OpenDetail(view)),
            GitEvent::OpenFolder(folder) => cx.emit(GitPaneEvent::OpenFolder(folder.clone())),
        })
        .detach();
        self.views.insert(self.selected.clone(), view.clone());
        view
    }

    fn poll_interval(&self) -> Duration {
        if self.wt_watch.is_some() { FALLBACK_POLL_EVERY } else { POLL_EVERY }
    }

    fn ensure_polling(&mut self, cx: &mut Context<Self>) {
        if self.poll_running || cx.active_window().is_none() {
            return;
        }
        self.poll_running = true;
        let wait = self.poll_interval();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(wait).await;
                let keep = this.update(cx, |this, cx| this.poll(cx));
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let on_screen = self.drawn.is_some_and(|t| t.elapsed() < self.poll_interval() * 2);
        if on_screen && cx.active_window().is_some() {
            self.load(cx);
            true
        } else {
            self.poll_running = false;
            false
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.again = true;
            return;
        }
        self.busy = true;
        let path = self.selected.clone();
        cx.spawn(async move |this, cx| {
            let at = path.clone();
            let result = cx.background_spawn(async move { read(&at) }).await;
            this.update(cx, |this, cx| {
                this.busy = false;
                // Another worktree was picked meanwhile, or something changed: what was read
                // is old, so read again rather than show it.
                if this.selected != path || std::mem::take(&mut this.again) {
                    this.load(cx);
                    return;
                }
                match result {
                    Ok((status, files)) => {
                        this.error = None;
                        this.last_status = Some(status.clone());
                        if let Some(view) = this.views.get(&path).cloned() {
                            view.update(cx, |v, cx| v.apply_status(status, cx));
                        }
                        if !this.loaded || *this.files != files {
                            this.files = Rc::new(files);
                            this.rebuild();
                        }
                        this.loaded = true;
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn rebuild(&mut self) {
        let none = HashSet::new();
        let rows = tree_rows(&self.files, self.closed.get(&self.selected).unwrap_or(&none));
        let all_rows = if self.closed.get(&self.selected).is_some_and(|c| !c.is_empty()) {
            tree_rows(&self.files, &none)
        } else {
            rows.clone()
        };
        let mut all_folders = HashSet::new();
        let mut folder_staged = HashMap::new();
        for r in &all_rows {
            if let TreeRow::Folder { path, staged, .. } = r {
                all_folders.insert(path.clone());
                folder_staged.insert(path.clone(), *staged);
            }
        }
        self.rows = Rc::new(rows);
        self.all_folders = all_folders;
        self.folder_staged = folder_staged;
    }

    fn toggle(&mut self, folder: &str, cx: &mut Context<Self>) {
        let closed = self.closed.entry(self.selected.clone()).or_default();
        if !closed.remove(folder) {
            closed.insert(folder.to_string());
        }
        self.rebuild();
        cx.notify();
    }

    /// Collapses every folder in the selected worktree, or expands them all if all are collapsed.
    pub(super) fn toggle_all_folders(&mut self, cx: &mut Context<Self>) {
        if self.all_folders.is_empty() {
            return;
        }
        let all = self.all_folders.clone();
        let closed = self.closed.entry(self.selected.clone()).or_default();
        if all.iter().all(|f| closed.contains(f)) {
            closed.clear();
        } else {
            *closed = all;
        }
        self.rebuild();
        cx.notify();
    }

    /// Whether every folder in the selected worktree is currently collapsed.
    pub(super) fn all_folders_closed(&self) -> bool {
        !self.all_folders.is_empty()
            && self.closed.get(&self.selected).is_some_and(|c| self.all_folders.iter().all(|f| c.contains(f)))
    }

    /// The selected worktree's folder name, for the bar (its branch is the picker below).
    fn name(&self) -> String {
        self.selected
            .file_name()
            .map_or_else(|| self.selected.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

impl Render for GitPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = Some(Instant::now());
        if let Some(sig) = self.dirty_signal.take() {
            self.on_watch_signal(sig, cx);
        }
        self.ensure_polling(cx);
        let t = theme(cx).clone();
        let view = self.view(cx);
        let compact = self.width < COMPACT_UNDER;
        let header = self.render_title(cx);
        let sync = view.update(cx, |v, cx| v.render_sync_bar(compact, window, cx));
        let worktrees = self.render_worktrees(cx);
        let tabs = self.render_tabs(cx);
        let notices = view.update(cx, |v, cx| v.render_notices(cx));
        let overlays = view.update(cx, |v, cx| v.render_overlays(cx));
        let pane = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.panel)
            .text_color(t.text)
            .child(header)
            .child(sync)
            .child(worktrees)
            .child(tabs)
            .children(notices);
        let body = match self.tab {
            GitTab::History => {
                let list = view.update(cx, |v, cx| v.render_history_list(cx));
                pane.child(div().flex().flex_col().flex_1().min_h_0().child(list))
            }
            GitTab::Branches => {
                let list = view.update(cx, |v, cx| v.render_branches_list(window, cx));
                pane.child(div().flex().flex_col().flex_1().min_h_0().child(list))
            }
            GitTab::Changes => {
                let tools = self.render_tree_bar(&view, cx);
                let tree = self.render_tree(cx);
                let commit = view.update(cx, |v, cx| v.render_commit_area(window, cx));
                let menu = self.render_menu(cx);
                pane.children(tools)
                    .child(tree)
                    .child(div().flex_none().border_t_1().border_color(t.border_variant).child(commit))
                    .children(menu)
            }
        };
        body.children(overlays)
    }
}
