//! Shared virtualized transcript list state (`Thread`) with smooth gliding,
//! tail-following while a reply streams, and keyboard scrolling.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{FollowMode, ListAlignment, ListOffset, ListState};
use kynex_core::claude::column::{ColumnWidth, Columns};
use kynex_core::claude::transcript::Row;
use kynex_core::motion::Glide;

/// Horizontal room either side of a transcript row (`px_6`).
pub const ROW_PADDING: f32 = 24.;

/// How far ↑ / ↓ scroll the transcript, as a browser's arrow keys do.
const ARROW_STEP: f32 = 40.;

/// A keyboard scroll of the transcript; signs are -1 up, 1 down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    Line(f32),
    Page(f32),
    Top,
    Bottom,
}

/// The virtualized transcript list for one conversation, its laid-out rows,
/// and its smooth-scroll state.
pub struct Thread {
    pub list: ListState,
    pub rows: Vec<Row>,
    pub items: usize,
    pub revision: u64,
    pub glide: Glide,
    pub last_frame: Option<Instant>,
    pub follow_after: bool,
    pub turn_ended: bool,
    pub width: Rc<Cell<f32>>,
}

impl Thread {
    pub fn new() -> Self {
        let list = ListState::new(0, ListAlignment::Top, gpui::px(1000.));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            rows: Vec::new(),
            items: 0,
            revision: 0,
            glide: Glide::default(),
            last_frame: None,
            follow_after: false,
            turn_ended: false,
            width: Rc::default(),
        }
    }

    pub fn at_latest(&self) -> bool {
        self.list.is_following_tail() || self.follow_after
    }

    pub fn offset(&self) -> f32 {
        -f32::from(self.list.scroll_px_offset_for_scrollbar().y)
    }

    pub fn glide_to_row(&mut self, row: usize) -> bool {
        let Some(bounds) = self.list.bounds_for_item(row) else { return false };
        let distance = f32::from(bounds.top() - self.list.viewport_bounds().top());
        self.glide.stop();
        self.follow_after = false;
        self.glide.push(distance);
        true
    }

    pub fn sync_rows(&mut self, rows: Vec<Row>, count: usize, revision: u64) {
        let (old, new) = (self.rows.len(), rows.len());
        let same = self.rows.iter().zip(&rows).take_while(|(a, b)| a == b).count();
        self.list.remeasure_items(same..old.min(new));
        match new.cmp(&old) {
            std::cmp::Ordering::Greater => self.list.splice(old..old, new - old),
            std::cmp::Ordering::Less => self.list.splice(new..old, 0),
            std::cmp::Ordering::Equal => {}
        }
        self.rows = rows;
        self.items = count;
        self.revision = revision;
    }

    pub fn trail(&mut self, busy: bool) {
        if self.list.is_following_tail() {
            if !busy {
                self.follow_after = false;
                return;
            }
            let max = self.list.max_offset_for_scrollbar().y;
            self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: gpui::px(0.) });
            self.list.scroll_by(max);
            self.follow_after = true;
        } else if !self.follow_after {
            return;
        }
        let (offset, max) = (self.offset(), f32::from(self.list.max_offset_for_scrollbar().y));
        let gap = max - offset - self.glide.remaining();
        if gap > 0.5 {
            self.glide.push(gap);
        } else if !busy && !self.glide.is_moving() {
            self.follow_after = false;
            self.list.scroll_to_end();
            self.list.set_follow_mode(FollowMode::Tail);
        }
    }

    pub fn glide_frame(&mut self) {
        if self.list.is_scrollbar_dragging() {
            self.glide.stop();
            self.follow_after = false;
        }
        let now = Instant::now();
        let dt = self.last_frame.map_or(1. / 120., |t| now.duration_since(t).as_secs_f32());
        self.last_frame = Some(now);
        let step = self.glide.step(dt);
        let (offset, max) = (self.offset(), f32::from(self.list.max_offset_for_scrollbar().y));
        let moved = (offset + step).clamp(0., max.max(0.)) - offset;
        if moved != 0. {
            self.list.scroll_by(gpui::px(moved));
        }
        if moved != step {
            self.glide.stop();
        }
        if step > 0. && offset + moved >= max - 1. {
            self.glide.stop();
            self.follow_after = true;
        }
        if !self.glide.is_moving() {
            self.last_frame = None;
            if std::mem::take(&mut self.follow_after) {
                self.list.scroll_to_end();
                self.list.set_follow_mode(FollowMode::Tail);
            }
        }
    }

    pub fn follow_tail(&mut self, reduce: bool) -> bool {
        let (offset, max) = (self.offset(), f32::from(self.list.max_offset_for_scrollbar().y));
        if reduce || max <= offset {
            self.glide.stop();
            self.list.scroll_to_end();
            self.list.set_follow_mode(FollowMode::Tail);
            false
        } else {
            self.glide.stop();
            self.glide.push(max - offset);
            self.follow_after = true;
            true
        }
    }

    pub fn scroll_by_key(&mut self, by: Scroll, reduce: bool) {
        let page = f32::from(self.list.viewport_bounds().size.height) - 2. * ARROW_STEP;
        let distance = match by {
            Scroll::Line(dir) => dir * ARROW_STEP,
            Scroll::Page(dir) => dir * page.max(ARROW_STEP),
            Scroll::Top | Scroll::Bottom => -self.offset(),
        };
        if distance < 0. {
            self.list.pause_following_tail();
        }
        self.follow_after = false;
        if reduce {
            self.glide.stop();
            if by == Scroll::Top {
                self.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: gpui::px(0.) });
            } else {
                let max = f32::from(self.list.max_offset_for_scrollbar().y);
                let offset = self.offset();
                self.list.scroll_by(gpui::px((offset + distance).clamp(0., max.max(0.)) - offset));
            }
        } else {
            self.glide.push(distance);
        }
    }

    pub fn columns(&self, setting: ColumnWidth, zoom: f32) -> Option<Columns> {
        let available = self.width.get() / zoom;
        (available > 0.).then(|| setting.columns(available - ROW_PADDING * 2.))
    }
}
