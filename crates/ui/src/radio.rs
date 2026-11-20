use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::{ActiveTheme, ClickHandler};

/// One choice of a few that exclude each other.
#[derive(IntoElement)]
pub struct Radio {
    id: ElementId,
    selected: bool,
    label: Option<SharedString>,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl Radio {
    pub fn new(id: impl Into<ElementId>, selected: bool) -> Self {
        Self {
            id: id.into(),
            selected,
            label: None,
            disabled: false,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Radio {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let disabled = self.disabled;
        let selector = self.id.clone();
        div()
            .id(self.id)
            .debug_selector(move || format!("radio-{selector}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .when(!disabled, |this| this.cursor_pointer())
            .when(disabled, |this| this.opacity(0.45))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(14.))
                    .rounded_full()
                    .when(self.selected, |this| {
                        this.bg(theme.accent)
                            .child(div().size(px(6.)).rounded_full().bg(gpui::white()))
                    })
                    .when(!self.selected, |this| {
                        this.border_1()
                            .border_color(theme.border_strong)
                            .bg(theme.field)
                    }),
            )
            .when_some(self.label, |this, label| {
                this.child(div().text_size(px(13.)).text_color(theme.text).child(label))
            })
            .when_some(self.on_click.filter(|_| !disabled), |this, handler| {
                this.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    handler(event, window, cx)
                })
            })
    }
}
