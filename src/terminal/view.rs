//! One terminal: a shell process, its keyboard and mouse input, and redraws
//! whenever it prints.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle as MouseCursor, EntityInputHandler, EventEmitter, ExternalPaths,
    FocusHandle, Focusable, KeyBinding, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent, Size as PxSize, UTF16Selection, Window, div, prelude::*,
};
use kynex_core::terminal::{
    self, Key, LinkTarget, MouseBtn, MouseEventKind, Palette, SelectBy, ShellSpec, Size, Snapshot, Terminal,
    TerminalLink,
};

use super::element::{ShapeCache, TerminalElement, background};
use super::preview::{HoveredImage, ImageTextureCache};
use crate::theme::theme;

const CONTEXT: &str = "Terminal";

/// A key the workspace would otherwise take (Esc stops Claude, Shift+Tab cycles
/// the mode…), sent to the shell instead while a terminal has focus.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = terminal, no_json)]
pub struct SendKey(pub &'static str);

/// Opens the find bar over the terminal's scrollback.
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = terminal, no_json)]
pub struct OpenFind;

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    // Ctrl+F stays the shell's (readline's forward-char), so Windows and Linux use Ctrl+Shift+F.
    cx.bind_keys([KeyBinding::new(if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-shift-f" }, OpenFind, c)]);
    let keys = ["escape", "shift-tab", "ctrl-o", "ctrl-c", "ctrl-v", "ctrl-shift-c", "ctrl-shift-v"];
    // The workspace's Cmd+C copies conversation text; in a shell it copies the selection.
    let mac: &[&'static str] = if cfg!(target_os = "macos") { &["cmd-c", "cmd-v"] } else { &[] };
    let keys = keys.into_iter().chain(mac.iter().copied()).chain(crate::app::SHELL_KEYS);
    cx.bind_keys(keys.map(|k| KeyBinding::new(k, SendKey(k), c)));
}

pub enum TerminalEvent {
    /// The title or running state changed; the tab strip redraws.
    Changed,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

pub struct TerminalView {
    pub(super) terminal: Option<Terminal>,
    error: Option<String>,
    pub shell: ShellSpec,
    cwd: PathBuf,
    pub(super) focus: FocusHandle,
    /// Where the grid was last drawn and its cell size, to map the mouse to cells.
    pub(super) layout: Option<(Point<Pixels>, PxSize<Pixels>)>,
    /// The cursor's (line, column) in the last drawn frame.
    cursor_cell: Option<(usize, usize)>,
    selecting: bool,
    /// Wheel movement not yet a whole line.
    scroll_rest: f32,
    /// A character just sent from its key press: Windows repeats it through
    /// the text input path, which must not send it twice.
    swallow: Option<String>,
    was_exited: bool,
    /// The shell is being started, off the UI thread; commands to run wait for it.
    starting: bool,
    pending: Vec<String>,
    /// Nothing printed yet: it says it's starting until the prompt shows.
    quiet: bool,
    /// Counts starts, so a restart's shell wins over an older one still starting.
    starts: u64,
    /// The find bar, while it's open (`search.rs`).
    pub(super) find: Option<super::search::FindBar>,
    /// Link currently highlighted under Ctrl+Hover (Cmd+Hover on macOS).
    pub(super) hovered_link: Option<TerminalLink>,
    /// Floating thumbnail preview when `Ctrl+Hover`ing an image file link.
    pub(super) hovered_image: Option<HoveredImage>,
    pub(super) hover_gen: u64,
    /// Left button was forwarded to a mouse-reporting TUI rather than starting selection.
    mouse_captured: bool,
    was_focused: bool,
    pub(super) shape_cache: ShapeCache,
    pub(super) image_cache: ImageTextureCache,
}

impl TerminalView {
    pub fn new(shell: ShellSpec, cwd: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            terminal: None,
            error: None,
            shell,
            cwd,
            focus: cx.focus_handle(),
            layout: None,
            cursor_cell: None,
            selecting: false,
            scroll_rest: 0.,
            swallow: None,
            was_exited: false,
            starting: false,
            pending: Vec::new(),
            quiet: true,
            starts: 0,
            find: None,
            hovered_link: None,
            hovered_image: None,
            hover_gen: 0,
            mouse_captured: false,
            was_focused: false,
            shape_cache: ShapeCache::default(),
            image_cache: ImageTextureCache::default(),
        };
        view.start(cx);
        view
    }

    /// Starts (or restarts) the shell.
    fn start(&mut self, cx: &mut Context<Self>) {
        // Output rings this from the PTY thread; one task redraws, pacing bursts at <= 125 Hz
        // while keeping the first wakeup after idle at zero latency.
        let (tx, rx) = async_channel::bounded::<()>(1);
        let wake: kynex_core::terminal::Wake = Arc::new(move || {
            let _ = tx.try_send(());
        });
        cx.spawn(async move |this, cx| {
            let mut last: Option<Instant> = None;
            while rx.recv().await.is_ok() {
                if let Some(prev) = last
                    && let Some(wait) = Duration::from_millis(8).checked_sub(prev.elapsed())
                {
                    cx.background_executor().timer(wait).await;
                }
                last = Some(Instant::now());
                if this.update(cx, |this, cx| this.on_output(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let size = self.terminal.as_ref().map_or(Size { columns: 100, lines: 20 }, Terminal::size);
        let (shell, cwd) = (self.shell.clone(), self.cwd.clone());
        self.starts += 1;
        let start = self.starts;
        self.starting = true;
        self.quiet = true;
        self.error = None;
        self.hovered_link = None;
        self.hovered_image = None;
        self.image_cache.clear();
        cx.spawn(async move |this, cx| {
            // Starting a shell can take a while (ConPTY, a profile, an antivirus scan).
            let result = cx.background_spawn(async move { Terminal::spawn(shell, &cwd, size, wake) }).await;
            this.update(cx, |this, cx| {
                if this.starts != start {
                    return;
                }
                this.starting = false;
                match result {
                    Ok(t) => {
                        // Last time's text is shown once, not on every restart.
                        this.shell.history = None;
                        for command in this.pending.drain(..) {
                            t.run(&command);
                        }
                        this.terminal = Some(t);
                    }
                    Err(e) => {
                        this.terminal = None;
                        this.pending.clear();
                        this.error = Some(e);
                    }
                }
                this.was_exited = false;
                cx.emit(TerminalEvent::Changed);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.emit(TerminalEvent::Changed);
        cx.notify();
    }

    fn on_output(&mut self, cx: &mut Context<Self>) {
        self.quiet = false;
        if let Some(t) = &self.terminal {
            if let Some(text) = t.take_clipboard() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            if t.exited() != self.was_exited {
                self.was_exited = t.exited();
                cx.emit(TerminalEvent::Changed);
            }
        }
        cx.notify();
    }

    /// The tab's name: which shell it is.
    pub fn label(&self) -> gpui::SharedString {
        self.shell.title.clone().map_or_else(|| self.shell.kind.label().into(), Into::into)
    }

    /// What the shell calls its window (often the folder or running program).
    pub fn title(&self) -> Option<String> {
        self.terminal.as_ref().and_then(Terminal::title).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    }

    /// All its text, scrollback and screen, once it's running.
    pub fn history_text(&self) -> Option<String> {
        self.terminal.as_ref().and_then(Terminal::history_text)
    }

    /// The screen's text as the program last drew it, once it's running.
    pub fn screen_text(&self) -> Option<String> {
        self.terminal.as_ref().map(Terminal::screen_text)
    }

    /// Why it couldn't start, if it couldn't.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn exited(&self) -> bool {
        !self.starting && self.terminal.as_ref().is_none_or(Terminal::exited)
    }

    /// Starts the shell again, ending the running one, with the environment as
    /// it is now (tools installed since).
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        self.start(cx);
    }

    /// Terminates the running shell/CLI process tree immediately and cancels any in-flight start.
    pub fn stop(&mut self) {
        self.starts += 1;
        self.starting = false;
        self.pending.clear();
        if let Some(t) = self.terminal.take() {
            t.kill();
        }
    }

    /// Terminates the running shell/CLI process tree immediately (without needing `&mut self`).
    pub fn kill(&self) {
        if let Some(t) = &self.terminal {
            t.kill();
        }
    }

    /// Types `command` and runs it, restarting the shell first if it had exited.
    pub fn run(&mut self, command: &str, cx: &mut Context<Self>) {
        if self.exited() {
            self.start(cx);
        }
        if self.starting {
            self.pending.push(command.to_string());
        } else if let Some(t) = &self.terminal {
            t.run(command);
        }
    }

    /// [`Self::run`] with marker `n`, which [`Self::take_done`] answers once it has finished.
    /// False (and nothing typed) for a shell the marker doesn't know.
    pub fn run_marked(&mut self, command: &str, n: u64, cx: &mut Context<Self>) -> bool {
        let Some(command) = kynex_core::terminal::marker::wrap(&self.shell.program, command, n) else {
            return false;
        };
        self.run(&command, cx);
        true
    }

    /// The exit code of the command run with marker `n`, once it has finished.
    pub fn take_done(&self, n: u64) -> Option<i32> {
        self.terminal.as_ref()?.take_done(n)
    }

    /// The last `n` lines of its scrollback and screen, once it's running.
    pub fn last_lines(&self, n: usize) -> Option<String> {
        self.terminal.as_ref().map(|t| t.last_lines(n))
    }

    /// Pastes `text` as if from the clipboard; `false` while its program isn't running.
    pub fn paste(&self, text: &str) -> bool {
        self.terminal.as_ref().filter(|t| !t.exited()).map(|t| t.paste(text)).is_some()
    }

    /// Sends bytes as if typed (Enter is `\r`).
    pub fn write(&self, bytes: Vec<u8>) {
        if let Some(t) = &self.terminal {
            t.write(bytes);
        }
    }

    /// What its shell said last about its commands (Kynex's hooks), once it's running.
    /// None while it starts again: the old shell's are over.
    pub fn marks(&self) -> kynex_core::terminal::ShellMarks {
        if self.starting || self.exited() {
            return Default::default();
        }
        self.terminal.as_ref().map(Terminal::marks).unwrap_or_default()
    }

    /// Its shell was started with Kynex's hooks: it will say when commands end once its first
    /// prompt is up.
    pub fn has_hooks(&self) -> bool {
        kynex_core::terminal::hooks::has_hooks(&self.shell)
    }

    /// What the hooked shell's command `n` printed.
    pub fn output(&self, n: u64) -> Option<String> {
        self.terminal.as_ref()?.output(n)
    }

    /// What the command run with marker `n` printed.
    pub fn wrapped_output(&self, n: u64) -> Option<String> {
        self.terminal.as_ref()?.wrapped_output(n)
    }

    pub(super) fn resize_with_cell(&mut self, size: Size, cell_width: u16, cell_height: u16) {
        if let Some(t) = &mut self.terminal {
            t.resize_with_cell(size, cell_width, cell_height);
        }
    }

    pub(super) fn snapshot(&mut self, palette: &Palette) -> Option<Snapshot> {
        let s = self.terminal.as_ref().map(|t| t.snapshot(palette))?;
        self.cursor_cell = s.cursor.map(|c| (c.line, c.column));
        Some(s)
    }

    fn copy(&self, cx: &mut Context<Self>) -> bool {
        match self.terminal.as_ref().and_then(Terminal::selection_text) {
            Some(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if let Some(t) = &self.terminal {
                    t.clear_selection();
                }
                cx.notify();
                true
            }
            None => false,
        }
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        self.paste_from_clipboard(cx);
    }

    fn send_key(&mut self, action: &SendKey, window: &mut Window, cx: &mut Context<Self>) {
        const MAC: bool = cfg!(target_os = "macos");
        // Copy mode takes every key the shell would have had.
        if self.in_copy_mode() {
            if let Ok(ks) = Keystroke::parse(action.0) {
                self.copy_key(&ks, window, cx);
            }
            return;
        }
        match action.0 {
            // Like Terminal.app: Cmd+C / Cmd+V, and Ctrl+C / Ctrl+V stay the shell's.
            "cmd-c" => {
                self.copy(cx);
            }
            "cmd-v" => self.paste_clipboard(cx),
            // Like Windows Terminal: Ctrl+C copies a selection, else interrupts.
            "ctrl-c" if !MAC && self.copy(cx) => {}
            "ctrl-shift-c" => {
                self.copy(cx);
            }
            "ctrl-v" if !MAC => self.paste_clipboard(cx),
            "ctrl-shift-v" => self.paste_clipboard(cx),
            key => {
                if let Ok(ks) = Keystroke::parse(key) {
                    self.send_keystroke(&ks, cx);
                }
            }
        }
    }

    /// Prefix twice: the prefix key itself goes to the shell (Ctrl+B for tmux, say).
    fn send_prefix(&mut self, _: &crate::app::SendPrefix, _: &mut Window, cx: &mut Context<Self>) {
        if let Ok(ks) = Keystroke::parse(crate::app::prefix_key()) {
            self.send_keystroke(&ks, cx);
        }
    }

    fn send_keystroke(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(t) = &self.terminal else { return false };
        let mode = t.key_mode();
        let key = Key {
            key: &ks.key,
            text: ks.key_char.as_deref(),
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            shift: ks.modifiers.shift,
        };
        match terminal::key_bytes(&key, mode) {
            Some(bytes) => {
                if !key.ctrl {
                    self.swallow = ks.key_char.clone();
                }
                self.hovered_link = None;
                self.hovered_image = None;
                t.clear_selection();
                t.write(bytes);
                cx.notify();
                true
            }
            None => false,
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.swallow = None;
        if self.in_copy_mode() {
            // Keys with the platform key are the app's own; the rest are copy mode's.
            if !ev.keystroke.modifiers.platform {
                self.copy_key(&ev.keystroke, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        // Dead keys and IME composition come through the text input path instead.
        if ev.prefer_character_input {
            return;
        }
        // Leave the app's own shortcuts (Ctrl+Tab, Ctrl+1…) to the app.
        let m = ev.keystroke.modifiers;
        if m.platform || (m.control && ev.keystroke.key.parse::<u8>().is_ok()) {
            return;
        }
        if self.exited() && ev.keystroke.key == "enter" {
            self.start(cx);
            cx.stop_propagation();
            return;
        }
        if self.send_keystroke(&ev.keystroke, cx) {
            cx.stop_propagation();
        }
    }

    /// The visible cell under `position`, and whether it's the cell's right half.
    fn cell_at(&self, position: Point<Pixels>) -> Option<(usize, usize, bool)> {
        let (origin, cell) = self.layout?;
        let x = ((position.x - origin.x) / cell.width).max(0.);
        let y = ((position.y - origin.y) / cell.height).max(0.);
        Some((y as usize, x as usize, x.fract() > 0.5))
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let (Some(t), Some((line, column, right))) = (&self.terminal, self.cell_at(ev.position)) else { return };
        if link_mod(ev.modifiers) && ev.click_count == 1 {
            let hovered = self.hovered_link.clone();
            let hit = hovered.clone().or_else(|| t.link_at(line, column));
            if let Some(link) = hit {
                match link.target {
                    LinkTarget::Url(url) => {
                        cx.open_url(&url);
                        cx.stop_propagation();
                        return;
                    }
                    LinkTarget::File { path, line: file_line, .. } => {
                        let verified = hovered
                            .as_ref()
                            .is_some_and(|h| matches!(&h.target, LinkTarget::File { path: p, .. } if *p == path));
                        if verified {
                            window.dispatch_action(
                                Box::new(crate::app::keys::OpenFileLink { path, line: file_line }),
                                cx,
                            );
                        } else {
                            let check = path.clone();
                            cx.spawn_in(window, async move |_, cx| {
                                if cx.background_spawn(async move { check.is_file() }).await {
                                    cx.update(|window, cx| {
                                        window.dispatch_action(
                                            Box::new(crate::app::keys::OpenFileLink { path, line: file_line }),
                                            cx,
                                        );
                                    })
                                    .ok();
                                }
                            })
                            .detach();
                        }
                        cx.stop_propagation();
                        return;
                    }
                }
            }
        }
        if t.mouse_mode() && !ev.modifiers.shift && !self.in_copy_mode() {
            t.send_mouse(
                MouseEventKind::Press(MouseBtn::Left),
                line,
                column,
                ev.modifiers.shift,
                ev.modifiers.alt,
                ev.modifiers.control,
            );
            self.mouse_captured = true;
            cx.stop_propagation();
            return;
        }
        let by = match ev.click_count {
            2 => SelectBy::Word,
            n if n >= 3 => SelectBy::Line,
            _ => SelectBy::Cell,
        };
        t.select_start(line, column, right, by);
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_captured {
            if ev.pressed_button == Some(MouseButton::Left) {
                if let (Some(t), Some((line, column, _))) = (&self.terminal, self.cell_at(ev.position)) {
                    t.send_mouse(
                        MouseEventKind::Drag(MouseBtn::Left),
                        line,
                        column,
                        ev.modifiers.shift,
                        ev.modifiers.alt,
                        ev.modifiers.control,
                    );
                }
            } else {
                self.mouse_captured = false;
            }
            return;
        }
        if self.selecting {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.selecting = false;
                return;
            }
            if let (Some(t), Some((line, column, right))) = (&self.terminal, self.cell_at(ev.position)) {
                t.select_to(line, column, right);
                cx.notify();
            }
            return;
        }
        if !link_mod(ev.modifiers) {
            let had = self.hovered_link.take().is_some() | self.hovered_image.take().is_some();
            if had {
                self.hover_gen += 1;
                cx.notify();
            }
            return;
        }
        let hit = self
            .terminal
            .as_ref()
            .and_then(|t| self.cell_at(ev.position).and_then(|(line, col, _)| t.link_at(line, col)));
        if hit == self.hovered_link {
            return;
        }
        self.hover_gen += 1;
        let seq = self.hover_gen;
        match hit {
            None => {
                if self.hovered_link.take().is_some() | self.hovered_image.take().is_some() {
                    cx.notify();
                }
            }
            Some(link) => match &link.target {
                LinkTarget::Url(_) => {
                    self.hovered_link = Some(link);
                    self.hovered_image = None;
                    cx.notify();
                }
                LinkTarget::File { path, .. } => {
                    let check = path.clone();
                    cx.spawn(async move |this, cx| {
                        let ok = cx.background_spawn(async move { check.is_file() }).await;
                        this.update(cx, |this, cx| {
                            if this.hover_gen != seq {
                                return;
                            }
                            let next = ok.then_some(link);
                            if this.hovered_link != next {
                                if let Some(l) = &next
                                    && let LinkTarget::File { path, .. } = &l.target
                                {
                                    this.load_hovered_image(path.clone(), &l.spans, seq, cx);
                                } else {
                                    this.hovered_image = None;
                                }
                                this.hovered_link = next;
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
            },
        }
    }

    fn mouse_up(&mut self, ev: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_captured {
            self.mouse_captured = false;
            if let (Some(t), Some((line, column, _))) = (&self.terminal, self.cell_at(ev.position)) {
                t.send_mouse(
                    MouseEventKind::Release(MouseBtn::Left),
                    line,
                    column,
                    ev.modifiers.shift,
                    ev.modifiers.alt,
                    ev.modifiers.control,
                );
            }
            return;
        }
        self.selecting = false;
        // A click without a drag selects nothing.
        if let Some(t) = &self.terminal
            && t.selection_text().is_none()
        {
            t.clear_selection();
            cx.notify();
        }
    }

    /// Right click: copy the selection, or paste when there is none.
    fn right_click(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Copy / paste is the whole of it: no pane menu on top.
        cx.stop_propagation();
        self.focus.focus(window, cx);
        if !self.copy(cx) {
            self.paste_clipboard(cx);
        }
    }

    fn scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(t), Some((_, cell))) = (&self.terminal, self.layout) else { return };
        let lines = match ev.delta {
            ScrollDelta::Lines(d) => d.y * 3.,
            ScrollDelta::Pixels(d) => d.y / cell.height,
        } + self.scroll_rest;
        let whole = lines.trunc();
        self.scroll_rest = lines - whole;
        if whole == 0. {
            return;
        }
        self.hovered_link = None;
        self.hovered_image = None;
        let steps = (whole.abs() as usize).clamp(1, 10);
        if t.mouse_mode() && !ev.modifiers.shift && !self.in_copy_mode() {
            let (line, col, _) = self.cell_at(ev.position).unwrap_or((0, 0, false));
            let kind = if whole > 0. { MouseEventKind::ScrollUp } else { MouseEventKind::ScrollDown };
            for _ in 0..steps {
                t.send_mouse(kind, line, col, ev.modifiers.shift, ev.modifiers.alt, ev.modifiers.control);
            }
        } else if t.alt_screen() && t.alternate_scroll() && !self.in_copy_mode() {
            let mode = t.key_mode();
            let key = Key { key: if whole > 0. { "up" } else { "down" }, ..Default::default() };
            if let Some(bytes) = terminal::key_bytes(&key, mode) {
                for _ in 0..steps {
                    t.write(bytes.clone());
                }
            }
        } else {
            t.scroll(whole as i32);
        }
        cx.notify();
    }
}

fn link_mod(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") { m.platform } else { m.control }
}

/// Text typed through the platform's input path (IME, dead keys, AltGr): sent
/// to the shell as is. There's no editable text here, so ranges are empty.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.swallow.take().as_deref() == Some(text) || self.in_copy_mode() {
            return;
        }
        if let Some(t) = &self.terminal {
            t.write(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        _: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // Puts the IME window at the cursor.
        let (origin, cell) = self.layout?;
        let cursor = self.cursor_cell?;
        Some(Bounds::new(origin + gpui::point(cell.width * cursor.1 as f32, cell.height * cursor.0 as f32), cell))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let focused = self.focus.is_focused(window);
        if focused != self.was_focused {
            self.was_focused = focused;
            if let Some(term) = &self.terminal {
                term.focus_changed(focused);
            }
        }
        let exited = !self.starting && self.terminal.as_ref().is_some_and(Terminal::exited);
        let starting = self.starting || (self.quiet && self.terminal.is_some());
        let cursor = if self.hovered_link.is_some() { MouseCursor::PointingHand } else { MouseCursor::IBeam };
        let accent = t.accent;
        div()
            .id("terminal")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(background(&t))
            .cursor(cursor)
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.border_1().border_color(accent))
            .on_drop(cx.listener(Self::drop_external_paths))
            .on_action(cx.listener(Self::send_key))
            .on_action(cx.listener(Self::send_prefix))
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(Self::copy_mode_action))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_click))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .child(TerminalElement::new(cx.entity(), self.focus.clone(), focused))
            .children(self.render_hover_preview(&t))
            .when(self.in_copy_mode(), |d| d.child(self.render_copy_badge(cx)))
            .children(self.render_find(cx))
            .when_some(self.error.clone(), |d, e| {
                d.child(div().absolute().top_3().left_3().right_3().text_sm().text_color(t.error).child(e))
            })
            .when(starting, |d| {
                d.child(
                    div()
                        .absolute()
                        .top_2()
                        .left_3()
                        .text_sm()
                        .text_color(t.text_muted)
                        .child(format!("Starting {}…", self.label())),
                )
            })
            .when(exited, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .right_3()
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(t.elevated)
                        .border_1()
                        .border_color(t.border)
                        .text_xs()
                        .text_color(t.text_muted)
                        .child("Process exited · press Enter to restart"),
                )
            })
    }
}
