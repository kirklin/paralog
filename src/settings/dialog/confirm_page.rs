use gpui::{Context, IntoElement, div, prelude::*, px};
use ui::Radio;

use super::{SettingsDialog, group, hint, indented};
use crate::i18n::t;
use crate::settings::{AfterPatch, UpdateMethod};

impl SettingsDialog {
    /// The questions the app asks before or after some operations.
    pub(super) fn render_confirmation(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_project = self.project.is_some();
        let confirm = self.confirm;
        let patch_choice =
            |id: &'static str, label: &'static str, after: AfterPatch, cx: &mut Context<Self>| {
                Radio::new(id, confirm.after_patch == after)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(|this| this.confirm.after_patch = after, cx)
                    }))
            };
        let ask_before_update = self.update.is_none();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .when(has_project, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(self.toggle(
                            "settings-update-options",
                            t().show_update_options,
                            ask_before_update,
                            cx,
                            move |this| {
                                this.update = if ask_before_update {
                                    Some(UpdateMethod::Merge)
                                } else {
                                    None
                                };
                            },
                        ))
                        .child(div().pl(px(20.)).child(hint(t().project_only, cx))),
                )
            })
            .child(self.toggle(
                "settings-confirm-drop",
                t().confirm_drop_commits,
                confirm.drop_commits,
                cx,
                |this| this.confirm.drop_commits = !this.confirm.drop_commits,
            ))
            .child(
                group(t().after_patch_title, cx).child(
                    indented()
                        .child(patch_choice(
                            "settings-patch-ask",
                            t().ask_every_time,
                            AfterPatch::Ask,
                            cx,
                        ))
                        .child(patch_choice(
                            "settings-patch-nothing",
                            t().do_nothing,
                            AfterPatch::Nothing,
                            cx,
                        ))
                        .child(patch_choice(
                            "settings-patch-reveal",
                            t().reveal_in_finder,
                            AfterPatch::Reveal,
                            cx,
                        )),
                ),
            )
    }
}
