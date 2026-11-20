use gpui::{
    Anchor, AnyElement, AnyView, App, Bounds, Context, DismissEvent, Entity, EventEmitter,
    Focusable, IntoElement, Pixels, Point, Render, Subscription, Window, anchored, deferred, div,
    point, prelude::*, px,
};

use crate::ActiveTheme;

enum Placement {
    At(Point<Pixels>),
    Below(Bounds<Pixels>),
    Above(Bounds<Pixels>),
}

/// A floating view a parent view owns while it is open: a menu, a popover or a picker.
/// Dismissing the view clears the slot the parent keeps it in.
pub struct Popup {
    view: AnyView,
    placement: Placement,
    _dismiss: Subscription,
    kept: Vec<Subscription>,
}

impl Popup {
    /// Opens `content` with its top-left corner at `position`, as for a context menu.
    pub fn at<V, T>(
        content: Entity<T>,
        position: Point<Pixels>,
        slot: fn(&mut V) -> &mut Option<Popup>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self
    where
        V: 'static,
        T: Render + Focusable + EventEmitter<DismissEvent>,
    {
        Self::open(content, Placement::At(position), slot, window, cx)
    }

    /// Opens `content` under `target`, as for a dropdown.
    pub fn below<V, T>(
        content: Entity<T>,
        target: Bounds<Pixels>,
        slot: fn(&mut V) -> &mut Option<Popup>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self
    where
        V: 'static,
        T: Render + Focusable + EventEmitter<DismissEvent>,
    {
        Self::open(content, Placement::Below(target), slot, window, cx)
    }

    /// Opens `content` above `target`.
    pub fn above<V, T>(
        content: Entity<T>,
        target: Bounds<Pixels>,
        slot: fn(&mut V) -> &mut Option<Popup>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self
    where
        V: 'static,
        T: Render + Focusable + EventEmitter<DismissEvent>,
    {
        Self::open(content, Placement::Above(target), slot, window, cx)
    }

    fn open<V, T>(
        content: Entity<T>,
        placement: Placement,
        slot: fn(&mut V) -> &mut Option<Popup>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self
    where
        V: 'static,
        T: Render + Focusable + EventEmitter<DismissEvent>,
    {
        window.focus(&content.focus_handle(cx), cx);
        let dismiss = cx.subscribe_in(&content, window, move |this, _, _: &DismissEvent, _, cx| {
            *slot(this) = None;
            cx.notify();
        });
        Self {
            view: content.into(),
            placement,
            _dismiss: dismiss,
            kept: Vec::new(),
        }
    }

    /// Keeps `subscription`, such as one to the popup's own events, as long as it is open.
    pub fn keep(mut self, subscription: Subscription) -> Self {
        self.kept.push(subscription);
        self
    }

    /// The view shown, when it is a `T`.
    pub fn view<T: 'static>(&self) -> Option<Entity<T>> {
        self.view.clone().downcast::<T>().ok()
    }

    /// Draws the popup above layers up to `priority`, for popups opened inside dialogs.
    pub fn render_above(&self, priority: usize) -> AnyElement {
        self.render_with_priority(priority + 1)
    }

    pub fn render(&self) -> AnyElement {
        self.render_with_priority(1)
    }

    fn render_with_priority(&self, priority: usize) -> AnyElement {
        let placement = match self.placement {
            Placement::At(position) => anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.)),
            Placement::Below(target) => anchored()
                .attach(target, Anchor::BottomLeft)
                .offset(point(px(0.), px(4.))),
            Placement::Above(target) => anchored()
                .anchor(Anchor::BottomLeft)
                .attach(target, Anchor::TopLeft)
                .offset(point(px(0.), px(-4.))),
        };
        deferred(placement.child(self.view.clone()))
            .with_priority(priority)
            .into_any_element()
    }
}

/// The panel of a popover: background, border, corners and shadow.
pub fn popover_panel(cx: &App) -> gpui::Div {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow(theme.popover_shadow())
        .font_family(theme.font.clone())
        .text_color(theme.text)
        .text_size(px(13.))
}
