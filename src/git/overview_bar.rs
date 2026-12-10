//! Zed-style diff scrollbars:
//! - [`overview_bar`]: an always-visible vertical lane (18px) showing colour-coded
//!   markers for every added (green) and removed (red) run across the whole diff,
//!   an accent indicator for the active change, and a translucent viewport thumb.
//! - [`horizontal_bar`]: an always-visible horizontal scrollbar lane (12px) along
//!   the bottom with a high-contrast thumb, click-to-jump, and drag scrubbing.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Axis, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Style, UniformListScrollHandle, Window, fill, point, px, quad, relative, size,
};

use crate::theme::theme;
use crate::ui::scrollbar::ScrollSource;

/// Width of the vertical overview scrollbar lane in pixels.
pub(crate) const OVERVIEW_WIDTH: f32 = 18.;
/// Height of the horizontal scrollbar lane in pixels.
pub(crate) const HBAR_HEIGHT: f32 = 12.;
/// Minimum viewport thumb length so it stays easy to grab in very long/wide files.
const MIN_THUMB: f32 = 28.;
const MIN_HTHUMB: f32 = 36.;
/// Minimum vertical marker height so single-line edits remain clearly visible.
const MIN_MARK: f32 = 3.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkKind {
    Added,
    Removed,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct OverviewMark {
    pub start: usize,
    pub end: usize,
    pub kind: MarkKind,
}

/// A vertical overview scrollbar painted beside a diff list.
pub(crate) fn overview_bar(
    id: impl Into<ElementId>,
    scroll: UniformListScrollHandle,
    total_rows: usize,
    marks: Arc<Vec<OverviewMark>>,
    active: Option<Range<usize>>,
) -> OverviewBar {
    OverviewBar { id: id.into(), scroll, total_rows, marks, active }
}

/// A clearly visible horizontal scrollbar lane painted beneath a diff list.
pub(crate) fn horizontal_bar(id: impl Into<ElementId>, scroll: UniformListScrollHandle) -> HorizontalBar {
    HorizontalBar { id: id.into(), scroll }
}

pub(crate) struct OverviewBar {
    id: ElementId,
    scroll: UniformListScrollHandle,
    total_rows: usize,
    marks: Arc<Vec<OverviewMark>>,
    active: Option<Range<usize>>,
}

pub(crate) struct HorizontalBar {
    id: ElementId,
    scroll: UniformListScrollHandle,
}

#[derive(Default)]
struct State {
    hovered: bool,
    /// Offset from the thumb's leading edge where the pointer grabbed it.
    grab: Option<f32>,
}

struct Geometry {
    track_start: f32,
    track_len: f32,
    thumb_at: f32,
    thumb_len: f32,
    scrollable: bool,
}

impl Geometry {
    fn new(track_start: f32, track_len: f32, min_thumb: f32, (offset, max, viewport): (f32, f32, f32)) -> Self {
        let scrollable = max > 0.5 && track_len > 0.;
        let content = viewport + max;
        let thumb_len = if scrollable && content > 0. {
            (viewport / content * track_len).max(min_thumb).min(track_len)
        } else {
            track_len
        };
        let thumb_at =
            track_start + if scrollable { (offset / max).clamp(0., 1.) * (track_len - thumb_len) } else { 0. };
        Self { track_start, track_len, thumb_at, thumb_len, scrollable }
    }

    fn offset_for(&self, thumb_pos: f32, max: f32) -> f32 {
        let room = self.track_len - self.thumb_len;
        if room <= 0. { 0. } else { ((thumb_pos - self.track_start) / room).clamp(0., 1.) * max }
    }
}

impl IntoElement for OverviewBar {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for OverviewBar {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style { flex_shrink: 0., ..Default::default() };
        style.size.width = px(OVERVIEW_WIDTH).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::BlockMouse)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let state = window.with_element_state(id, |s: Option<Rc<RefCell<State>>>, _| {
            let s = s.unwrap_or_default();
            (s.clone(), s)
        });
        let t = theme(cx).clone();
        let metrics = self.scroll.metrics(Axis::Vertical);
        let g = Geometry::new(f32::from(bounds.top()), f32::from(bounds.size.height), MIN_THUMB, metrics);

        // Track background + crisp left separator border.
        window.paint_quad(fill(bounds, t.panel));
        let border = Bounds::new(bounds.origin, size(px(1.), bounds.size.height));
        window.paint_quad(fill(border, t.border_variant));

        // Colour-coded change markers mapped proportionally across the track.
        let total = self.total_rows.max(1) as f32;
        if g.track_len > 0. {
            let mark_x = bounds.left() + px(4.);
            let mark_w = px((OVERVIEW_WIDTH - 7.).max(4.));
            for mark in self.marks.iter() {
                let y0 = g.track_start + (mark.start as f32 / total) * g.track_len;
                let y1 = g.track_start + (mark.end as f32 / total) * g.track_len;
                let h = (y1 - y0).max(MIN_MARK).min(g.track_len);
                let y = y0.min(g.track_start + g.track_len - h).max(g.track_start);
                let color = match mark.kind {
                    MarkKind::Added => t.success.opacity(0.88),
                    MarkKind::Removed => t.error.opacity(0.88),
                };
                let rect = Bounds::new(point(mark_x, px(y)), size(mark_w, px(h)));
                window.paint_quad(fill(rect, color).corner_radii(px(1.)));
            }

            // Active change indicator on the left edge of the track.
            if let Some(active) = &self.active {
                let y0 = g.track_start + (active.start as f32 / total) * g.track_len;
                let y1 = g.track_start + (active.end as f32 / total) * g.track_len;
                let h = (y1 - y0).max(6.).min(g.track_len);
                let y = y0.min(g.track_start + g.track_len - h).max(g.track_start);
                let rect = Bounds::new(point(bounds.left() + px(1.), px(y)), size(px(2.5), px(h)));
                window.paint_quad(fill(rect, t.accent).corner_radii(px(1.)));
            }
        }

        // Translucent viewport thumb drawn over the markers so colours shine through.
        let (hovered, dragging) = {
            let mut s = state.borrow_mut();
            s.hovered = hitbox.is_hovered(window);
            (s.hovered, s.grab.is_some())
        };
        if g.scrollable {
            let (fill_alpha, border_alpha) = if dragging {
                (0.38, 0.72)
            } else if hovered {
                (0.28, 0.56)
            } else {
                (0.18, 0.38)
            };
            let thumb = Bounds::new(
                point(bounds.left() + px(2.), px(g.thumb_at)),
                size(px((OVERVIEW_WIDTH - 4.).max(6.)), px(g.thumb_len)),
            );
            window.paint_quad(quad(
                thumb,
                px(2.5),
                t.text_placeholder.opacity(fill_alpha),
                px(1.),
                t.text_placeholder.opacity(border_alpha),
                gpui::BorderStyle::Solid,
            ));
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        } else {
            window.set_cursor_style(CursorStyle::Arrow, hitbox);
        }

        wire_drag(bounds, Axis::Vertical, MIN_THUMB, self.scroll.clone(), state, hitbox.clone(), window);
    }
}

impl IntoElement for HorizontalBar {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for HorizontalBar {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style { flex_shrink: 0., ..Default::default() };
        style.size.width = relative(1.).into();
        style.size.height = px(HBAR_HEIGHT).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Hitbox {
        window.insert_hitbox(bounds, HitboxBehavior::BlockMouse)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(id) = id else { return };
        let state = window.with_element_state(id, |s: Option<Rc<RefCell<State>>>, _| {
            let s = s.unwrap_or_default();
            (s.clone(), s)
        });
        let t = theme(cx).clone();
        let metrics = self.scroll.metrics(Axis::Horizontal);
        let g = Geometry::new(f32::from(bounds.left()), f32::from(bounds.size.width), MIN_HTHUMB, metrics);

        // Always-visible track with top border so the horizontal bar is unmistakable.
        window.paint_quad(fill(bounds, t.panel));
        let border = Bounds::new(bounds.origin, size(bounds.size.width, px(1.)));
        window.paint_quad(fill(border, t.border_variant));

        let (hovered, dragging) = {
            let mut s = state.borrow_mut();
            s.hovered = hitbox.is_hovered(window);
            (s.hovered, s.grab.is_some())
        };
        if g.scrollable {
            let alpha = if dragging {
                0.85
            } else if hovered {
                0.68
            } else {
                0.48
            };
            let thumb = Bounds::new(
                point(px(g.thumb_at), bounds.top() + px(2.5)),
                size(px(g.thumb_len), px((HBAR_HEIGHT - 4.5).max(4.))),
            );
            window.paint_quad(fill(thumb, t.text_placeholder.opacity(alpha)).corner_radii(px(3.5)));
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        } else {
            window.set_cursor_style(CursorStyle::Arrow, hitbox);
        }

        wire_drag(bounds, Axis::Horizontal, MIN_HTHUMB, self.scroll.clone(), state, hitbox.clone(), window);
    }
}

fn wire_drag(
    bounds: Bounds<Pixels>,
    axis: Axis,
    min_thumb: f32,
    scroll: UniformListScrollHandle,
    state: Rc<RefCell<State>>,
    hitbox: Hitbox,
    window: &mut Window,
) {
    let (start, len) = match axis {
        Axis::Vertical => (f32::from(bounds.top()), f32::from(bounds.size.height)),
        Axis::Horizontal => (f32::from(bounds.left()), f32::from(bounds.size.width)),
    };
    let pos_of = move |p: gpui::Point<Pixels>| f32::from(if axis == Axis::Vertical { p.y } else { p.x });

    let hitbox_down = hitbox.clone();
    window.on_mouse_event({
        let (state, scroll) = (state.clone(), scroll.clone());
        move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left || !hitbox_down.is_hovered(window) {
                return;
            }
            cx.stop_propagation();
            let metrics = scroll.metrics(axis);
            let g = Geometry::new(start, len, min_thumb, metrics);
            if !g.scrollable {
                return;
            }
            let at = pos_of(e.position);
            if at >= g.thumb_at && at <= g.thumb_at + g.thumb_len {
                state.borrow_mut().grab = Some(at - g.thumb_at);
            } else {
                let grab = g.thumb_len / 2.;
                scroll.scroll_to(axis, g.offset_for(at - grab, metrics.1));
                state.borrow_mut().grab = Some(grab);
            }
            window.refresh();
        }
    });
    let hitbox_move = hitbox;
    window.on_mouse_event({
        let (state, scroll) = (state.clone(), scroll);
        move |e: &MouseMoveEvent, phase, window, _| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let grab = state.borrow().grab;
            match grab {
                Some(grab) if e.dragging() => {
                    let metrics = scroll.metrics(axis);
                    let g = Geometry::new(start, len, min_thumb, metrics);
                    if g.scrollable {
                        scroll.scroll_to(axis, g.offset_for(pos_of(e.position) - grab, metrics.1));
                        window.refresh();
                    }
                }
                _ if state.borrow().hovered != hitbox_move.is_hovered(window) => window.refresh(),
                _ => {}
            }
        }
    });
    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, _| {
        if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && state.borrow_mut().grab.take().is_some() {
            window.refresh();
        }
    });
}
