use std::ops::Range;

use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyContext, Pixels, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, Button, Icon, Theme};
use vcs::status::StatusKind;

use crate::changes::model::LocalChangesEvent;
use crate::file_icon::icon_for;
use crate::history::HistoryCommand;
use crate::i18n::t;
use crate::project::Project;

const ROW_HEIGHT: Pixels = px(28.);

/// What one side did to a conflicted file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSide {
    Modified,
    Added,
    Deleted,
}

fn side_label(side: FileSide) -> &'static str {
    match side {
        FileSide::Modified => t().side_modified,
        FileSide::Added => t().side_added,
        FileSide::Deleted => t().side_deleted,
    }
}

/// A file a merge stopped at, with what each side did to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictFile {
    pub path: String,
    pub ours: FileSide,
    pub theirs: FileSide,
}

impl ConflictFile {
    /// Whether the merge window can put the two sides together line by line.
    pub fn can_merge(&self) -> bool {
        self.ours != FileSide::Deleted && self.theirs != FileSide::Deleted
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictsEvent {
    Command(HistoryCommand),
}

/// The files of a repository still in conflict, to take one side of or to merge.
pub struct ConflictsDialog {
    project: Entity<Project>,
    repo: usize,
    files: Vec<ConflictFile>,
    selected: usize,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for ConflictsDialog {}
impl EventEmitter<ConflictsEvent> for ConflictsDialog {}

impl Focusable for ConflictsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The conflicted files of repository `repo`, with what each side did to them.
pub fn conflicted_files(project: &Project, repo: usize, cx: &App) -> Vec<ConflictFile> {
    let changes = project.changes().read(cx);
    let Some(status) = changes.statuses().get(repo) else {
        return Vec::new();
    };
    let gix = project.repos()[repo].repo.gix();
    status
        .changes
        .iter()
        .filter(|change| change.kind == StatusKind::Conflicted)
        .map(|change| {
            let stages = vcs::merge::stages(&gix, &change.path)
                .expect("the index of a repository in conflict can be read");
            let side = |id: Option<vcs::ObjectId>| match (stages.base, id) {
                (_, None) => FileSide::Deleted,
                (None, Some(_)) => FileSide::Added,
                (Some(_), Some(_)) => FileSide::Modified,
            };
            ConflictFile {
                path: change.path.clone(),
                ours: side(stages.ours),
                theirs: side(stages.theirs),
            }
        })
        .collect()
}

impl ConflictsDialog {
    pub fn new(project: Entity<Project>, repo: usize, cx: &mut Context<Self>) -> Self {
        let files = conflicted_files(project.read(cx), repo, cx);
        let changes = project.read(cx).changes().clone();
        let subscription = cx.subscribe(&changes, |this, _, event: &LocalChangesEvent, cx| {
            if *event == LocalChangesEvent::StatusChanged {
                this.refresh(cx);
            }
        });
        Self {
            project,
            repo,
            files,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    pub fn files(&self) -> &[ConflictFile] {
        &self.files
    }

    /// Reads the conflicted files again, closing once none is left.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.files = conflicted_files(self.project.read(cx), self.repo, cx);
        if self.files.is_empty() {
            cx.emit(DismissEvent);
            return;
        }
        self.selected = self.selected.min(self.files.len() - 1);
        cx.notify();
    }

    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.files.len() {
            self.selected = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Takes our (or their) side of the chosen file whole.
    pub fn accept(&mut self, ours: bool, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(self.selected) else {
            return;
        };
        cx.emit(ConflictsEvent::Command(HistoryCommand::AcceptSide {
            repo: self.repo,
            paths: vec![file.path.clone()],
            ours,
        }));
    }

    /// Opens the chosen file in the merge window.
    pub fn merge(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self
            .files
            .get(self.selected)
            .filter(|file| file.can_merge())
        else {
            return;
        };
        cx.emit(ConflictsEvent::Command(HistoryCommand::MergeFile {
            repo: self.repo,
            path: file.path.clone(),
        }));
        cx.emit(DismissEvent);
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        range
            .filter(|index| *index < self.files.len())
            .map(|index| self.render_row(index, &theme, cx))
            .collect()
    }

    fn render_row(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let file = &self.files[index];
        let selected = index == self.selected;
        let (folder, name) = match file.path.rsplit_once('/') {
            Some((folder, name)) => (folder.to_owned(), name.to_owned()),
            None => (String::new(), file.path.clone()),
        };
        let side = |side: FileSide| {
            div()
                .flex_none()
                .w(px(96.))
                .text_size(px(12.))
                .text_color(if side == FileSide::Deleted {
                    theme.danger_text
                } else {
                    theme.text_secondary
                })
                .child(side_label(side))
        };
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(6.))
            .child(
                div()
                    .id(("conflict-row", index))
                    .debug_selector(move || format!("conflict-row-{index}"))
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .child(
                        Icon::new(icon_for(&file.path))
                            .size(px(14.))
                            .text_color(theme.git_conflict),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_none().text_color(theme.git_conflict).child(name))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme.text_muted)
                                    .child(folder),
                            ),
                    )
                    .child(side(file.ours))
                    .child(side(file.theirs))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                        this.select(index, cx);
                        if event.click_count() >= 2 {
                            this.merge(cx);
                        }
                    })),
            )
            .into_any_element()
    }
}

impl Render for ConflictsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut dialog_context = KeyContext::default();
        dialog_context.add("Dialog");
        let mut list_context = KeyContext::default();
        list_context.add("List");
        let can_merge = self
            .files
            .get(self.selected)
            .is_some_and(ConflictFile::can_merge);
        let name = self.project.read(cx).repos()[self.repo]
            .repo
            .name()
            .to_owned();
        let header = |text: SharedString| {
            div()
                .flex_none()
                .w(px(96.))
                .text_size(px(12.))
                .text_color(theme.text_muted)
                .child(text)
        };
        ui::dialog_panel(t().resolve_conflicts, px(640.), cx)
            .key_context(dialog_context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.merge(cx)))
            .child(
                div()
                    .px(px(20.))
                    .pb(px(8.))
                    .text_color(theme.text_secondary)
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mx(px(20.))
                    .px(px(14.))
                    .pb(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(t().conflicts_file),
                    )
                    .child(header(t().conflicts_yours.into()))
                    .child(header(t().conflicts_theirs.into())),
            )
            .child(
                div()
                    .key_context(list_context)
                    .track_focus(&self.focus_handle)
                    .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                        let next = this.selected + 1;
                        this.select(next, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                        let previous = this.selected.saturating_sub(1);
                        this.select(previous, cx)
                    }))
                    .h(px(260.))
                    .mx(px(20.))
                    .py(px(4.))
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(6.))
                    .child(
                        uniform_list(
                            "conflict-rows",
                            self.files.len(),
                            cx.processor(Self::render_rows),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("conflicts-ours")
                            .label(t().accept_yours)
                            .disabled(self.files.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.accept(true, cx))),
                    )
                    .child(
                        Button::new("conflicts-theirs")
                            .label(t().accept_theirs)
                            .disabled(self.files.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.accept(false, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("conflicts-close")
                            .label(t().close)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("conflicts-merge")
                            .primary()
                            .label(t().merge_ellipsis)
                            .disabled(!can_merge)
                            .on_click(cx.listener(|this, _, _, cx| this.merge(cx))),
                    ),
            )
    }
}
