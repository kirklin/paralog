use gpui::{App, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};
use smallvec::SmallVec;

use crate::{ActiveTheme, Icon, IconName, LabelColors};

/// A small rounded name tag, such as a branch name on a commit. It may hold only marks.
#[derive(IntoElement)]
pub struct Pill {
    text: SharedString,
    icons: SmallVec<[IconName; 3]>,
    colors: LabelColors,
    strong: bool,
}

impl Pill {
    pub fn new(text: impl Into<SharedString>, colors: LabelColors) -> Self {
        Self {
            text: text.into(),
            icons: SmallVec::new(),
            colors,
            strong: false,
        }
    }

    /// Adds a mark before the text, after the marks added before.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icons.push(icon);
        self
    }

    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }
}

impl RenderOnce for Pill {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3.))
            .h(px(18.))
            .px(px(6.))
            .rounded(px(4.))
            .bg(self.colors.background)
            .text_color(self.colors.text)
            .text_size(px(11.))
            .font_weight(if self.strong {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .whitespace_nowrap()
            .children(
                self.icons
                    .into_iter()
                    .map(|icon| Icon::new(icon).size(px(11.))),
            )
            .when(!self.text.is_empty(), |this| this.child(self.text))
    }
}

/// A count shown next to a title, such as the number of changed files.
#[derive(IntoElement)]
pub struct CountBadge {
    count: usize,
}

impl CountBadge {
    pub fn new(count: usize) -> Self {
        Self { count }
    }
}

impl RenderOnce for CountBadge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex_none()
            .px(px(5.))
            .min_w(px(18.))
            .h(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .bg(theme.control)
            .text_color(theme.text_secondary)
            .text_size(px(11.))
            .child(self.count.to_string())
    }
}
