use gpui::{App, BoxShadow, Global, Hsla, Pixels, SharedString, WindowAppearance, point, px, rgb};

/// Which palette the user asked for. `System` follows the window appearance.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// The palette in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    pub fn from_window(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
        }
    }

    pub fn resolve(mode: ThemeMode, window: WindowAppearance) -> Self {
        match mode {
            ThemeMode::System => Self::from_window(window),
            ThemeMode::Light => Self::Light,
            ThemeMode::Dark => Self::Dark,
        }
    }
}

/// Colors for source code.
#[derive(Clone, Debug)]
pub struct SyntaxColors {
    pub comment: Hsla,
    pub string: Hsla,
    pub escape: Hsla,
    pub regexp: Hsla,
    pub number: Hsla,
    pub constant: Hsla,
    pub keyword: Hsla,
    pub function: Hsla,
    pub r#type: Hsla,
    pub variable_builtin: Hsla,
    pub parameter: Hsla,
    pub property: Hsla,
    pub namespace: Hsla,
    pub operator: Hsla,
    pub punctuation: Hsla,
    pub tag: Hsla,
    pub attribute: Hsla,
    pub heading: Hsla,
    pub emphasis: Hsla,
    pub link: Hsla,
}

/// A background and text color pair for a small label.
#[derive(Clone, Copy, Debug)]
pub struct LabelColors {
    pub background: Hsla,
    pub text: Hsla,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub appearance: Appearance,

    /// Behind everything, around the panels.
    pub page: Hsla,
    /// The panels holding the content.
    pub panel: Hsla,
    /// Menus, popovers and dialogs.
    pub popover: Hsla,
    pub field: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub overlay: Hsla,

    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub text_disabled: Hsla,

    pub hover: Hsla,
    pub selected: Hsla,
    pub control: Hsla,
    pub control_hover: Hsla,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub on_primary: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_text: Hsla,
    pub accent_soft: Hsla,
    pub text_selection: Hsla,
    pub brand: Hsla,
    pub brand_strong: Hsla,

    pub danger: Hsla,
    pub danger_text: Hsla,
    pub danger_soft: Hsla,
    pub success: Hsla,
    pub success_text: Hsla,
    pub success_soft: Hsla,
    pub warning: Hsla,
    pub warning_text: Hsla,
    pub warning_soft: Hsla,

    pub git_added: Hsla,
    pub git_modified: Hsla,
    pub git_deleted: Hsla,
    pub git_renamed: Hsla,
    pub git_conflict: Hsla,
    pub git_untracked: Hsla,
    pub git_ignored: Hsla,

    pub code_background: Hsla,
    pub line_number: Hsla,
    pub line_number_active: Hsla,
    pub diff_added: Hsla,
    pub diff_removed: Hsla,
    pub diff_added_word: Hsla,
    pub diff_removed_word: Hsla,
    pub diff_added_marker: Hsla,
    pub diff_removed_marker: Hsla,
    pub diff_modified_marker: Hsla,
    pub syntax: SyntaxColors,

    pub lanes: [Hsla; 8],
    pub label_head: LabelColors,
    pub label_branch: LabelColors,
    pub label_remote: LabelColors,
    pub label_tag: LabelColors,

    pub font: SharedString,
    pub mono_font: SharedString,
    pub radius: Pixels,
    pub radius_large: Pixels,
}

impl Global for Theme {}

/// The blue at the middle of the app's mark, which also marks what is current.
const BRAND: u32 = 0x187ffd;

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

fn hex_alpha(value: u32, alpha: f32) -> Hsla {
    hex(value).alpha(alpha)
}

impl Theme {
    pub fn light() -> Self {
        let ink = 0x0b0b0b;
        Self {
            appearance: Appearance::Light,
            page: hex(0xf9f9f7),
            panel: hex(0xffffff),
            popover: hex(0xffffff),
            field: hex(0xffffff),
            border: hex_alpha(ink, 0.10),
            border_strong: hex_alpha(ink, 0.20),
            overlay: hex_alpha(0x000000, 0.28),

            text: hex(ink),
            text_secondary: hex(0x52514e),
            text_muted: hex(0x898781),
            text_disabled: hex_alpha(ink, 0.35),

            hover: hex_alpha(ink, 0.05),
            selected: hex_alpha(ink, 0.10),
            control: hex_alpha(ink, 0.10),
            control_hover: hex_alpha(ink, 0.20),
            primary: hex(ink),
            primary_hover: hex(0x2c2c2a),
            on_primary: hex(0xffffff),
            accent: hex(0x2a78d6),
            accent_hover: hex(0x3987e5),
            accent_text: hex(0x184f95),
            accent_soft: hex_alpha(0x2a78d6, 0.10),
            text_selection: hex_alpha(0x2a78d6, 0.22),
            brand: hex(BRAND),
            brand_strong: hex(0x1f5cf6),

            danger: hex(0xd03b3b),
            danger_text: hex(0x8e2626),
            danger_soft: hex(0xfad6d6),
            success: hex(0x009300),
            success_text: hex(0x006300),
            success_soft: hex(0xcaeac7),
            warning: hex(0xfab219),
            warning_text: hex(0x734500),
            warning_soft: hex(0xf9dca4),

            git_added: hex(0x1e9e3c),
            git_modified: hex(0x2a78d6),
            git_deleted: hex(0xcd2054),
            git_renamed: hex(0x8e6bd9),
            git_conflict: hex(0xc5621b),
            git_untracked: hex(0xb4562f),
            git_ignored: hex(0x898781),

            code_background: hex(0xffffff),
            line_number: hex(0x9a9892),
            line_number_active: hex(0x52514e),
            diff_added: hex_alpha(0x18a46c, 0.13),
            diff_removed: hex_alpha(0xd52c36, 0.11),
            diff_added_word: hex_alpha(0x18a46c, 0.30),
            diff_removed_word: hex_alpha(0xd52c36, 0.26),
            diff_added_marker: hex(0x18a46c),
            diff_removed_marker: hex(0xd52c36),
            diff_modified_marker: hex(0x2a78d6),
            syntax: SyntaxColors {
                comment: hex(0x737373),
                string: hex(0x199f43),
                escape: hex(0x16a994),
                regexp: hex(0x17a5af),
                number: hex(0x1ca1c7),
                constant: hex(0xd5a910),
                keyword: hex(0xd32a61),
                function: hex(0x693acf),
                r#type: hex(0xa631be),
                variable_builtin: hex(0xd5901c),
                parameter: hex(0x636363),
                property: hex(0xd47628),
                namespace: hex(0xd5901c),
                operator: hex(0x08a0c8),
                punctuation: hex(0x737373),
                tag: hex(0xd5512f),
                attribute: hex(0x18a46c),
                heading: hex(0xd5512f),
                emphasis: hex(0xd5a910),
                link: hex(0x693acf),
            },

            lanes: [
                hex(BRAND),
                hex(0x1e9e3c),
                hex(0xd64545),
                hex(0x8e6bd9),
                hex(0xc99000),
                hex(0x0e9a8a),
                hex(0xc2407a),
                hex(0x5e7f9a),
            ],
            label_head: LabelColors {
                background: hex_alpha(BRAND, 0.14),
                text: hex(0x0f56c2),
            },
            label_branch: LabelColors {
                background: hex_alpha(0xc99000, 0.16),
                text: hex(0x7a5600),
            },
            label_remote: LabelColors {
                background: hex_alpha(0x8e6bd9, 0.14),
                text: hex(0x5b3fb0),
            },
            label_tag: LabelColors {
                background: hex_alpha(0x1e9e3c, 0.14),
                text: hex(0x14702a),
            },

            font: ".SystemUIFont".into(),
            mono_font: "Kirk Mono".into(),
            radius: px(6.),
            radius_large: px(12.),
        }
    }

    pub fn dark() -> Self {
        Self {
            appearance: Appearance::Dark,
            page: hex(0x0b0b0b),
            panel: hex(0x1a1a19),
            popover: hex(0x20201f),
            field: hex_alpha(0xffffff, 0.05),
            border: hex_alpha(0xffffff, 0.10),
            border_strong: hex_alpha(0xffffff, 0.20),
            overlay: hex_alpha(0x000000, 0.5),

            text: hex(0xf0efec),
            text_secondary: hex(0xc3c2b7),
            text_muted: hex(0x898781),
            text_disabled: hex_alpha(0xffffff, 0.35),

            hover: hex_alpha(0xffffff, 0.075),
            selected: hex_alpha(0xffffff, 0.15),
            control: hex_alpha(0xffffff, 0.10),
            control_hover: hex_alpha(0xffffff, 0.20),
            primary: hex(0xffffff),
            primary_hover: hex(0xe1e0d9),
            on_primary: hex(0x0b0b0b),
            accent: hex(0x2a78d6),
            accent_hover: hex(0x3987e5),
            accent_text: hex(0x6da7ec),
            accent_soft: hex_alpha(0x2a78d6, 0.18),
            text_selection: hex_alpha(0x69b1ff, 0.30),
            brand: hex(BRAND),
            brand_strong: hex(0x1f5cf6),

            danger: hex(0xd03b3b),
            danger_text: hex(0xec7e7e),
            danger_soft: hex(0x3c0e0e),
            success: hex(0x009300),
            success_text: hex(0x55bf50),
            success_soft: hex(0x11260f),
            warning: hex(0xfab219),
            warning_text: hex(0xdb9300),
            warning_soft: hex(0x311a00),

            git_added: hex(0x32d74b),
            git_modified: hex(0x6da7ec),
            git_deleted: hex(0xff6b7f),
            git_renamed: hex(0xb796ff),
            git_conflict: hex(0xfa832e),
            git_untracked: hex(0xe0875a),
            git_ignored: hex(0x898781),

            code_background: hex(0x141413),
            line_number: hex(0x636360),
            line_number_active: hex(0xa3a3a0),
            diff_added: hex_alpha(0x07c480, 0.11),
            diff_removed: hex_alpha(0xff2e3f, 0.11),
            diff_added_word: hex_alpha(0x07c480, 0.28),
            diff_removed_word: hex_alpha(0xff2e3f, 0.28),
            diff_added_marker: hex(0x07c480),
            diff_removed_marker: hex(0xff2e3f),
            diff_modified_marker: hex(0x009fff),
            syntax: SyntaxColors {
                comment: hex(0x7a7a78),
                string: hex(0x5ecc71),
                escape: hex(0x68cdf2),
                regexp: hex(0x08c0ef),
                number: hex(0x68cdf2),
                constant: hex(0xffd452),
                keyword: hex(0xff678d),
                function: hex(0x9d6afb),
                r#type: hex(0xd568ea),
                variable_builtin: hex(0xffab16),
                parameter: hex(0xa3a3a3),
                property: hex(0xffa359),
                namespace: hex(0xffab16),
                operator: hex(0x08c0ef),
                punctuation: hex(0x8a8a88),
                tag: hex(0xff855e),
                attribute: hex(0x60d199),
                heading: hex(0xff855e),
                emphasis: hex(0xffd452),
                link: hex(0x9d6afb),
            },

            lanes: [
                hex(BRAND),
                hex(0x55bf50),
                hex(0xf07070),
                hex(0xa096eb),
                hex(0xdb9300),
                hex(0x3bbd8c),
                hex(0xe87ba4),
                hex(0x8fa8bd),
            ],
            label_head: LabelColors {
                background: hex_alpha(BRAND, 0.24),
                text: hex(0x8dbdff),
            },
            label_branch: LabelColors {
                background: hex_alpha(0xdb9300, 0.20),
                text: hex(0xf2c25c),
            },
            label_remote: LabelColors {
                background: hex_alpha(0xa096eb, 0.20),
                text: hex(0xc4bcf5),
            },
            label_tag: LabelColors {
                background: hex_alpha(0x55bf50, 0.18),
                text: hex(0x8fdc8b),
            },

            font: ".SystemUIFont".into(),
            mono_font: "Kirk Mono".into(),
            radius: px(6.),
            radius_large: px(12.),
        }
    }

    pub fn for_appearance(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Light => Self::light(),
            Appearance::Dark => Self::dark(),
        }
    }

    pub fn is_dark(&self) -> bool {
        self.appearance == Appearance::Dark
    }

    /// Shadow under menus, popovers and dialogs.
    pub fn popover_shadow(&self) -> Vec<BoxShadow> {
        let strength = if self.is_dark() { 0.32 } else { 0.12 };
        vec![
            BoxShadow {
                color: gpui::black().alpha(strength),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: gpui::black().alpha(strength * 0.66),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }

    /// Color of graph lane `index`.
    pub fn lane(&self, index: u16) -> Hsla {
        self.lanes[index as usize % self.lanes.len()]
    }
}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}
