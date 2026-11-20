use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyContext, Render, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox, Icon};
use vcs::status::{LocalChange, StatusKind};

use crate::file_icon::icon_for;
use crate::i18n::{fill, t};
use crate::project::Project;

/// Files listed by name before the rest are counted.
const LISTED: usize = 8;

/// Asks before rolling changes back, and whether new files should go too.
pub struct RollbackDialog {
    project: Entity<Project>,
    files: Vec<(usize, LocalChange)>,
    delete_added: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for RollbackDialog {}

impl Focusable for RollbackDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RollbackDialog {
    pub fn new(
        project: Entity<Project>,
        files: Vec<(usize, LocalChange)>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            project,
            files,
            delete_added: false,
            focus_handle: cx.focus_handle(),
        }
    }

    fn has_added(&self) -> bool {
        self.files
            .iter()
            .any(|(_, change)| matches!(change.kind, StatusKind::Added | StatusKind::Renamed))
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let files = std::mem::take(&mut self.files);
        let delete_added = self.delete_added;
        self.project.update(cx, |project, cx| {
            project.run_operation(
                t().rollback,
                move |context| super::actions::rollback(context, files, delete_added),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }
}

impl Render for RollbackDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let count = self.files.len();
        let listed = self.files.iter().take(LISTED).map(|(_, change)| {
            let color = match change.kind {
                StatusKind::Added => theme.git_added,
                StatusKind::Modified => theme.git_modified,
                StatusKind::Deleted => theme.git_deleted,
                StatusKind::Renamed => theme.git_renamed,
                StatusKind::Conflicted => theme.git_conflict,
            };
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(22.))
                .child(
                    Icon::new(icon_for(&change.path))
                        .size(px(14.))
                        .text_color(color),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(color)
                        .child(change.path.clone()),
                )
        });
        ui::dialog_panel(t().rollback_title, px(460.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(fill(t().rollback_detail, &[("count", &count)])),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(theme.hover)
                            .children(listed)
                            .when(count > LISTED, |this| {
                                this.child(
                                    div()
                                        .h(px(22.))
                                        .text_color(theme.text_muted)
                                        .child(format!("… +{}", count - LISTED)),
                                )
                            }),
                    )
                    .when(self.has_added(), |this| {
                        this.child(
                            Checkbox::new("delete-added", CheckState::from_bool(self.delete_added))
                                .label(t().delete_added_files)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.delete_added = !this.delete_added;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("rollback-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("rollback-confirm")
                            .danger()
                            .label(t().rollback)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}
