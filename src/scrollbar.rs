//! Scrollbars, as HackDesk draws them: a thin rounded thumb on a clear track.
//!
//! Where the system keeps scrollbars in view, one has a gutter of its own ([`gutter`]) and is always
//! there. On a Mac that hides them, it floats over the content and shows while that scrolls.
//!
//! Put it in the box around what scrolls, after it. The box must be `relative()`:
//!
//! ```ignore
//! div().relative()
//!     .child(div().id("list").overflow_y_scroll().track_scroll(&self.scroll).children(rows))
//!     .child(scrollbar("list-scrollbar", &self.scroll))
//! ```

use crate::theme::ActiveTheme;
use gpui::{
    Along, App, Axis, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Position, ScrollHandle, Style, Styled, Window, canvas, fill,
    linear_color_stop, linear_gradient, point, px, relative, size,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How wide a scrollbar is, and the clear part around its thumb.
const TRACK: Pixels = px(12.);
const INSET: Pixels = px(3.);
const LEAST_THUMB: Pixels = px(32.);
/// How long a floating scrollbar stays after the last move.
const LINGER: Duration = Duration::from_millis(900);

/// The room beside the content for its scrollbar.
pub fn gutter(cx: &App) -> Pixels {
    if cx.should_auto_hide_scrollbars() { px(0.) } else { TRACK }
}

/// The scrollbar of what `handle` scrolls, at the right edge of the box around it.
pub fn scrollbar(id: impl Into<ElementId>, handle: &ScrollHandle) -> Scrollbar {
    Scrollbar { id: id.into(), handle: handle.clone() }
}

/// Covers the edges past which there is more of what `handle` scrolls with a gradient of `color`, the
/// colour behind it. `length` is how far each gradient reaches.
pub fn edge_fades(handle: &ScrollHandle, axis: Axis, length: f32, color: Hsla) -> impl IntoElement + use<> {
    let handle = handle.clone();
    let paint = move |bounds: Bounds<Pixels>, (): (), window: &mut Window, _: &mut App| {
        let scrolled = -handle.offset().along(axis);
        let gradient = |angle| {
            linear_gradient(angle, linear_color_stop(color, 0.), linear_color_stop(color.opacity(0.), 1.))
        };
        let strip = bounds.size.apply_along(axis, |_| px(length));
        let (start, end) = match axis {
            Axis::Horizontal => (90., 270.),
            Axis::Vertical => (180., 0.),
        };
        if scrolled > px(0.5) {
            window.paint_quad(fill(Bounds::new(bounds.origin, strip), gradient(start)));
        }
        if handle.max_offset().along(axis) - scrolled > px(0.5) {
            let origin = bounds.bottom_right() - point(strip.width, strip.height);
            window.paint_quad(fill(Bounds::new(origin, strip), gradient(end)));
        }
    };
    canvas(|_, _, _| (), paint).absolute().inset_0()
}

pub struct Scrollbar {
    id: ElementId,
    handle: ScrollHandle,
}

#[derive(Default)]
struct State {
    /// Where on the thumb the pointer holds it.
    grabbed: Option<Pixels>,
    hovered: bool,
    offset: Option<Pixels>,
    moved: Option<Instant>,
}

pub struct Prepainted {
    state: Rc<RefCell<State>>,
    track: Hitbox,
    thumb: Bounds<Pixels>,
}

impl Element for Scrollbar {
    type RequestLayoutState = ();
    type PrepaintState = Option<Prepainted>;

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
        let mut style = Style { position: Position::Absolute, ..Style::default() };
        style.inset.top = px(0.).into();
        style.inset.right = px(0.).into();
        style.size.width = TRACK.into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Prepainted> {
        let state = window.with_element_state(id?, |state: Option<Rc<RefCell<State>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let thumb = thumb(bounds, &self.handle)?;
        if cx.should_auto_hide_scrollbars() {
            let mut state = state.borrow_mut();
            let offset = self.handle.offset().y;
            let held = state.grabbed.is_some() || state.hovered;
            if state.offset.replace(offset).is_some_and(|before| before != offset) || held {
                state.moved = Some(Instant::now());
                // Draws again once it is time to hide it.
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(LINGER).await;
                        cx.update(|window, _| window.refresh()).ok();
                    })
                    .detach();
            }
            if state.moved.is_none_or(|at| at.elapsed() >= LINGER) {
                return None;
            }
        }
        let track = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        Some(Prepainted { state, track, thumb })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepainted: &mut Option<Prepainted>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(Prepainted { state, track, thumb }) = prepainted.take() else { return };
        window.set_cursor_style(CursorStyle::Arrow, &track);
        let over = thumb.contains(&window.mouse_position()) && track.is_hovered(window);
        state.borrow_mut().hovered = over;
        let strong = over || state.borrow().grabbed.is_some();
        let ink = cx.colors().text_default.opacity(if strong { 0.4 } else { 0.24 });
        let visible = thumb.inset(INSET);
        window.paint_quad(fill(visible, ink).corner_radii(visible.size.width / 2.));

        // Moves the thumb's top to `y`.
        let handle = self.handle.clone();
        let drag_to = move |y: Pixels| {
            let room = bounds.size.height - thumb.size.height;
            let part = ((y - bounds.top()) / room.max(px(1.))).clamp(0., 1.);
            handle.set_offset(point(handle.offset().x, -handle.max_offset().y * part));
        };
        window.on_mouse_event({
            let (state, handle) = (state.clone(), self.handle.clone());
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.button != MouseButton::Left
                    || !track.is_hovered(window)
                {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                if thumb.contains(&event.position) {
                    state.borrow_mut().grabbed = Some(event.position.y - thumb.top());
                } else {
                    // Beside the thumb: a page towards the pointer.
                    let page = handle.bounds().size.height * 0.875;
                    let by = if event.position.y < thumb.top() { page } else { -page };
                    let offset = handle.offset();
                    let y = (offset.y + by).clamp(-handle.max_offset().y, px(0.));
                    handle.set_offset(point(offset.x, y));
                }
                window.refresh();
            }
        });
        window.on_mouse_event({
            let state = state.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                let mut state = state.borrow_mut();
                if phase == DispatchPhase::Capture
                    && let Some(grabbed) = state.grabbed
                {
                    if event.dragging() {
                        cx.stop_propagation();
                        drag_to(event.position.y - grabbed);
                    } else {
                        state.grabbed = None;
                    }
                    window.refresh();
                } else if phase == DispatchPhase::Bubble && thumb.contains(&event.position) != state.hovered {
                    window.refresh();
                }
            }
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && state.borrow_mut().grabbed.take().is_some() {
                window.refresh();
            }
        });
    }
}

/// The thumb and the clear part around it, unless all of the content is in view.
fn thumb(track: Bounds<Pixels>, handle: &ScrollHandle) -> Option<Bounds<Pixels>> {
    let hidden = handle.max_offset().y;
    let view = handle.bounds().size.height;
    if hidden < px(1.) || view <= px(0.) {
        return None;
    }
    let height = (track.size.height * (view / (view + hidden))).max(LEAST_THUMB).min(track.size.height);
    let part = (-handle.offset().y / hidden).clamp(0., 1.);
    let top = track.top() + (track.size.height - height) * part;
    Some(Bounds::new(point(track.left(), top), size(track.size.width, height)))
}
