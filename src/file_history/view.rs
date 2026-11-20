use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Local};
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, IntoElement, KeyContext, MouseButton, MouseDownEvent,
    Pixels, Point, Render, SharedString, Subscription, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, Button, Icon, IconName, Menu, Popup, Theme};
use vcs::ObjectId;
use vcs::changes::ChangeKind;
use vcs::file_history::Revision;
use vcs::history::CommitStore;

use super::FileCommand;
use crate::commands::Command;
use crate::diff::view::DiffViewEvent;
use crate::diff::{DiffRequest, DiffView, Source};
use crate::format::{relative_time, short_hash};
use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};

const ROW_HEIGHT: Pixels = px(26.);
const AUTHOR_WIDTH: Pixels = px(130.);
const DATE_WIDTH: Pixels = px(150.);
const HASH_WIDTH: Pixels = px(80.);
const MIN_LIST_HEIGHT: Pixels = px(96.);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileHistoryEvent {
    /// Compare request `index` of `requests` in a tab of its own.
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    Command(Command),
    /// Something the user asked of the view failed.
    Failed {
        title: SharedString,
        error: String,
    },
}

/// A commit that changed the file, as the list shows it.
#[derive(Clone, Debug)]
pub struct HistoryRow {
    pub revision: Revision,
    pub subject: SharedString,
    pub author: SharedString,
    pub time: i64,
}

enum State {
    Loading,
    Failed(String),
    Ready(Vec<HistoryRow>),
}

/// The commits of the current branch that changed one file, newest first, following the file
/// across renames, with the change of the selected one below.
pub struct FileHistoryView {
    project: Entity<Project>,
    repo: usize,
    path: String,
    state: State,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    preview: Option<(Entity<DiffView>, Subscription)>,
    list_height: Pixels,
    resize_from: Pixels,
    now: DateTime<Local>,
    cancel: Arc<AtomicBool>,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<FileHistoryEvent> for FileHistoryView {}

impl Focusable for FileHistoryView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FileHistoryView {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        path: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
            if let ProjectEvent::HistoryChanged = event {
                this.load(cx);
            }
        })];
        let loading = project.read(cx).loading().is_some();
        let mut view = Self {
            project,
            repo,
            path,
            state: State::Loading,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            preview: None,
            list_height: px(260.),
            resize_from: px(260.),
            now: Local::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            popup: None,
            focus_handle: cx.focus_handle(),
            _load: None,
            _subscriptions: subscriptions,
        };
        if !loading {
            view.load(cx);
        }
        view
    }

    pub fn repo(&self) -> usize {
        self.repo
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, State::Loading)
    }

    pub fn error(&self) -> Option<&str> {
        match &self.state {
            State::Failed(error) => Some(error),
            State::Loading | State::Ready(_) => None,
        }
    }

    /// The commits listed, newest first.
    pub fn rows(&self) -> &[HistoryRow] {
        match &self.state {
            State::Ready(rows) => rows,
            State::Loading | State::Failed(_) => &[],
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The comparison below the list, for the selected commit.
    pub fn preview(&self) -> Option<&Entity<DiffView>> {
        self.preview.as_ref().map(|(view, _)| view)
    }

    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref()?.view::<Menu>()
    }

    /// Reads the file's history again from the history the project holds now.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let state = self.project.read(cx).repos()[self.repo].clone();
        let path = self.path.clone();
        let found = cx.background_spawn(async move {
            let Some(head) = state.refs.head.target() else {
                return Ok(Some(Vec::new()));
            };
            let revisions =
                vcs::file_history::file_history(&state.repo, &state.store, head, &path, &cancel)?;
            anyhow::Ok(revisions.map(|revisions| rows(revisions, &state.store)))
        });
        self._load = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                match found {
                    Ok(Some(rows)) => {
                        let kept = this
                            .selected
                            .and_then(|selected| this.rows().get(selected))
                            .map(|row| row.revision.commit);
                        this.selected = kept
                            .and_then(|commit| {
                                rows.iter().position(|row| row.revision.commit == commit)
                            })
                            .or((!rows.is_empty()).then_some(0));
                        this.now = Local::now();
                        this.state = State::Ready(rows);
                        this.show_preview(cx);
                    }
                    Ok(None) => {}
                    Err(error) => this.state = State::Failed(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let count = self.rows().len();
        if count == 0 {
            return;
        }
        let row = row.min(count - 1);
        self.selected = Some(row);
        self.scroll
            .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
        self.show_preview(cx);
        cx.notify();
    }

    /// What comparing the file before and after each listed commit shows.
    pub fn requests(&self) -> Vec<DiffRequest> {
        self.rows()
            .iter()
            .map(|row| request(self.repo, &row.revision))
            .collect()
    }

    /// Shows the change of the selected commit below the list.
    fn show_preview(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.selected.and_then(|selected| self.rows().get(selected)) else {
            self.preview = None;
            return;
        };
        let wanted = request(self.repo, &row.revision);
        if let Some((view, _)) = &self.preview
            && view.read(cx).request() == Some(&wanted)
        {
            return;
        }
        let view = crate::diff::view::open(&self.project, vec![wanted], 0, cx);
        let subscription = cx.subscribe(&view, |_, _, event: &DiffViewEvent, cx| {
            if let DiffViewEvent::Failed { title, error } = event {
                cx.emit(FileHistoryEvent::Failed {
                    title: title.clone(),
                    error: error.clone(),
                });
            }
        });
        self.preview = Some((view, subscription));
    }

    /// Compares the selected commit's change in a tab of its own.
    pub fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(selected) = self.selected {
            cx.emit(FileHistoryEvent::OpenDiff {
                requests: self.requests(),
                index: selected,
            });
        }
    }

    /// Opens the menu of commit `row`: compare it, blame or restore its version, find it in
    /// the log or copy its hash.
    pub fn open_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(row, cx);
        let Some(chosen) = self.rows().get(row).cloned() else {
            return;
        };
        let revision = chosen.revision;
        let view = cx.entity().downgrade();
        let repo = self.repo;
        let current = self.path.clone();
        let deleted = revision.new.is_none();
        let menu = Menu::build(window, cx, |menu| {
            let show = view.clone();
            let local = view.clone();
            let annotate = view.clone();
            let restore = view.clone();
            let in_log = view.clone();
            let compared = DiffRequest {
                repo,
                path: current.clone(),
                old_path: revision.path.clone(),
                old: revision.new.map_or(Source::Empty, Source::Blob),
                new: Source::Worktree,
                old_label: short_hash(&revision.commit, 8).into(),
                new_label: t().local.into(),
            };
            let annotated = FileCommand::Annotate {
                repo,
                path: revision.path.clone(),
                revision: Some(revision.commit),
                line: None,
            };
            let restored = FileCommand::Restore {
                repo,
                commit: revision.commit,
                path_then: revision.path.clone(),
                path: current.clone(),
            };
            let commit = revision.commit;
            menu.entry_with(
                t().show_diff,
                Some(IconName::FileDiff),
                Some("↩"),
                false,
                move |_, cx| {
                    show.update(cx, |this, cx| this.open_selected(cx)).ok();
                },
            )
            .entry_with(t().compare_with_local, None, None, deleted, move |_, cx| {
                let compared = compared.clone();
                local
                    .update(cx, |_, cx| {
                        cx.emit(FileHistoryEvent::OpenDiff {
                            requests: vec![compared],
                            index: 0,
                        })
                    })
                    .ok();
            })
            .entry_with(t().annotate_revision, None, None, deleted, move |_, cx| {
                let command = annotated.clone();
                annotate
                    .update(cx, |_, cx| {
                        cx.emit(FileHistoryEvent::Command(command.into()))
                    })
                    .ok();
            })
            .entry_with(t().restore_revision, None, None, deleted, move |_, cx| {
                let command = restored.clone();
                restore
                    .update(cx, |_, cx| {
                        cx.emit(FileHistoryEvent::Command(command.into()))
                    })
                    .ok();
            })
            .separator()
            .entry(t().show_in_log, move |_, cx| {
                in_log
                    .update(cx, |_, cx| {
                        cx.emit(FileHistoryEvent::Command(
                            FileCommand::ShowInLog { repo, commit }.into(),
                        ))
                    })
                    .ok();
            })
            .entry_with(
                t().copy_hash,
                Some(IconName::Copy),
                None,
                false,
                move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(commit.to_string()));
                },
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut FileHistoryView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        range
            .filter(|row| *row < self.rows().len())
            .map(|row| self.render_row(row, &theme, cx))
            .collect()
    }

    fn render_row(&self, row: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let item = &self.rows()[row];
        let selected = self.selected == Some(row);
        let badge = match item.revision.kind {
            ChangeKind::Added => Some((t().side_added, theme.git_added, None)),
            ChangeKind::Deleted => Some((t().side_deleted, theme.git_deleted, None)),
            ChangeKind::Renamed | ChangeKind::Copied => Some((
                t().renamed_badge,
                theme.git_renamed,
                item.revision.old_path.clone(),
            )),
            ChangeKind::Modified => None,
        };
        div()
            .h(ROW_HEIGHT)
            .w_full()
            .px(px(6.))
            .child(
                div()
                    .id(("history-row", row))
                    .debug_selector(move || format!("history-row-{row}"))
                    .size_full()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .rounded(theme.radius)
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .pr(px(12.))
                            .child(div().min_w_0().truncate().child(item.subject.clone()))
                            .children(badge.map(|(label, color, from)| {
                                let tag = div()
                                    .id(("history-badge", row))
                                    .flex_none()
                                    .px(px(5.))
                                    .rounded(px(4.))
                                    .text_size(px(11.))
                                    .text_color(color)
                                    .bg(color.opacity(0.14))
                                    .child(label);
                                match from {
                                    Some(from) => tag
                                        .tooltip(ui::Tooltip::text(fill(
                                            t().renamed_from,
                                            &[("path", &from)],
                                        )))
                                        .into_any_element(),
                                    None => tag.into_any_element(),
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(AUTHOR_WIDTH)
                            .pr(px(12.))
                            .truncate()
                            .text_color(theme.text_secondary)
                            .child(item.author.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(DATE_WIDTH)
                            .pr(px(12.))
                            .truncate()
                            .text_color(theme.text_muted)
                            .child(relative_time(item.time, self.now)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(HASH_WIDTH)
                            .font_family(theme.mono_font.clone())
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(short_hash(&item.revision.commit, 8)),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(row, cx);
                        if event.click_count() == 2 {
                            this.open_selected(cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.open_menu(row, event.position, window, cx)
                        }),
                    ),
            )
            .into_any_element()
    }
}

/// What comparing the file before and after `revision` shows.
fn request(repo: usize, revision: &Revision) -> DiffRequest {
    let source = |blob: Option<ObjectId>| blob.map_or(Source::Empty, Source::Blob);
    DiffRequest {
        repo,
        path: revision.path.clone(),
        old_path: revision
            .old_path
            .clone()
            .unwrap_or_else(|| revision.path.clone()),
        old: source(revision.old),
        new: source(revision.new),
        old_label: revision
            .parent
            .map(|parent| short_hash(&parent, 8))
            .unwrap_or_default()
            .into(),
        new_label: short_hash(&revision.commit, 8).into(),
    }
}

/// The rows of `revisions`, with what the history holds about their commits.
fn rows(revisions: Vec<Revision>, store: &CommitStore) -> Vec<HistoryRow> {
    revisions
        .into_iter()
        .map(|revision| {
            let index = store
                .index_of(&revision.commit)
                .expect("the history holds every commit it walked");
            let commit = store.row(index);
            HistoryRow {
                subject: commit.subject.to_owned().into(),
                author: commit.author.name.clone().into(),
                time: commit.author_time,
                revision,
            }
        })
        .collect()
}

impl Render for FileHistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.rows().len();
        let status: Option<SharedString> = match &self.state {
            State::Loading => Some(t().reading_file_history.into()),
            State::Failed(error) => Some(error.clone().into()),
            State::Ready(rows) if rows.is_empty() => Some(t().no_file_history.into()),
            State::Ready(_) => None,
        };
        let repo = self.repo;
        let path = self.path.clone();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(14.))
            .border_b_1()
            .border_color(theme.border)
            .child(Icon::new(crate::file_icon::icon_for(&self.path)).size(px(14.)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.path.clone()),
            )
            .when(count > 0, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(fill(t().commit_count, &[("count", &count)])),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("history-annotate")
                    .ghost()
                    .small()
                    .icon(IconName::TextSearch)
                    .label(t().annotate)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FileHistoryEvent::Command(
                            FileCommand::Annotate {
                                repo,
                                path: path.clone(),
                                revision: None,
                                line: None,
                            }
                            .into(),
                        ))
                    })),
            );
        let mut context = KeyContext::default();
        context.add("List");
        let list: AnyElement = match status {
            Some(status) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.text_muted)
                .child(status)
                .into_any_element(),
            None => {
                let scroll_handle = self.scroll.0.borrow().base_handle.clone();
                let entity = cx.entity();
                let start = entity.clone();
                let splitter = ui::splitter(
                    "history-splitter",
                    gpui::Axis::Vertical,
                    window,
                    cx,
                    move |_, cx| start.update(cx, |this, _| this.resize_from = this.list_height),
                    move |delta, window, cx| {
                        let limit = (window.viewport_size().height - px(240.)).max(MIN_LIST_HEIGHT);
                        entity.update(cx, |this, cx| {
                            this.list_height =
                                (this.resize_from + delta).clamp(MIN_LIST_HEIGHT, limit);
                            cx.notify();
                        })
                    },
                );
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .h(self.list_height)
                            .key_context(context)
                            .track_focus(&self.focus_handle)
                            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                                let next = this.selected.map_or(0, |row| row + 1);
                                this.select(next, cx)
                            }))
                            .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                                let previous = this.selected.map_or(0, |row| row.saturating_sub(1));
                                this.select(previous, cx)
                            }))
                            .on_action(
                                cx.listener(|this, _: &ui::Confirm, _, cx| this.open_selected(cx)),
                            )
                            .child(
                                uniform_list(
                                    "history-rows",
                                    count,
                                    cx.processor(Self::render_rows),
                                )
                                .track_scroll(&self.scroll)
                                .size_full()
                                .py(px(4.)),
                            )
                            .child(ui::vertical_scrollbar(
                                "history-scrollbar",
                                &scroll_handle,
                                window,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(0.))
                            .w_full()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(splitter),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .children(self.preview.as_ref().map(|(view, _)| view.clone())),
                    )
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(header)
            .child(list)
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}
