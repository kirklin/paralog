use gpui::{
    AbsoluteLength, App, FontWeight, Hsla, IntoElement, RenderOnce, StyleRefinement, Styled,
    Window, div, prelude::*, px,
};

pub use lucide_icons::Icon as IconName;

/// The family of the icon font, for drawing icons as text.
pub const ICON_FONT: &str = "lucide";

/// A glyph from the icon font, drawn in the current text color unless colored.
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    size: AbsoluteLength,
    color: Option<Hsla>,
    style: StyleRefinement,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self {
            name,
            size: px(16.).into(),
            color: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn size(mut self, size: impl Into<AbsoluteLength>) -> Self {
        self.size = size.into();
        self
    }

    pub fn small(self) -> Self {
        self.size(px(14.))
    }

    pub fn xsmall(self) -> Self {
        self.size(px(12.))
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
}

impl From<IconName> for Icon {
    fn from(name: IconName) -> Self {
        Self::new(name)
    }
}

impl Styled for Icon {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut element = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(self.size)
            .font_family(ICON_FONT)
            .font_weight(FontWeight::NORMAL)
            .text_size(self.size)
            .line_height(self.size)
            .when_some(self.color, |this, color| this.text_color(color))
            .child(char::from(self.name).to_string());
        element.style().refine(&self.style);
        element
    }
}
