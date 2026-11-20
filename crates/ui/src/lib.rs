mod actions;
mod button;
mod checkbox;
mod color_picker;
mod icon;
mod input_field;
mod label;
mod look;
mod menu;
mod modal;
mod picker;
mod popup;
mod radio;
mod scrollbar;
mod splitter;
mod text_input;
mod theme;
mod title_bar;
mod toast;
mod tooltip;

use std::borrow::Cow;

use gpui::App;

pub use actions::*;
pub use button::*;
pub use checkbox::*;
pub use color_picker::*;
pub use icon::*;
pub use input_field::*;
pub use label::*;
pub use look::*;
pub use menu::*;
pub use modal::*;
pub use picker::*;
pub use popup::*;
pub use radio::*;
pub use scrollbar::*;
pub use splitter::*;
pub use text_input::*;
pub use theme::*;
pub use title_bar::*;
pub use toast::*;
pub use tooltip::*;

/// Loads the icon font and the code font, installs the light palette and binds the keys the
/// components listen to. Call once before opening the first window.
pub fn init(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(lucide_icons::LUCIDE_FONT_BYTES),
            Cow::Borrowed(include_bytes!("../fonts/KirkMono-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/KirkMono-Italic.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/KirkMono-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/KirkMono-Bold.ttf")),
        ])
        .expect("the icon and code fonts are valid");
    cx.set_global(Theme::light());
    actions::bind_keys(cx);
}

/// Switches to the palette of `look`, redrawing every window.
pub fn set_look(look: Look, cx: &mut App) {
    if cx.theme().look != look {
        cx.set_global(Theme::new(look));
        cx.refresh_windows();
    }
}
