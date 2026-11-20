use std::ops::RangeInclusive;

use gpui::{Hsla, Pixels, px, rgb};

use crate::theme::{Appearance, SyntaxColors, Theme};

/// The size code is drawn at until the user picks another.
pub const DEFAULT_CODE_FONT_SIZE: f32 = 13.;
/// The sizes code can be drawn at.
pub const CODE_FONT_SIZES: RangeInclusive<f32> = 10.0..=24.0;
/// The family code is drawn in.
pub const CODE_FONT: &str = "Kirk Mono";

/// How tall a line of code drawn at `size` is.
pub fn code_line_height(size: f32) -> Pixels {
    px((size * 1.54).round())
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// The main color: of checks, focus, links, highlights, selected text and the main buttons.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Accent {
    /// Ink buttons with blue highlights.
    #[default]
    Ink,
    Blue,
    Purple,
    Pink,
    Orange,
    Green,
    Teal,
    Graphite,
}

impl Accent {
    pub const ALL: [Accent; 8] = [
        Accent::Ink,
        Accent::Blue,
        Accent::Purple,
        Accent::Pink,
        Accent::Orange,
        Accent::Green,
        Accent::Teal,
        Accent::Graphite,
    ];

    /// The color the main buttons are filled with, which also marks what is chosen, except
    /// for `Ink`, whose highlights are blue.
    fn fill(self, appearance: Appearance) -> Option<Hsla> {
        let (light, dark) = match self {
            Accent::Ink => return None,
            Accent::Blue => (0x2a78d6, 0x3987e5),
            Accent::Purple => (0x7b57d1, 0xa38bf2),
            Accent::Pink => (0xc2407a, 0xe87ba4),
            Accent::Orange => (0xc2560f, 0xf08a3e),
            Accent::Green => (0x1e8e3c, 0x3fbf5e),
            Accent::Teal => (0x0e8a7c, 0x3bbda8),
            Accent::Graphite => (0x5e5e5b, 0xa3a3a0),
        };
        Some(hex(match appearance {
            Appearance::Light => light,
            Appearance::Dark => dark,
        }))
    }

    /// The color that stands for this choice in a picker.
    pub fn swatch(self, appearance: Appearance) -> Hsla {
        self.fill(appearance)
            .unwrap_or_else(|| Theme::for_appearance(appearance).primary)
    }
}

/// The colors source code is drawn in.
#[derive(Clone, Debug, PartialEq)]
pub struct CodePalette {
    pub background: Hsla,
    pub foreground: Hsla,
    pub line_number: Hsla,
    pub line_number_active: Hsla,
    pub syntax: SyntaxColors,
}

/// A set of colors for source code, each with a light and a dark palette.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum CodeTheme {
    #[default]
    Paralog,
    Github,
    One,
    Solarized,
    Gruvbox,
    Catppuccin,
}

/// A palette from its colors, as hex values: the background, the text, line numbers and the
/// current line number, then the colors of the kinds of code in [`SyntaxColors`] order.
fn palette(base: [u32; 4], syntax: [u32; 20]) -> CodePalette {
    let [
        comment,
        string,
        escape,
        regexp,
        number,
        constant,
        keyword,
        function,
        r#type,
        variable_builtin,
        parameter,
        property,
        namespace,
        operator,
        punctuation,
        tag,
        attribute,
        heading,
        emphasis,
        link,
    ] = syntax.map(hex);
    CodePalette {
        background: hex(base[0]),
        foreground: hex(base[1]),
        line_number: hex(base[2]),
        line_number_active: hex(base[3]),
        syntax: SyntaxColors {
            comment,
            string,
            escape,
            regexp,
            number,
            constant,
            keyword,
            function,
            r#type,
            variable_builtin,
            parameter,
            property,
            namespace,
            operator,
            punctuation,
            tag,
            attribute,
            heading,
            emphasis,
            link,
        },
    }
}

impl CodeTheme {
    pub const ALL: [CodeTheme; 6] = [
        CodeTheme::Paralog,
        CodeTheme::Github,
        CodeTheme::One,
        CodeTheme::Solarized,
        CodeTheme::Gruvbox,
        CodeTheme::Catppuccin,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CodeTheme::Paralog => "Paralog",
            CodeTheme::Github => "GitHub",
            CodeTheme::One => "One",
            CodeTheme::Solarized => "Solarized",
            CodeTheme::Gruvbox => "Gruvbox",
            CodeTheme::Catppuccin => "Catppuccin",
        }
    }

    pub fn palette(self, appearance: Appearance) -> CodePalette {
        use Appearance::{Dark, Light};
        match (self, appearance) {
            (CodeTheme::Paralog, Light) => palette(
                [0xffffff, 0x0b0b0b, 0x9a9892, 0x52514e],
                [
                    0x737373, 0x199f43, 0x16a994, 0x17a5af, 0x1ca1c7, 0xd5a910, 0xd32a61, 0x693acf,
                    0xa631be, 0xd5901c, 0x636363, 0xd47628, 0xd5901c, 0x08a0c8, 0x737373, 0xd5512f,
                    0x18a46c, 0xd5512f, 0xd5a910, 0x693acf,
                ],
            ),
            (CodeTheme::Paralog, Dark) => palette(
                [0x141413, 0xf0efec, 0x636360, 0xa3a3a0],
                [
                    0x7a7a78, 0x5ecc71, 0x68cdf2, 0x08c0ef, 0x68cdf2, 0xffd452, 0xff678d, 0x9d6afb,
                    0xd568ea, 0xffab16, 0xa3a3a3, 0xffa359, 0xffab16, 0x08c0ef, 0x8a8a88, 0xff855e,
                    0x60d199, 0xff855e, 0xffd452, 0x9d6afb,
                ],
            ),
            (CodeTheme::Github, Light) => palette(
                [0xffffff, 0x24292f, 0x8c959f, 0x24292f],
                [
                    0x6e7781, 0x0a3069, 0x116329, 0x116329, 0x0550ae, 0x0550ae, 0xcf222e, 0x8250df,
                    0x953800, 0x0550ae, 0x24292f, 0x0550ae, 0x24292f, 0xcf222e, 0x24292f, 0x116329,
                    0x0550ae, 0x0550ae, 0x24292f, 0x0a3069,
                ],
            ),
            (CodeTheme::Github, Dark) => palette(
                [0x0d1117, 0xc9d1d9, 0x6e7681, 0xc9d1d9],
                [
                    0x8b949e, 0xa5d6ff, 0x7ee787, 0x7ee787, 0x79c0ff, 0x79c0ff, 0xff7b72, 0xd2a8ff,
                    0xffa657, 0x79c0ff, 0xc9d1d9, 0x79c0ff, 0xc9d1d9, 0xff7b72, 0xc9d1d9, 0x7ee787,
                    0x79c0ff, 0x79c0ff, 0xc9d1d9, 0xa5d6ff,
                ],
            ),
            (CodeTheme::One, Light) => palette(
                [0xfafafa, 0x383a42, 0x9d9d9f, 0x383a42],
                [
                    0xa0a1a7, 0x50a14f, 0x0184bc, 0x0184bc, 0x986801, 0x986801, 0xa626a4, 0x4078f2,
                    0xc18401, 0xe45649, 0x383a42, 0xe45649, 0xc18401, 0x0184bc, 0x383a42, 0xe45649,
                    0x986801, 0xe45649, 0xa626a4, 0x4078f2,
                ],
            ),
            (CodeTheme::One, Dark) => palette(
                [0x282c34, 0xabb2bf, 0x636d83, 0xabb2bf],
                [
                    0x5c6370, 0x98c379, 0x56b6c2, 0x56b6c2, 0xd19a66, 0xd19a66, 0xc678dd, 0x61afef,
                    0xe5c07b, 0xe06c75, 0xabb2bf, 0xe06c75, 0xe5c07b, 0x56b6c2, 0xabb2bf, 0xe06c75,
                    0xd19a66, 0xe06c75, 0xc678dd, 0x61afef,
                ],
            ),
            (CodeTheme::Solarized, Light) => palette(
                [0xfdf6e3, 0x657b83, 0x93a1a1, 0x586e75],
                [
                    0x93a1a1, 0x2aa198, 0xdc322f, 0xdc322f, 0xd33682, 0xcb4b16, 0x859900, 0x268bd2,
                    0xb58900, 0xcb4b16, 0x657b83, 0x268bd2, 0xb58900, 0x859900, 0x657b83, 0x268bd2,
                    0xb58900, 0xcb4b16, 0x6c71c4, 0x6c71c4,
                ],
            ),
            (CodeTheme::Solarized, Dark) => palette(
                [0x002b36, 0x839496, 0x586e75, 0x93a1a1],
                [
                    0x586e75, 0x2aa198, 0xdc322f, 0xdc322f, 0xd33682, 0xcb4b16, 0x859900, 0x268bd2,
                    0xb58900, 0xcb4b16, 0x839496, 0x268bd2, 0xb58900, 0x859900, 0x839496, 0x268bd2,
                    0xb58900, 0xcb4b16, 0x6c71c4, 0x6c71c4,
                ],
            ),
            (CodeTheme::Gruvbox, Light) => palette(
                [0xfbf1c7, 0x3c3836, 0xa89984, 0x665c54],
                [
                    0x928374, 0x79740e, 0xaf3a03, 0x427b58, 0x8f3f71, 0x8f3f71, 0x9d0006, 0x79740e,
                    0xb57614, 0xaf3a03, 0x076678, 0x076678, 0x427b58, 0xaf3a03, 0x7c6f64, 0x427b58,
                    0xb57614, 0x79740e, 0x8f3f71, 0x076678,
                ],
            ),
            (CodeTheme::Gruvbox, Dark) => palette(
                [0x282828, 0xebdbb2, 0x7c6f64, 0xa89984],
                [
                    0x928374, 0xb8bb26, 0xfe8019, 0x8ec07c, 0xd3869b, 0xd3869b, 0xfb4934, 0xb8bb26,
                    0xfabd2f, 0xfe8019, 0x83a598, 0x83a598, 0x8ec07c, 0xfe8019, 0xa89984, 0x8ec07c,
                    0xfabd2f, 0xb8bb26, 0xd3869b, 0x83a598,
                ],
            ),
            (CodeTheme::Catppuccin, Light) => palette(
                [0xeff1f5, 0x4c4f69, 0x9ca0b0, 0x7287fd],
                [
                    0x7c7f93, 0x40a02b, 0xea76cb, 0xea76cb, 0xfe640b, 0xfe640b, 0x8839ef, 0x1e66f5,
                    0xdf8e1d, 0xd20f39, 0xe64553, 0x7287fd, 0x7287fd, 0x04a5e5, 0x7c7f93, 0x1e66f5,
                    0xdf8e1d, 0xd20f39, 0xe64553, 0xdc8a78,
                ],
            ),
            (CodeTheme::Catppuccin, Dark) => palette(
                [0x1e1e2e, 0xcdd6f4, 0x6c7086, 0xb4befe],
                [
                    0x9399b2, 0xa6e3a1, 0xf5c2e7, 0xf5c2e7, 0xfab387, 0xfab387, 0xcba6f7, 0x89b4fa,
                    0xf9e2af, 0xf38ba8, 0xeba0ac, 0xb4befe, 0xb4befe, 0x89dceb, 0x9399b2, 0x89b4fa,
                    0xf9e2af, 0xf38ba8, 0xeba0ac, 0xf5e0dc,
                ],
            ),
        }
    }
}

/// What a file is to Git, which the color of its name tells.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    /// In conflict after a merge.
    Conflicted,
    /// Not tracked by Git.
    Untracked,
    Ignored,
}

impl FileStatus {
    pub const ALL: [FileStatus; 7] = [
        FileStatus::Modified,
        FileStatus::Added,
        FileStatus::Deleted,
        FileStatus::Renamed,
        FileStatus::Conflicted,
        FileStatus::Untracked,
        FileStatus::Ignored,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

/// How the names of files of one status are drawn, when the user changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatusColor {
    /// In the color of plain text.
    Plain,
    /// In this color, as `0xRRGGBB`.
    Custom(u32),
}

/// The colors the user chose for file statuses in one appearance; the others keep the
/// palette's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusColors([Option<StatusColor>; 7]);

impl StatusColors {
    pub fn get(&self, status: FileStatus) -> Option<StatusColor> {
        self.0[status.index()]
    }

    pub fn set(&mut self, status: FileStatus, color: Option<StatusColor>) {
        self.0[status.index()] = color;
    }
}

/// Everything the user chose about how the app looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub appearance: Appearance,
    pub accent: Accent,
    pub code_theme: CodeTheme,
    pub code_font_size: f32,
    pub status_colors: StatusColors,
}

impl Look {
    /// The look of a new install in `appearance`.
    pub fn standard(appearance: Appearance) -> Self {
        Self {
            appearance,
            accent: Accent::default(),
            code_theme: CodeTheme::default(),
            code_font_size: DEFAULT_CODE_FONT_SIZE,
            status_colors: StatusColors::default(),
        }
    }
}

/// How light `color` looks, from 0 for black to 1 for white.
fn luminance(color: Hsla) -> f32 {
    let rgba = color.to_rgb();
    let linear = |channel: f32| {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgba.r) + 0.7152 * linear(rgba.g) + 0.0722 * linear(rgba.b)
}

/// The text color, white or ink, that reads best on `background`.
fn readable_on(background: Hsla) -> Hsla {
    let lightness = luminance(background);
    let on_white = 1.05 / (lightness + 0.05);
    let on_ink = (lightness + 0.05) / (luminance(hex(0x0b0b0b)) + 0.05);
    if on_white >= on_ink {
        hex(0xffffff)
    } else {
        hex(0x0b0b0b)
    }
}

fn with_lightness(color: Hsla, lightness: f32) -> Hsla {
    Hsla {
        l: lightness.clamp(0., 1.),
        ..color
    }
}

impl Theme {
    /// The palette of `look`.
    pub fn new(look: Look) -> Self {
        assert!(
            CODE_FONT_SIZES.contains(&look.code_font_size),
            "code is drawn at a size between 10 and 24, not {}",
            look.code_font_size
        );
        let mut theme = Theme::for_appearance(look.appearance);
        theme.look = look;
        if let Some(fill) = look.accent.fill(look.appearance) {
            let dark = look.appearance == Appearance::Dark;
            theme.accent = fill;
            theme.accent_hover = with_lightness(fill, fill.l + 0.06);
            theme.accent_text = if dark {
                with_lightness(fill, fill.l + (1. - fill.l) * 0.3)
            } else {
                with_lightness(fill, fill.l * 0.78)
            };
            theme.accent_soft = fill.alpha(if dark { 0.18 } else { 0.10 });
            theme.text_selection = fill.alpha(if dark { 0.30 } else { 0.22 });
            theme.primary = fill;
            theme.primary_hover = with_lightness(fill, fill.l + if dark { 0.06 } else { -0.06 });
            theme.on_primary = readable_on(fill);
        }
        let code = look.code_theme.palette(look.appearance);
        theme.code_background = code.background;
        theme.code_foreground = code.foreground;
        theme.line_number = code.line_number;
        theme.line_number_active = code.line_number_active;
        theme.syntax = code.syntax;
        theme.code_font_size = px(look.code_font_size);
        theme.code_line_height = code_line_height(look.code_font_size);
        for status in FileStatus::ALL {
            let Some(chosen) = look.status_colors.get(status) else {
                continue;
            };
            let color = match chosen {
                StatusColor::Plain => theme.text,
                StatusColor::Custom(rgb) => gpui::rgb(rgb).into(),
            };
            *theme.status_color_mut(status) = color;
        }
        theme
    }

    /// The color names of files of `status` are drawn in.
    pub fn status_color(&self, status: FileStatus) -> Hsla {
        match status {
            FileStatus::Modified => self.git_modified,
            FileStatus::Added => self.git_added,
            FileStatus::Deleted => self.git_deleted,
            FileStatus::Renamed => self.git_renamed,
            FileStatus::Conflicted => self.git_conflict,
            FileStatus::Untracked => self.git_untracked,
            FileStatus::Ignored => self.git_ignored,
        }
    }

    fn status_color_mut(&mut self, status: FileStatus) -> &mut Hsla {
        match status {
            FileStatus::Modified => &mut self.git_modified,
            FileStatus::Added => &mut self.git_added,
            FileStatus::Deleted => &mut self.git_deleted,
            FileStatus::Renamed => &mut self.git_renamed,
            FileStatus::Conflicted => &mut self.git_conflict,
            FileStatus::Untracked => &mut self.git_untracked,
            FileStatus::Ignored => &mut self.git_ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_main_color_keeps_button_text_readable() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for accent in Accent::ALL {
                let theme = Theme::new(Look {
                    accent,
                    ..Look::standard(appearance)
                });
                let (fill, text) = (luminance(theme.primary), luminance(theme.on_primary));
                let contrast = (fill.max(text) + 0.05) / (fill.min(text) + 0.05);
                assert!(
                    contrast >= 3.,
                    "{accent:?} in {appearance:?} reads at {contrast:.2}"
                );
            }
        }
    }

    #[test]
    fn the_standard_look_is_the_plain_palette() {
        let theme = Theme::new(Look::standard(Appearance::Light));
        let plain = Theme::light();
        assert_eq!(theme.primary, plain.primary);
        assert_eq!(theme.accent, plain.accent);
        assert_eq!(theme.syntax, plain.syntax);
        assert_eq!(theme.code_line_height, px(20.));
    }

    #[test]
    fn file_statuses_take_the_colors_chosen_for_them() {
        let mut status_colors = StatusColors::default();
        status_colors.set(FileStatus::Modified, Some(StatusColor::Custom(0x70aeff)));
        status_colors.set(FileStatus::Ignored, Some(StatusColor::Plain));
        let theme = Theme::new(Look {
            status_colors,
            ..Look::standard(Appearance::Light)
        });
        let plain = Theme::light();
        assert_eq!(theme.git_modified, hex(0x70aeff));
        assert_eq!(theme.status_color(FileStatus::Ignored), plain.text);
        assert_eq!(theme.git_added, plain.git_added, "the others stay");
    }

    #[test]
    fn code_themes_set_the_code_colors_and_size() {
        let theme = Theme::new(Look {
            code_theme: CodeTheme::Solarized,
            code_font_size: 16.,
            ..Look::standard(Appearance::Dark)
        });
        assert_eq!(theme.code_background, hex(0x002b36));
        assert_eq!(theme.syntax.keyword, hex(0x859900));
        assert_eq!(theme.code_font_size, px(16.));
        assert_eq!(theme.code_line_height, px(25.));
        assert_eq!(
            theme.panel,
            Theme::dark().panel,
            "the rest of the app stays"
        );
    }
}
