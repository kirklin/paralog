use std::rc::Rc;

use gpui::{
    App, Axis, Bounds, Canvas, CursorStyle, DispatchPhase, ElementId, Hitbox, HitboxBehavior,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, canvas,
    prelude::*, px,
};

#[derive(Clone, Copy, Default)]
struct DragState {
    active: bool,
    origin: Pixels,
}

/// An invisible grip along the edge of a panel. While the user drags it, `on_drag` receives
/// how far the pointer moved along `axis` since the drag started; `on_start` fires first so
/// the owner can remember the size it starts from.
pub fn splitter(
    id: impl Into<ElementId>,
    axis: Axis,
    window: &mut Window,
    cx: &mut App,
    on_start: impl Fn(&mut Window, &mut App) + 'static,
    on_drag: impl Fn(Pixels, &mut Window, &mut App) + 'static,
) -> Canvas<Hitbox> {
    let state = window.use_keyed_state(id.into(), cx, |_, _| DragState::default());
    let on_start = Rc::new(on_start);
    let on_drag = Rc::new(on_drag);
    let along = move |point: Point<Pixels>| match axis {
        Axis::Horizontal => point.x,
        Axis::Vertical => point.y,
    };
    let cursor = match axis {
        Axis::Horizontal => CursorStyle::ResizeLeftRight,
        Axis::Vertical => CursorStyle::ResizeUpDown,
    };
    canvas(
        |bounds: Bounds<Pixels>, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, cx| {
            let dragging = state.read(cx).active;
            if dragging {
                window.set_window_cursor_style(cursor);
            } else {
                window.set_cursor_style(cursor, &hitbox);
            }
            window.on_mouse_event({
                let state = state.clone();
                let on_start = on_start.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    state.update(cx, |state, _| {
                        *state = DragState {
                            active: true,
                            origin: along(event.position),
                        }
                    });
                    on_start(window, cx);
                }
            });
            window.on_mouse_event({
                let state = state.clone();
                let on_drag = on_drag.clone();
                move |event: &MouseMoveEvent, phase, window, cx| {
                    let drag = *state.read(cx);
                    if phase == DispatchPhase::Bubble && drag.active {
                        on_drag(along(event.position) - drag.origin, window, cx);
                        window.refresh();
                    }
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.button == MouseButton::Left
                    && state.read(cx).active
                {
                    state.update(cx, |state, _| state.active = false);
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .map(|this| match axis {
        Axis::Horizontal => this.top_0().h_full().w(px(7.)).ml(px(-3.)),
        Axis::Vertical => this.left_0().w_full().h(px(7.)).mt(px(-3.)),
    })
}
