use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::{ActiveTheme, ClickHandler, Icon, IconName};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Checked,
    /// Some of what the box stands for is checked.
    Mixed,
}

impl CheckState {
    pub fn from_bool(checked: bool) -> Self {
        if checked {
            Self::Checked
        } else {
            Self::Unchecked
        }
    }

    pub fn from_counts(checked: usize, total: usize) -> Self {
        if checked == 0 {
            Self::Unchecked
        } else if checked == total {
            Self::Checked
        } else {
            Self::Mixed
        }
    }
}

#[derive(IntoElement)]
pub struct Checkbox {
    id: ElementId,
    state: CheckState,
    label: Option<SharedString>,
    disabled: bool,
    on_click: Option<ClickHandler>,
}

impl Checkbox {
    pub fn new(id: impl Into<ElementId>, state: CheckState) -> Self {
        Self {
            id: id.into(),
            state,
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

impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let filled = self.state != CheckState::Unchecked;
        let mark = match self.state {
            CheckState::Checked => Some(IconName::Check),
            CheckState::Mixed => Some(IconName::Minus),
            CheckState::Unchecked => None,
        };
        let disabled = self.disabled;
        let selector = self.id.clone();
        div()
            .id(self.id)
            .debug_selector(move || format!("checkbox-{selector}"))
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
                    .rounded(px(4.))
                    .when(filled, |this| this.bg(theme.accent))
                    .when(!filled, |this| {
                        this.border_1()
                            .border_color(theme.border_strong)
                            .bg(theme.field)
                    })
                    .when_some(mark, |this, mark| {
                        this.child(Icon::new(mark).size(px(11.)).text_color(gpui::white()))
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
