use std::rc::Rc;

use gpui::{App, IntoElement, StyledText, Window, div, prelude::*, px};
use syntax::Language;
use ui::{Accent, Appearance, Button, CODE_FONT_SIZES, CodeTheme, IconName, Look, Radio, Theme};

use crate::diff::paint::{expand_tabs, styled_runs};
use crate::i18n::t;

/// What a control calls with the value the user picked.
pub type Pick<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// Code that shows each kind of color of a code theme.
const SAMPLE: &str = "// Adds up the price of every item
fn total(items: &[Item]) -> u32 {
    let label = \"total\";
    items.iter().map(|item| item.price * 2).sum()
}";

pub fn accent_name(accent: Accent) -> &'static str {
    match accent {
        Accent::Ink => t().accent_ink,
        Accent::Blue => t().accent_blue,
        Accent::Purple => t().accent_purple,
        Accent::Pink => t().accent_pink,
        Accent::Orange => t().accent_orange,
        Accent::Green => t().accent_green,
        Accent::Teal => t().accent_teal,
        Accent::Graphite => t().accent_graphite,
    }
}

/// The main colors to pick from, the chosen one ringed and named beside them.
pub fn accent_picker(
    id: &'static str,
    chosen: Accent,
    appearance: Appearance,
    theme: &Theme,
    pick: Pick<Accent>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .children(Accent::ALL.into_iter().enumerate().map(|(index, accent)| {
            let color = accent.swatch(appearance);
            let pick = pick.clone();
            let selected = accent == chosen;
            div()
                .id((id, index))
                .debug_selector(move || format!("{id}-{index}"))
                .flex_none()
                .size(px(24.))
                .p(px(2.))
                .rounded_full()
                .border_2()
                .border_color(if selected {
                    color
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .child(div().size_full().rounded_full().bg(color))
                .on_click(move |_, window, cx| pick(accent, window, cx))
        }))
        .child(
            div()
                .pl(px(8.))
                .text_color(theme.text_secondary)
                .child(accent_name(chosen)),
        )
}

/// The code themes to pick from.
pub fn code_theme_picker(
    id: &'static str,
    chosen: CodeTheme,
    pick: Pick<CodeTheme>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_wrap()
        .gap_x(px(18.))
        .gap_y(px(8.))
        .children(
            CodeTheme::ALL
                .into_iter()
                .enumerate()
                .map(|(index, code_theme)| {
                    let pick = pick.clone();
                    Radio::new((id, index), code_theme == chosen)
                        .label(code_theme.name())
                        .on_click(move |_, window, cx| pick(code_theme, window, cx))
                }),
        )
}

/// The size of code, a step smaller or larger at a time.
pub fn font_size_stepper(
    id: &'static str,
    size: f32,
    theme: &Theme,
    change: Pick<f32>,
) -> impl IntoElement {
    let (smallest, largest) = (*CODE_FONT_SIZES.start(), *CODE_FONT_SIZES.end());
    let smaller = change.clone();
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            Button::new(format!("{id}-smaller"))
                .ghost()
                .small()
                .icon(IconName::Minus)
                .tooltip(t().smaller_font)
                .disabled(size <= smallest)
                .on_click(move |_, window, cx| smaller(size - 1., window, cx)),
        )
        .child(
            div()
                .debug_selector(move || format!("{id}-size"))
                .flex()
                .items_center()
                .justify_center()
                .w(px(44.))
                .h(px(24.))
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.field)
                .child(format!("{size:.0}")),
        )
        .child(
            Button::new(format!("{id}-larger"))
                .ghost()
                .small()
                .icon(IconName::Plus)
                .tooltip(t().larger_font)
                .disabled(size >= largest)
                .on_click(move |_, window, cx| change(size + 1., window, cx)),
        )
}

/// A few lines of code drawn in `look`, its colors, font and size.
pub fn code_preview(look: Look, frame: &Theme) -> impl IntoElement {
    let theme = Theme::new(look);
    let font = gpui::font(theme.mono_font.clone());
    let spans = syntax::highlight_lines(Language::Rust, SAMPLE);
    let lines = SAMPLE.lines().enumerate().map(|(index, line)| {
        let expanded = expand_tabs(line);
        let runs = styled_runs(
            &expanded,
            spans.get(index).map(Vec::as_slice).unwrap_or(&[]),
            &[],
            &font,
            &theme,
            gpui::transparent_black(),
        );
        div()
            .flex()
            .items_center()
            .h(theme.code_line_height)
            .gap(px(14.))
            .whitespace_nowrap()
            .child(
                div()
                    .flex_none()
                    .w(px(16.))
                    .flex()
                    .justify_end()
                    .text_color(theme.line_number)
                    .child((index + 1).to_string()),
            )
            .child(StyledText::new(expanded.display).with_runs(runs))
    });
    div()
        .debug_selector(|| "code-preview".to_owned())
        .flex_none()
        .w_full()
        .overflow_hidden()
        .py(px(8.))
        .px(px(10.))
        .rounded(frame.radius)
        .border_1()
        .border_color(frame.border)
        .bg(theme.code_background)
        .font_family(theme.mono_font.clone())
        .text_size(theme.code_font_size)
        .children(lines)
}
