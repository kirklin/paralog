use gpui::{
    AnyElement, AnyView, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, Pixels, Render, SharedString, Subscription, Window, deferred, div,
    prelude::*, px,
};

use crate::ActiveTheme;

/// A dialog that blocks the window until it is dismissed. Focus returns to where it was.
pub struct Modal {
    view: AnyView,
    _dismiss: Subscription,
    kept: Vec<Subscription>,
}

/// The layer dialogs are drawn in; popups opened inside a dialog go above it.
pub const MODAL_PRIORITY: usize = 3;

impl Modal {
    pub fn open<V, T>(
        content: Entity<T>,
        slot: fn(&mut V) -> &mut Option<Modal>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self
    where
        V: 'static,
        T: Render + Focusable + EventEmitter<DismissEvent>,
    {
        let previous: Option<FocusHandle> = window.focused(cx);
        window.focus(&content.focus_handle(cx), cx);
        let dismiss = cx.subscribe_in(
            &content,
            window,
            move |this, _, _: &DismissEvent, window, cx| {
                *slot(this) = None;
                if let Some(previous) = &previous {
                    window.focus(previous, cx);
                }
                cx.notify();
            },
        );
        Self {
            view: content.into(),
            _dismiss: dismiss,
            kept: Vec::new(),
        }
    }

    /// Keeps `subscription`, such as one to the dialog's own events, while it is open.
    pub fn keep(mut self, subscription: Subscription) -> Self {
        self.kept.push(subscription);
        self
    }

    /// The dialog shown, when it is a `T`.
    pub fn view<T: 'static>(&self) -> Option<Entity<T>> {
        self.view.clone().downcast::<T>().ok()
    }

    pub fn render(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        deferred(
            div()
                .id("modal-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(96.))
                .bg(theme.overlay)
                .occlude()
                .child(self.view.clone()),
        )
        .with_priority(MODAL_PRIORITY)
        .into_any_element()
    }
}

/// The panel of a dialog with its title.
pub fn dialog_panel(title: impl Into<SharedString>, width: Pixels, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .w(width)
        .max_h(px(720.))
        .rounded(theme.radius_large)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow(theme.popover_shadow())
        .font_family(theme.font.clone())
        .text_color(theme.text)
        .text_size(px(13.))
        .child(
            div()
                .px(px(20.))
                .pt(px(18.))
                .pb(px(10.))
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
}

/// The row of buttons at the bottom of a dialog, aligned to the right.
pub fn dialog_footer() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .px(px(20.))
        .pt(px(12.))
        .pb(px(18.))
}

/// The padded content area of a dialog.
pub fn dialog_body() -> gpui::Div {
    div().flex().flex_col().gap(px(12.)).px(px(20.)).py(px(4.))
}
