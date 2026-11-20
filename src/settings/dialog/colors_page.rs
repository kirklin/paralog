use gpui::{Context, IntoElement, Rgba, Window, div, prelude::*, px};
use ui::{ActiveTheme, Appearance, Button, CheckState, Checkbox, FileStatus, StatusColor, Theme};

use super::SettingsDialog;
use crate::i18n::t;

/// The name of `status` on the page.
pub fn status_name(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Modified => t().status_modified,
        FileStatus::Added => t().status_added,
        FileStatus::Deleted => t().status_deleted,
        FileStatus::Renamed => t().status_renamed,
        FileStatus::Conflicted => t().status_conflicted,
        FileStatus::Untracked => t().status_untracked,
        FileStatus::Ignored => t().status_ignored,
    }
}

fn status_id(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Modified => "modified",
        FileStatus::Added => "added",
        FileStatus::Deleted => "deleted",
        FileStatus::Renamed => "renamed",
        FileStatus::Conflicted => "conflicted",
        FileStatus::Untracked => "untracked",
        FileStatus::Ignored => "ignored",
    }
}

/// `color` as the `0xRRGGBB` the settings keep.
fn packed(color: Rgba) -> u32 {
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    (channel(color.r) << 16) | (channel(color.g) << 8) | channel(color.b)
}

impl SettingsDialog {
    /// The appearance whose colors the page changes: the one the dialog's theme makes.
    fn color_appearance(&self, window: &Window) -> Appearance {
        Appearance::resolve(self.theme, window.appearance())
    }

    /// The palette's own color of `status`, before the user changed it.
    fn default_status_color(&self, status: FileStatus, window: &Window) -> Rgba {
        let look = ui::Look {
            status_colors: ui::StatusColors::default(),
            ..self.look(window)
        };
        Theme::new(look).status_color(status).to_rgb()
    }

    /// Chooses the status whose color the page shows.
    pub fn choose_status(
        &mut self,
        status: FileStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.color_status = status;
        let color = Theme::new(self.look(window)).status_color(status).to_rgb();
        self.color_picker
            .update(cx, |picker, cx| picker.set_rgba(color, cx));
        cx.notify();
    }

    /// Draws the chosen status in `color`.
    pub(super) fn set_status_color(
        &mut self,
        color: Rgba,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let appearance = self.color_appearance(window);
        let status = self.color_status;
        let chosen = if packed(color) == packed(self.default_status_color(status, window)) {
            None
        } else {
            Some(StatusColor::Custom(packed(color)))
        };
        let colors = self.file_colors.chosen_mut(appearance);
        match chosen {
            Some(chosen) => {
                colors.insert(status, chosen);
            }
            None => {
                colors.remove(&status);
            }
        }
        cx.notify();
    }

    /// Draws the chosen status in its own color, or in that of plain text.
    pub fn set_status_colored(
        &mut self,
        colored: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let appearance = self.color_appearance(window);
        let status = self.color_status;
        if colored {
            self.file_colors.chosen_mut(appearance).remove(&status);
        } else {
            self.file_colors
                .chosen_mut(appearance)
                .insert(status, StatusColor::Plain);
        }
        self.choose_status(status, window, cx);
    }

    /// Takes the chosen status back to the palette's color.
    pub fn restore_status_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let appearance = self.color_appearance(window);
        let status = self.color_status;
        self.file_colors.chosen_mut(appearance).remove(&status);
        self.choose_status(status, window, cx);
    }

    pub(super) fn render_colors(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let appearance = self.color_appearance(window);
        let shown = Theme::new(self.look(window));
        let chosen = self.file_colors.chosen(appearance).clone();
        let status = self.color_status;
        let colored = chosen.get(&status) != Some(&StatusColor::Plain);
        let list =
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(200.))
                .p(px(4.))
                .gap(px(2.))
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .children(FileStatus::ALL.into_iter().map(|each| {
                    let selected = each == status;
                    let customized = chosen.contains_key(&each);
                    div()
                        .id(("settings-status", each as usize))
                        .debug_selector(move || format!("settings-status-{}", status_id(each)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(26.))
                        .px(px(8.))
                        .rounded(theme.radius)
                        .cursor_pointer()
                        .when(selected, |this| this.bg(theme.selected))
                        .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                        .child(
                            div()
                                .w(px(10.))
                                .text_color(theme.text_muted)
                                .child(if customized { "*" } else { "" }),
                        )
                        .child(
                            div()
                                .text_color(shown.status_color(each))
                                .child(status_name(each)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_status(each, window, cx)
                        }))
                }));
        let editor =
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    Checkbox::new("settings-status-colored", CheckState::from_bool(colored))
                        .label(t().status_colored)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_status_colored(!colored, window, cx)
                        })),
                )
                .child(
                    div()
                        .when(!colored, |this| this.opacity(0.45))
                        .child(self.color_picker.clone()),
                )
                .child(
                    div().child(
                        Button::new("settings-status-restore")
                            .label(t().restore_default)
                            .disabled(!chosen.contains_key(&status))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.restore_status_color(window, cx)
                            })),
                    ),
                );
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().flex().gap(px(18.)).child(list).child(editor))
            .child(super::hint(t().customized_note, cx))
            .child(super::hint(
                match appearance {
                    Appearance::Light => t().colors_for_light,
                    Appearance::Dark => t().colors_for_dark,
                },
                cx,
            ))
    }
}
