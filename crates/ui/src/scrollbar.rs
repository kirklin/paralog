use gpui::{
    App, Bounds, Canvas, DispatchPhase, ElementId, Hitbox, HitboxBehavior, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, Window, canvas,
    fill, point, prelude::*, px, size,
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

fn geometry(handle: &ScrollHandle, track: Bounds<Pixels>) -> Option<Geometry> {
    let viewport = handle.bounds().size.height;
    let max = handle.max_offset().y;
    if max <= px(0.5) || viewport <= px(0.) {
        return None;
    }
    let content = viewport + max;
    let thumb_height = (track.size.height * (viewport / content))
        .max(MIN_THUMB)
        .min(track.size.height);
    let progress = (-handle.offset().y / max).clamp(0., 1.);
    let top = track.origin.y + (track.size.height - thumb_height) * progress;
    let thumb = Bounds::new(
        point(track.right() - THUMB_WIDTH - px(2.), top),
        size(THUMB_WIDTH, thumb_height),
    );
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
    let drag = window.use_keyed_state(id.into(), cx, |_, _| Drag::default());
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
            let Some(current) = geometry(&handle, bounds) else {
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
                    let Some(geometry) = geometry(&handle, bounds) else {
                        return;
                    };
                    let grab = if geometry.thumb.contains(&event.position) {
                        event.position.y - geometry.thumb.origin.y
                    } else {
                        let grab = geometry.thumb.size.height / 2.;
                        scroll_to(&handle, &geometry, event.position.y - grab);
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
                    if let Some(geometry) = geometry(&handle, bounds) {
                        scroll_to(&handle, &geometry, event.position.y - state.grab);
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
    .top_0()
    .right_0()
    .h_full()
    .w(WIDTH)
}

fn scroll_to(handle: &ScrollHandle, geometry: &Geometry, thumb_top: Pixels) {
    let travel = geometry.track.size.height - geometry.thumb.size.height;
    if travel <= px(0.) {
        return;
    }
    let progress = ((thumb_top - geometry.track.origin.y) / travel).clamp(0., 1.);
    let offset = handle.offset();
    handle.set_offset(Point {
        x: offset.x,
        y: -(geometry.max * progress),
    });
}
