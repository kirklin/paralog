use gpui::{
    AnyView, App, Context, Div, IntoElement, Render, SharedString, Window, div, prelude::*, px,
};

use crate::ActiveTheme;

/// The small label shown while the pointer rests on a control.
pub struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    pub fn view(
        text: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        _: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        let text = text.into();
        cx.new(|_| Tooltip { text, shortcut }).into()
    }

    /// A tooltip builder for `.tooltip(...)` that shows `text`.
    pub fn text(
        text: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        move |window, cx| Tooltip::view(text.clone(), None, window, cx)
    }

    /// A tooltip builder that shows `text` and the keys that do the same.
    pub fn text_with_shortcut(
        text: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        let shortcut = shortcut.into();
        move |window, cx| Tooltip::view(text.clone(), Some(shortcut.clone()), window, cx)
    }
}

/// What a tooltip shows: `text`, then the keys that do the same, dimmer. Views that draw
/// their own controls place it themselves.
pub fn tooltip_label(text: SharedString, shortcut: Option<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .max_w(px(360.))
        .px(px(8.))
        .py(px(4.))
        .rounded(theme.radius)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow(theme.popover_shadow())
        .text_size(px(12.))
        .text_color(theme.text)
        .font_family(theme.font.clone())
        .child(text)
        .when_some(shortcut, |this, shortcut| {
            this.child(div().text_color(theme.text_muted).child(shortcut))
        })
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().pl(px(8.)).pt(px(10.)).child(tooltip_label(
            self.text.clone(),
            self.shortcut.clone(),
            cx,
        ))
    }
}
