use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyContext, Render, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox};
use vcs::status::{LocalChange, StatusKind};

use super::model::FileKey;
use crate::file_icon::file_icon;
use crate::i18n::{fill, t};
use crate::project::Project;

/// Files listed by name before the rest are counted.
const LISTED: usize = 8;

/// Asks before rolling changes back, and whether new files should go too.
pub struct RollbackDialog {
    project: Entity<Project>,
    files: Vec<(usize, LocalChange)>,
    /// Whether the files go back to their staged versions in place of `HEAD`'s.
    unstaged: bool,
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
        unstaged: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            project,
            files,
            unstaged,
            delete_added: false,
            focus_handle: cx.focus_handle(),
        }
    }

    fn has_added(&self) -> bool {
        !self.unstaged
            && self
                .files
                .iter()
                .any(|(_, change)| matches!(change.kind, StatusKind::Added | StatusKind::Renamed))
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let files = std::mem::take(&mut self.files);
        let delete_added = self.delete_added;
        let unstaged = self.unstaged;
        // The lists the rollback takes files from, which it may leave empty.
        let changes = self.project.read(cx).changes().clone();
        let lists: Vec<u32> = {
            let lists = changes.read(cx).changelists();
            files
                .iter()
                .map(|(repo, change)| lists.list_of(&FileKey::new(*repo, change.path.clone())))
                .collect()
        };
        let id = self.project.update(cx, |project, cx| {
            project.run_operation(
                t().rollback,
                move |context| {
                    if unstaged {
                        let paths = files
                            .into_iter()
                            .map(|(repo, change)| (repo, change.path))
                            .collect();
                        super::actions::rollback_unstaged(context, paths)
                    } else {
                        super::actions::rollback(context, files, delete_added)
                    }
                },
                cx,
            )
        });
        changes.update(cx, |changes, _| changes.watch_for_emptied(id, lists));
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
                .child(file_icon(&change.path, px(14.), &theme))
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
                    .child(div().text_color(theme.text_secondary).child(fill(
                        if self.unstaged {
                            t().rollback_unstaged_detail
                        } else {
                            t().rollback_detail
                        },
                        &[("count", &count)],
                    )))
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
