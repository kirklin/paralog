use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, Hsla, IntoElement, Pixels, RenderOnce,
    SharedString, Window, div, prelude::*, px,
};

use crate::{ActiveTheme, Icon, IconName, Tooltip};

pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    /// The one action a surface is about.
    Primary,
    /// A filled neutral button.
    #[default]
    Secondary,
    /// Only shows a background on hover.
    Ghost,
    Danger,
    /// The brand color, for the call to action of an empty state.
    Brand,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    /// 22px, for toolbars inside panels.
    Small,
    /// 28px, the default.
    #[default]
    Medium,
    /// 32px, for dialogs.
    Large,
}

impl ButtonSize {
    fn height(self) -> Pixels {
        match self {
            ButtonSize::Small => px(22.),
            ButtonSize::Medium => px(28.),
            ButtonSize::Large => px(32.),
        }
    }
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    selected: bool,
    full_width: bool,
    tooltip: Option<SharedString>,
    shortcut: Option<SharedString>,
    on_click: Option<ClickHandler>,
    children: Vec<AnyElement>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            trailing_icon: None,
            variant: ButtonVariant::default(),
            size: ButtonSize::default(),
            disabled: false,
            selected: false,
            full_width: false,
            tooltip: None,
            shortcut: None,
            on_click: None,
            children: Vec::new(),
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn trailing_icon(mut self, icon: IconName) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn primary(self) -> Self {
        self.variant(ButtonVariant::Primary)
    }

    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }

    pub fn danger(self) -> Self {
        self.variant(ButtonVariant::Danger)
    }

    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub fn small(self) -> Self {
        self.size(ButtonSize::Small)
    }

    pub fn large(self) -> Self {
        self.size(ButtonSize::Large)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows the button pressed, for toggles.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// The key that triggers the button, shown in its tooltip.
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

pub(crate) struct ButtonColors {
    pub background: Hsla,
    pub hover: Hsla,
    pub text: Hsla,
    pub border: Option<Hsla>,
}

pub(crate) fn colors(variant: ButtonVariant, selected: bool, cx: &App) -> ButtonColors {
    let theme = cx.theme();
    match variant {
        ButtonVariant::Primary => ButtonColors {
            background: theme.primary,
            hover: theme.primary_hover,
            text: theme.on_primary,
            border: None,
        },
        ButtonVariant::Secondary => ButtonColors {
            background: if selected {
                theme.selected
            } else {
                theme.control.alpha(theme.control.a * 0.5)
            },
            hover: theme.control,
            text: theme.text,
            border: Some(theme.border),
        },
        ButtonVariant::Ghost => ButtonColors {
            background: if selected {
                theme.selected
            } else {
                gpui::transparent_black()
            },
            hover: if selected {
                theme.selected
            } else {
                theme.hover
            },
            text: if selected {
                theme.text
            } else {
                theme.text_secondary
            },
            border: None,
        },
        ButtonVariant::Danger => ButtonColors {
            background: theme.danger,
            hover: theme.danger.blend(gpui::white().alpha(0.1)),
            text: gpui::white(),
            border: None,
        },
        ButtonVariant::Brand => ButtonColors {
            background: theme.brand_strong,
            hover: theme.brand,
            text: gpui::white(),
            border: None,
        },
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let colors = colors(self.variant, self.selected, cx);
        let height = self.size.height();
        let icon_only =
            self.label.is_none() && self.children.is_empty() && self.trailing_icon.is_none();
        let icon_size = if self.size == ButtonSize::Small {
            px(14.)
        } else {
            px(16.)
        };
        let tooltip = self
            .tooltip
            .clone()
            .map(|text| (text, self.shortcut.clone()));
        let disabled = self.disabled;
        let selector = self.id.clone();

        div()
            .id(self.id)
            .debug_selector(move || format!("button-{selector}"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(height)
            .when(icon_only, |this| this.w(height))
            .when(!icon_only, |this| {
                this.px(match self.size {
                    ButtonSize::Small => px(8.),
                    ButtonSize::Medium => px(12.),
                    ButtonSize::Large => px(14.),
                })
            })
            .when(self.full_width, |this| this.w_full())
            .rounded(theme.radius)
            .bg(colors.background)
            .when_some(colors.border, |this, border| {
                this.border_1().border_color(border)
            })
            .text_color(colors.text)
            .text_size(if self.size == ButtonSize::Small {
                px(12.)
            } else {
                px(13.)
            })
            .font_weight(if self.variant == ButtonVariant::Ghost {
                FontWeight::NORMAL
            } else {
                FontWeight::MEDIUM
            })
            .when(disabled, |this| this.opacity(0.45))
            .when(!disabled, |this| {
                let hover = colors.hover;
                this.cursor_pointer().hover(move |style| style.bg(hover))
            })
            .when_some(self.icon, |this, icon| {
                this.child(Icon::new(icon).size(icon_size))
            })
            .when_some(self.label, |this, label| this.child(label))
            .children(self.children)
            .when_some(self.trailing_icon, |this, icon| {
                this.child(Icon::new(icon).size(px(12.)).text_color(theme.text_muted))
            })
            .when_some(self.on_click.filter(|_| !disabled), |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .when_some(tooltip, |this, (text, shortcut)| {
                this.tooltip(move |window, cx| {
                    Tooltip::view(text.clone(), shortcut.clone(), window, cx)
                })
            })
    }
}
