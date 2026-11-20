use gpui::{Div, MouseButton, MouseDownEvent, div, prelude::*};

/// Empty space in a title bar: dragging it moves the window and a double click zooms it, as
/// the title bars of the system do. Controls go beside it, never inside, so that pressing
/// them doesn't move the window.
pub fn title_bar_space() -> Div {
    div().on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _| {
        if event.click_count >= 2 {
            window.titlebar_double_click();
        } else {
            window.start_window_move();
        }
    })
}
