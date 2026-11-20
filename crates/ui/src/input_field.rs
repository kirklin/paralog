use gpui::{AnyElement, App, Entity, IntoElement, Pixels, RenderOnce, Window, div, prelude::*, px};

use crate::{ActiveTheme, Icon, IconName, TextInput};

/// The framed box around a [`TextInput`], with an optional leading icon and trailing controls.
#[derive(IntoElement)]
pub struct InputField {
    input: Entity<TextInput>,
    icon: Option<IconName>,
    trailing: Vec<AnyElement>,
    height: Option<Pixels>,
    borderless: bool,
}

impl InputField {
    pub fn new(input: &Entity<TextInput>) -> Self {
        Self {
            input: input.clone(),
            icon: None,
            trailing: Vec::new(),
            height: None,
            borderless: false,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    /// Drops the frame, for inputs that sit in a toolbar.
    pub fn borderless(mut self) -> Self {
        self.borderless = true;
        self
    }
}

impl RenderOnce for InputField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let input = self.input.read(cx);
        let focused = input.is_focused(window);
        let multiline = input.is_multiline();
        let height = self
            .height
            .unwrap_or(if multiline { px(80.) } else { px(28.) });
        div()
            .flex()
            .when(!multiline, |this| this.items_center())
            .w_full()
            .h(height)
            .px(px(8.))
            .when(multiline, |this| this.py(px(6.)))
            .gap(px(6.))
            .rounded(theme.radius)
            .text_size(px(13.))
            .text_color(theme.text)
            .when(!self.borderless, |this| {
                this.bg(theme.field).border_1().border_color(if focused {
                    theme.accent
                } else {
                    theme.border_strong
                })
            })
            .when_some(self.icon, |this, icon| {
                this.child(Icon::new(icon).size(px(14.)).text_color(theme.text_muted))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .when(!multiline, |this| this.items_center())
                    .child(self.input),
            )
            .children(self.trailing)
    }
}
