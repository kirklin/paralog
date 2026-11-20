use gpui::{
    Along, App, Axis, Bounds, Canvas, DispatchPhase, ElementId, Hitbox, HitboxBehavior,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Window,
    canvas, fill, point, prelude::*, px, size,
};

use crate::ActiveTheme;

const WIDTH: Pixels = px(10.);
const THUMB_WIDTH: Pixels = px(6.);
const MIN_THUMB: Pixels = px(24.);

#[derive(Clone, Copy, Default)]
struct Drag {
    active: bool,
    grab: Pixels,
}

struct Geometry {
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    max: Pixels,
}

fn geometry(handle: &ScrollHandle, track: Bounds<Pixels>, axis: Axis) -> Option<Geometry> {
    let viewport = handle.bounds().size.along(axis);
    let max = handle.max_offset().along(axis);
    if max <= px(0.5) || viewport <= px(0.) {
        return None;
    }
    let content = viewport + max;
    let track_length = track.size.along(axis);
    let thumb_length = (track_length * (viewport / content))
        .max(MIN_THUMB)
        .min(track_length);
    let progress = (-handle.offset().along(axis) / max).clamp(0., 1.);
    let start = track.origin.along(axis) + (track_length - thumb_length) * progress;
    let thumb = match axis {
        Axis::Vertical => Bounds::new(
            point(track.right() - THUMB_WIDTH - px(2.), start),
            size(THUMB_WIDTH, thumb_length),
        ),
        Axis::Horizontal => Bounds::new(
            point(start, track.bottom() - THUMB_WIDTH - px(2.)),
            size(thumb_length, THUMB_WIDTH),
        ),
    };
    Some(Geometry { track, thumb, max })
}

/// A thin vertical scrollbar laid over the right edge of its parent, which must be
/// `relative()`. It follows `handle` and lets the user drag the thumb or click the track.
pub fn vertical_scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Canvas<Hitbox> {
    scrollbar(id.into(), handle, Axis::Vertical, window, cx)
        .top_0()
        .right_0()
        .h_full()
        .w(WIDTH)
}

/// A thin horizontal scrollbar laid over the bottom edge of its parent, which must be
/// `relative()`.
pub fn horizontal_scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> Canvas<Hitbox> {
    scrollbar(id.into(), handle, Axis::Horizontal, window, cx)
        .left_0()
        .bottom_0()
        .w_full()
        .h(WIDTH)
}

fn scrollbar(
    id: ElementId,
    handle: &ScrollHandle,
    axis: Axis,
    window: &mut Window,
    cx: &mut App,
) -> Canvas<Hitbox> {
    let drag = window.use_keyed_state(id, cx, |_, _| Drag::default());
    let handle = handle.clone();
    let theme = cx.theme();
    let base = if theme.is_dark() {
        gpui::white()
    } else {
        gpui::black()
    };
    let idle = base.alpha(0.16);
    let active = base.alpha(0.32);
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox: Hitbox, window, cx| {
            let Some(current) = geometry(&handle, bounds, axis) else {
                return;
            };
            let dragging = drag.read(cx).active;
            let hovered = hitbox.is_hovered(window);
            window.paint_quad(
                fill(
                    current.thumb,
                    if dragging || hovered { active } else { idle },
                )
                .corner_radii(THUMB_WIDTH / 2.),
            );
            window.on_mouse_event({
                let drag = drag.clone();
                let handle = handle.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    let Some(geometry) = geometry(&handle, bounds, axis) else {
                        return;
                    };
                    let position = event.position.along(axis);
                    let grab = if geometry.thumb.contains(&event.position) {
                        position - geometry.thumb.origin.along(axis)
                    } else {
                        let grab = geometry.thumb.size.along(axis) / 2.;
                        scroll_to(&handle, &geometry, axis, position - grab);
                        window.refresh();
                        grab
                    };
                    drag.update(cx, |drag, _| *drag = Drag { active: true, grab });
                }
            });
            window.on_mouse_event({
                let drag = drag.clone();
                let handle = handle.clone();
                move |event: &MouseMoveEvent, phase, window, cx| {
                    let state = *drag.read(cx);
                    if phase != DispatchPhase::Bubble || !state.active {
                        return;
                    }
                    if let Some(geometry) = geometry(&handle, bounds, axis) {
                        scroll_to(
                            &handle,
                            &geometry,
                            axis,
                            event.position.along(axis) - state.grab,
                        );
                        window.refresh();
                    }
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event({
                let drag = drag.clone();
                move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && drag.read(cx).active
                    {
                        drag.update(cx, |drag, _| drag.active = false);
                        window.refresh();
                    }
                }
            });
        },
    )
    .absolute()
}

fn scroll_to(handle: &ScrollHandle, geometry: &Geometry, axis: Axis, thumb_start: Pixels) {
    let travel = geometry.track.size.along(axis) - geometry.thumb.size.along(axis);
    if travel <= px(0.) {
        return;
    }
    let progress = ((thumb_start - geometry.track.origin.along(axis)) / travel).clamp(0., 1.);
    let offset = handle.offset();
    handle.set_offset(offset.apply_along(axis, |_| -(geometry.max * progress)));
}
