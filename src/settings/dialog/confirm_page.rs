use gpui::{Context, IntoElement, div, prelude::*, px};
use ui::Radio;

use super::{SettingsDialog, group, hint, indented};
use crate::i18n::t;
use crate::settings::{AfterPatch, EmptyChangelist, UpdateMethod};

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

    /// How the app sorts changes into changelists by itself.
    pub(super) fn render_changelists(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_project = self.project.is_some();
        let chosen = self.empty_changelist;
        let empty_choice = |id: &'static str,
                            label: &'static str,
                            choice: EmptyChangelist,
                            cx: &mut Context<Self>| {
            Radio::new(id, chosen == choice)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|this| this.empty_changelist = choice, cx)
                }))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(self.toggle(
                        "settings-auto-changelists",
                        t().create_changelists_automatically,
                        self.changelists.create_automatically,
                        cx,
                        |this| {
                            this.changelists.create_automatically =
                                !this.changelists.create_automatically
                        },
                    ))
                    .child(
                        div()
                            .pl(px(20.))
                            .child(hint(t().create_changelists_hint, cx)),
                    ),
            )
            .when(has_project, |this| {
                this.child(
                    group(t().empty_changelist_title, cx)
                        .child(
                            indented()
                                .child(empty_choice(
                                    "settings-empty-ask",
                                    t().ask_every_time,
                                    EmptyChangelist::Ask,
                                    cx,
                                ))
                                .child(empty_choice(
                                    "settings-empty-keep",
                                    t().keep_it,
                                    EmptyChangelist::Keep,
                                    cx,
                                ))
                                .child(empty_choice(
                                    "settings-empty-remove",
                                    t().remove_silently,
                                    EmptyChangelist::Remove,
                                    cx,
                                )),
                        )
                        .child(hint(t().project_only, cx)),
                )
            })
    }
}
