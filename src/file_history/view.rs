use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, IntoElement, KeyContext, MouseButton, MouseDownEvent,
    Pixels, Point, Render, SharedString, Subscription, Task, UniformListScrollHandle, WeakEntity,
    Window, div, prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, Button, IconName, Menu, Popup, Theme};
use vcs::ObjectId;
use vcs::changes::ChangeKind;
use vcs::file_history::Revision;
use vcs::history::CommitStore;

use super::FileCommand;
use crate::commands::Command;
use crate::diff::view::DiffViewEvent;
use crate::diff::{DiffRequest, DiffView, Source};
use crate::format::{Times, short_hash};
use crate::i18n::{fill, t};
use crate::log::details::{DetailsEvent, DetailsPanel};
use crate::log::signatures::{self, Signatures};
use crate::log::view::{
    AUTHOR_WIDTH, CommitKey, DATE_WIDTH, HASH_WIDTH, LogView, SECONDARY_DATE_WIDTH,
    SIGNATURE_WIDTH, Shown, fitting_columns,
};
use crate::project::{Project, ProjectEvent};
use crate::settings::PreviewPlace;

const ROW_HEIGHT: Pixels = px(26.);
const MIN_LIST_HEIGHT: Pixels = px(96.);
/// The widest the column of file names gets.
const MAX_NAME_WIDTH: Pixels = px(300.);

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
    /// The author's name, marked when someone else committed it.
    pub author: SharedString,
    pub author_time: i64,
    pub commit_time: i64,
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
    /// The log, whose graph tells the branches of the commit the details show.
    log: WeakEntity<LogView>,
    repo: usize,
    path: String,
    state: State,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    preview: Option<(Entity<DiffView>, Subscription)>,
    /// The commit of the chosen row, below the list while the settings ask for it.
    details: Entity<DetailsPanel>,
    signatures: Signatures,
    /// How tall the list is above a difference at the bottom.
    list_height: Pixels,
    /// How wide a difference at the right is.
    preview_width: Pixels,
    /// How tall the details below the list are.
    details_height: Pixels,
    resize_from: Pixels,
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
        log: WeakEntity<LogView>,
        repo: usize,
        path: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let details = cx.new(|cx| DetailsPanel::new(project.clone(), cx));
        let subscriptions = vec![
            cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
                if let ProjectEvent::HistoryChanged = event {
                    this.load(cx);
                }
            }),
            cx.subscribe(&details, |_, _, event: &DetailsEvent, cx| match event {
                DetailsEvent::OpenDiff { requests, index } => cx.emit(FileHistoryEvent::OpenDiff {
                    requests: requests.clone(),
                    index: *index,
                }),
                DetailsEvent::Command(command) => {
                    cx.emit(FileHistoryEvent::Command(command.clone()))
                }
                DetailsEvent::FileChosen => {}
            }),
            cx.observe_global::<crate::settings::SettingsStore>(|this, cx| {
                this.show_preview(cx);
                this.show_details(cx);
                cx.notify();
            }),
        ];
        let loading = project.read(cx).loading().is_some();
        let mut view = Self {
            project,
            log,
            repo,
            path,
            state: State::Loading,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            preview: None,
            details,
            signatures: Signatures::default(),
            list_height: px(260.),
            preview_width: px(480.),
            details_height: px(220.),
            resize_from: px(260.),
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
                        this.state = State::Ready(rows);
                        this.show_preview(cx);
                        this.show_details(cx);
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
        self.show_details(cx);
        cx.notify();
    }

    /// What comparing the file before and after each listed commit shows.
    pub fn requests(&self) -> Vec<DiffRequest> {
        self.rows()
            .iter()
            .map(|row| request(self.repo, &row.revision))
            .collect()
    }

    /// The details below the list, of the commit of the chosen row.
    pub fn details(&self) -> &Entity<DetailsPanel> {
        &self.details
    }

    /// The signatures read so far, for the column that shows them.
    pub fn signatures(&self) -> &Signatures {
        &self.signatures
    }

    /// Shows the commit of the chosen row in the details, while the settings ask for them.
    fn show_details(&mut self, cx: &mut Context<Self>) {
        let settings = crate::settings::get(cx).file_history;
        let chosen = self
            .selected
            .and_then(|selected| self.rows().get(selected))
            .map(|row| row.revision.commit);
        let data = self
            .log
            .upgrade()
            .and_then(|log| log.read(cx).data().cloned());
        let (Some(commit), Some(data), true) = (chosen, data, settings.details) else {
            return;
        };
        let key = CommitKey {
            repo: self.repo,
            id: commit,
        };
        let shown = self.details.read(cx).info().map(|info| info.details.id);
        if shown != Some(commit) {
            self.details
                .update(cx, |details, cx| details.show(vec![key], data, cx));
        }
    }

    /// Shows the change of the selected commit beside the list.
    fn show_preview(&mut self, cx: &mut Context<Self>) {
        let wanted = crate::settings::get(cx).file_history.diff_preview;
        let Some(row) = self
            .selected
            .and_then(|selected| self.rows().get(selected))
            .filter(|_| wanted)
        else {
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

    /// The paths the file had along its history, oldest last, when it had more than one.
    fn paths(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = Vec::new();
        for row in self.rows() {
            if !paths.contains(&row.revision.path.as_str()) {
                paths.push(&row.revision.path);
            }
        }
        if paths.len() > 1 { paths } else { Vec::new() }
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let settings = crate::settings::get(cx).file_history;
        let commit_time = crate::settings::get(cx).log.commit_time;
        let paths: Vec<String> = self.paths().into_iter().map(str::to_owned).collect();
        let name_width = if settings.file_names && !paths.is_empty() {
            let font = gpui::font(theme.font.clone());
            let widest = paths
                .iter()
                .map(|path| {
                    let name = file_name(path);
                    let run = gpui::TextRun {
                        len: name.len(),
                        font: font.clone(),
                        color: theme.text,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window
                        .text_system()
                        .shape_line(name.to_owned().into(), px(12.), &[run], None)
                        .width
                })
                .fold(px(0.), |widest, width| widest.max(width));
            Some((widest + px(20.)).min(MAX_NAME_WIDTH))
        } else {
            None
        };
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        let room = width - name_width.unwrap_or(px(0.));
        let times = Times::current(cx);
        let shown = fitting_columns(settings.columns, times.secondary_zone().is_some(), room);
        if shown.columns.signature {
            let count = self.rows().len();
            let around = range.start.saturating_sub(signatures::AROUND)
                ..(range.end + signatures::AROUND).min(count);
            let repo = self.repo;
            let commits: Vec<(usize, ObjectId)> = self.rows()[around]
                .iter()
                .map(|row| (repo, row.revision.commit))
                .collect();
            let repos: Vec<Arc<vcs::Repo>> = self
                .project
                .read(cx)
                .repos()
                .iter()
                .map(|state| state.repo.clone())
                .collect();
            self.signatures
                .want(commits, &repos, |this: &mut Self| &mut this.signatures, cx);
        }
        let shape = RowShape {
            shown,
            times,
            paths,
            name_width,
            commit_time,
            first: range.start,
        };
        range
            .filter(|row| *row < self.rows().len())
            .map(|row| self.render_row(row, &shape, &theme, cx))
            .collect()
    }

    fn render_row(
        &self,
        row: usize,
        shape: &RowShape,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = &self.rows()[row];
        let selected = self.selected == Some(row);
        let path_index = shape
            .paths
            .iter()
            .position(|path| *path == item.revision.path);
        // A file name shows on the first row in view and wherever it differs from the row
        // above.
        let name_shown = shape.name_width.is_some()
            && (row == shape.first
                || self
                    .rows()
                    .get(row.wrapping_sub(1))
                    .is_none_or(|above| above.revision.path != item.revision.path));
        let path_cell = match (path_index, shape.name_width) {
            (Some(_), Some(width)) => Some(
                div()
                    .id(("history-file-name", row))
                    .debug_selector(move || format!("history-file-name-{row}"))
                    .flex_none()
                    .w(width)
                    .pr(px(8.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(theme.text_secondary)
                    .when(name_shown, |this| {
                        this.child(file_name(&item.revision.path).to_owned())
                    })
                    .tooltip(ui::Tooltip::text(item.revision.path.clone()))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        crate::settings::update(cx, |settings| {
                            settings.file_history.file_names = false
                        })
                    }))
                    .into_any_element(),
            ),
            (Some(index), None) => Some(
                div()
                    .id(("history-path-strip", row))
                    .debug_selector(move || format!("history-path-strip-{row}"))
                    .flex_none()
                    .w(px(4.))
                    .h(px(16.))
                    .mr(px(8.))
                    .rounded(px(2.))
                    .bg(theme.lanes[index % theme.lanes.len()])
                    .tooltip(ui::Tooltip::text(item.revision.path.clone()))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        crate::settings::update(cx, |settings| {
                            settings.file_history.file_names = true
                        })
                    }))
                    .into_any_element(),
            ),
            (None, _) => None,
        };
        let time = if shape.commit_time {
            item.commit_time
        } else {
            item.author_time
        };
        let columns = shape.shown.columns;
        let secondary_date = shape
            .shown
            .secondary_date
            .then(|| shape.times.secondary(time))
            .flatten();
        let signature = columns.signature.then(|| {
            self.signatures
                .get(self.repo, &item.revision.commit)
                .cloned()
        });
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
                    .children(path_cell)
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
                    .when(columns.author, |this| {
                        this.child(
                            div()
                                .debug_selector(move || format!("history-author-{row}"))
                                .flex_none()
                                .w(AUTHOR_WIDTH)
                                .pr(px(12.))
                                .truncate()
                                .text_color(theme.text_secondary)
                                .child(item.author.clone()),
                        )
                    })
                    .when(columns.hash, |this| {
                        this.child(
                            div()
                                .debug_selector(move || format!("history-hash-{row}"))
                                .flex_none()
                                .w(HASH_WIDTH)
                                .pr(px(12.))
                                .font_family(theme.mono_font.clone())
                                .text_size(px(12.))
                                .text_color(theme.text_muted)
                                .child(short_hash(&item.revision.commit, 8)),
                        )
                    })
                    .when(columns.date, |this| {
                        this.child(
                            div()
                                .id(("history-date", row))
                                .debug_selector(move || format!("history-date-{row}"))
                                .flex_none()
                                .w(DATE_WIDTH)
                                .pr(px(12.))
                                .truncate()
                                .text_color(theme.text_muted)
                                .tooltip(shape.times.tooltip_view(time))
                                .child(shape.times.relative(time)),
                        )
                    })
                    .when_some(secondary_date, |this, secondary_date| {
                        this.child(
                            div()
                                .id(("history-secondary-date", row))
                                .debug_selector(move || format!("history-secondary-date-{row}"))
                                .flex_none()
                                .w(SECONDARY_DATE_WIDTH)
                                .pr(px(12.))
                                .truncate()
                                .text_color(theme.text_muted)
                                .tooltip(shape.times.tooltip_view(time))
                                .child(secondary_date),
                        )
                    })
                    .when_some(signature, |this, signature| {
                        this.child(signatures::cell(
                            ("history-signature", row),
                            signature.as_ref(),
                            SIGNATURE_WIDTH,
                            theme,
                            cx,
                        ))
                    })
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

/// What the rows in view share: the columns that fit, what their times are read against,
/// the paths the file had and how wide their names are, and which time dates the commits.
struct RowShape {
    shown: Shown,
    times: Times,
    paths: Vec<String>,
    /// The width of the column of file names, while it shows.
    name_width: Option<Pixels>,
    commit_time: bool,
    /// The first row in view.
    first: usize,
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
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
                author: crate::log::view::author_text(&commit),
                author_time: commit.author_time,
                commit_time: commit.commit_time,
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
            .child(crate::file_icon::file_icon(&self.path, px(14.), &theme))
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
                let settings = crate::settings::get(cx).file_history;
                let preview_place = self.preview.as_ref().map(|_| settings.diff_preview_place);
                let scroll_handle = self.scroll.0.borrow().base_handle.clone();
                let entity = cx.entity();
                let start = entity.clone();
                // Dragging the edge between the list and the difference sizes the list above a
                // difference at the bottom, or the difference at the right.
                let splitter = ui::splitter(
                    "history-splitter",
                    if preview_place == Some(PreviewPlace::Right) {
                        gpui::Axis::Horizontal
                    } else {
                        gpui::Axis::Vertical
                    },
                    window,
                    cx,
                    move |_, cx| {
                        start.update(cx, |this, cx| {
                            this.resize_from =
                                match crate::settings::get(cx).file_history.diff_preview_place {
                                    PreviewPlace::Bottom => this.list_height,
                                    PreviewPlace::Right => this.preview_width,
                                }
                        })
                    },
                    move |delta, window, cx| {
                        entity.update(cx, |this, cx| {
                            match crate::settings::get(cx).file_history.diff_preview_place {
                                PreviewPlace::Bottom => {
                                    let limit = (window.viewport_size().height - px(240.))
                                        .max(MIN_LIST_HEIGHT);
                                    this.list_height =
                                        (this.resize_from + delta).clamp(MIN_LIST_HEIGHT, limit);
                                }
                                PreviewPlace::Right => {
                                    let limit =
                                        (window.viewport_size().width - px(360.)).max(px(240.));
                                    this.preview_width =
                                        (this.resize_from - delta).clamp(px(240.), limit);
                                }
                            }
                            cx.notify();
                        })
                    },
                );
                let details_entity = cx.entity();
                let details_start = details_entity.clone();
                let details_splitter = ui::splitter(
                    "history-details-splitter",
                    gpui::Axis::Vertical,
                    window,
                    cx,
                    move |_, cx| {
                        details_start.update(cx, |this, _| this.resize_from = this.details_height)
                    },
                    move |delta, _, cx| {
                        details_entity.update(cx, |this, cx| {
                            this.details_height =
                                (this.resize_from - delta).clamp(px(120.), px(640.));
                            cx.notify();
                        })
                    },
                );
                let details = settings.details.then(|| {
                    div()
                        .debug_selector(|| "history-details".to_owned())
                        .relative()
                        .flex_none()
                        .h(self.details_height)
                        .border_t_1()
                        .border_color(theme.border)
                        .child(self.details.clone())
                        .child(div().absolute().top_0().w_full().child(details_splitter))
                });
                let list = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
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
                    .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.open_selected(cx)))
                    .child(
                        uniform_list("history-rows", count, cx.processor(Self::render_rows))
                            .track_scroll(&self.scroll)
                            .size_full()
                            .py(px(4.)),
                    )
                    .child(ui::vertical_scrollbar(
                        "history-scrollbar",
                        &scroll_handle,
                        window,
                        cx,
                    ));
                let commits = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .child(list)
                    .children(details);
                let preview = self.preview.as_ref().map(|(view, _)| {
                    div()
                        .debug_selector(|| "history-preview".to_owned())
                        .relative()
                        .min_w_0()
                        .min_h_0()
                        .child(view.clone())
                });
                match (preview_place, preview) {
                    (Some(PreviewPlace::Right), Some(preview)) => div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(commits.flex_1())
                        .child(
                            preview
                                .flex_none()
                                .h_full()
                                .w(self.preview_width)
                                .border_l_1()
                                .border_color(theme.border)
                                .child(div().absolute().top_0().left_0().h_full().child(splitter)),
                        )
                        .into_any_element(),
                    (_, Some(preview)) => div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(commits.flex_none().h(self.list_height))
                        .child(
                            div()
                                .relative()
                                .h(px(0.))
                                .w_full()
                                .border_t_1()
                                .border_color(theme.border)
                                .child(splitter),
                        )
                        .child(preview.flex_1())
                        .into_any_element(),
                    (_, None) => commits.flex_1().into_any_element(),
                }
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
