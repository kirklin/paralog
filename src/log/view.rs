mod toolbar;

pub use toolbar::FilterKind;

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, IntoElement, KeyBinding, KeyContext, MouseButton, MouseDownEvent,
    Pixels, Point, Render, ScrollStrategy, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, actions, canvas, div, prelude::*, px, uniform_list,
};
use rustc_hash::FxHashSet;
use ui::{ActiveTheme, Icon, IconName, Menu, Pill, Popup, TextInput, TextInputEvent, Theme};
use vcs::ObjectId;

use super::branches::{BranchesEvent, BranchesPanel};
use super::details::{DetailsEvent, DetailsPanel};
use super::filters::{LogFilters, matching_nodes};
use super::graph::{NodeStyle, graph_width, paint_row};
use super::model::{LabelGroup, LogData, LogOptions, LogSnapshot, RefKind, group_labels};
use super::signatures::{self, Signatures};
use crate::branches::menu::CommandHandler;
use crate::diff::{DiffRequest, DiffView};
use crate::format::{Times, short_hash};
use crate::history::menu::{LogActions, Selection, commit_menu};
use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};
use crate::settings::{Columns, LogSettings};

actions!(log_view, [CopyRevisions]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "shift-cmd-c",
        CopyRevisions,
        Some("LogList"),
    )]);
}

pub const ROW_HEIGHT: Pixels = px(24.);
pub const BRANCHES_WIDTH: Pixels = px(220.);
pub const DETAILS_WIDTH: Pixels = px(340.);
/// The narrowest the subject column gets before the other columns give way.
const MIN_SUBJECT_WIDTH: Pixels = px(180.);
const MIN_PANEL_WIDTH: Pixels = px(160.);
pub const AUTHOR_WIDTH: Pixels = px(132.);
pub const DATE_WIDTH: Pixels = px(156.);
/// The date in the secondary time zone, after the city it is named by.
pub const SECONDARY_DATE_WIDTH: Pixels = px(176.);
pub const HASH_WIDTH: Pixels = px(80.);
pub const SIGNATURE_WIDTH: Pixels = px(26.);
/// How many labels a commit shows before the rest are counted.
const MAX_LABELS: usize = 3;

/// A commit by repository and id, which stays valid when the history is read again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CommitKey {
    pub repo: usize,
    pub id: ObjectId,
}

/// The columns that show beside the subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub columns: Columns,
    /// The date in the secondary time zone, after the date on the device.
    pub secondary_date: bool,
}

/// Of the columns the settings ask for, those that fit beside the subject in `room`, with
/// the date in the secondary time zone after the date while that zone shows: the hash
/// gives way first, then the secondary date, then the date, then the author.
pub fn fitting_columns(wanted: Columns, secondary: bool, room: Pixels) -> Shown {
    let mut shown = Shown {
        columns: wanted,
        secondary_date: secondary && wanted.date,
    };
    let width = |shown: &Shown| {
        let mut width = MIN_SUBJECT_WIDTH;
        if shown.columns.author {
            width += AUTHOR_WIDTH;
        }
        if shown.columns.date {
            width += DATE_WIDTH;
        }
        if shown.secondary_date {
            width += SECONDARY_DATE_WIDTH;
        }
        if shown.columns.hash {
            width += HASH_WIDTH;
        }
        if shown.columns.signature {
            width += SIGNATURE_WIDTH;
        }
        width
    };
    // Before the first frame the width is unknown, and every column shows.
    if room <= px(0.) {
        return shown;
    }
    for drop in [
        |shown: &mut Shown| shown.columns.hash = false,
        |shown: &mut Shown| shown.secondary_date = false,
        |shown: &mut Shown| shown.columns.date = false,
        |shown: &mut Shown| shown.columns.author = false,
    ] {
        if width(&shown) <= room {
            break;
        }
        drop(&mut shown);
    }
    shown
}

/// The name of the author of `commit`, marked with `*` when someone else committed it.
pub fn author_text(commit: &vcs::history::CommitRow) -> SharedString {
    let same = |a: &vcs::history::Person, b: &vcs::history::Person| {
        a.email.eq_ignore_ascii_case(&b.email) || normalized(&a.name) == normalized(&b.name)
    };
    let name = if commit.author.name.is_empty() {
        commit
            .author
            .email
            .split('@')
            .next()
            .unwrap_or_default()
            .to_owned()
    } else {
        commit.author.name.clone()
    };
    if same(commit.author, commit.committer) {
        name.into()
    } else {
        format!("{name}*").into()
    }
}

/// A name in lower case with its words joined by single spaces, so that `Kirk.Lin` and
/// `kirk lin` count as one person.
fn normalized(name: &str) -> String {
    name.split(|character: char| character.is_whitespace() || character.is_ascii_punctuation())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The history of the project as a list of commits with their graph.
pub struct LogView {
    project: Entity<Project>,
    branches: Entity<BranchesPanel>,
    branches_width: Pixels,
    show_branches: bool,
    resize_from: Pixels,
    details: Entity<DetailsPanel>,
    details_width: Pixels,
    shown_in_details: Vec<CommitKey>,
    data: Option<Arc<LogData>>,
    snapshot: Option<Arc<LogSnapshot>>,
    options: LogOptions,
    selected: Vec<CommitKey>,
    anchor: Option<CommitKey>,
    cursor: Option<CommitKey>,
    selected_rows: FxHashSet<usize>,
    cursor_row: Option<usize>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    building: Option<Task<()>>,
    filters: LogFilters,
    text_filter: Entity<TextInput>,
    text_debounce: Option<Task<()>>,
    filtering: Option<Task<()>>,
    filter_error: Option<String>,
    popup: Option<Popup>,
    popup_subscription: Option<Subscription>,
    filter_bounds: Rc<RefCell<[Bounds<Pixels>; 4]>>,
    /// How each commit is signed, read for the rows in view while the column shows.
    signatures: Signatures,
    /// The difference of the file chosen in the details, below or beside the log.
    preview: Entity<DiffView>,
    preview_size: Pixels,
    preview_from: Pixels,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for LogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogViewEvent {
    /// Compare file `index` of `requests`.
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    /// The user picked a command for a branch or tag.
    Command(crate::commands::Command),
    /// The graph was built again from what the project read last.
    DataChanged,
}

impl EventEmitter<LogViewEvent> for LogView {}

impl LogView {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let branches = cx.new(|cx| BranchesPanel::new(project.clone(), window, cx));
        let details = cx.new(|cx| DetailsPanel::new(project.clone(), cx));
        let preview = cx.new(|cx| DiffView::new(project.clone(), cx));
        let text_filter =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().filter_text_placeholder));
        let subscriptions = vec![
            cx.subscribe(&text_filter, |this, input, event: &TextInputEvent, cx| {
                if *event == TextInputEvent::Changed {
                    let text = input.read(cx).text().to_string();
                    this.schedule_text_filter(text, cx);
                }
            }),
            cx.subscribe_in(&project, window, |this, _, event, _, cx| {
                if *event == ProjectEvent::HistoryChanged {
                    this.rebuild_data(cx);
                }
            }),
            cx.subscribe(
                &branches,
                |this, _, event: &BranchesEvent, cx| match event {
                    BranchesEvent::Navigate(targets) => {
                        let row = targets
                            .iter()
                            .filter_map(|target| {
                                this.row_of(&CommitKey {
                                    repo: target.repo,
                                    id: target.id,
                                })
                            })
                            .min();
                        if let Some(row) = row {
                            this.reveal_row(row, cx);
                        }
                    }
                    BranchesEvent::Command(command) => {
                        cx.emit(LogViewEvent::Command(command.clone()))
                    }
                },
            ),
            cx.subscribe(&details, |this, _, event: &DetailsEvent, cx| match event {
                DetailsEvent::OpenDiff { requests, index } => cx.emit(LogViewEvent::OpenDiff {
                    requests: requests.clone(),
                    index: *index,
                }),
                DetailsEvent::Command(command) => cx.emit(LogViewEvent::Command(command.clone())),
                DetailsEvent::FileChosen => this.update_preview(cx),
            }),
            cx.observe_global::<crate::settings::SettingsStore>(|this, cx| {
                this.update_preview(cx);
                cx.notify();
            }),
        ];
        let layout = crate::settings::project(cx, project.read(cx).root()).layout;
        let mut view = Self {
            project,
            branches,
            branches_width: px(layout.branches_width),
            show_branches: layout.branches_open,
            resize_from: px(layout.branches_width),
            details,
            details_width: px(layout.details_width),
            shown_in_details: Vec::new(),
            data: None,
            snapshot: None,
            options: LogOptions {
                sort: layout.sort,
                show_long_edges: layout.long_edges,
            },
            selected: Vec::new(),
            anchor: None,
            cursor: None,
            selected_rows: FxHashSet::default(),
            cursor_row: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            building: None,
            filters: LogFilters::default(),
            text_filter,
            text_debounce: None,
            filtering: None,
            filter_error: None,
            popup: None,
            popup_subscription: None,
            filter_bounds: Rc::new(RefCell::new([Bounds::default(); 4])),
            signatures: Signatures::default(),
            preview,
            preview_size: px(320.),
            preview_from: px(320.),
            _subscriptions: subscriptions,
        };
        if view.project.read(cx).loading().is_none() {
            view.rebuild_data(cx);
        }
        view
    }

    pub fn snapshot(&self) -> Option<&Arc<LogSnapshot>> {
        self.snapshot.as_ref()
    }

    /// The history of every repository as one graph, once read.
    pub fn data(&self) -> Option<&Arc<LogData>> {
        self.data.as_ref()
    }

    /// The graph, when it shows what the repositories hold now: nothing is being read or
    /// built again.
    pub fn current_data(&self, cx: &App) -> Option<&Arc<LogData>> {
        if self.building.is_some() || self.project.read(cx).loading().is_some() {
            return None;
        }
        self.data.as_ref()
    }

    pub fn selected(&self) -> &[CommitKey] {
        &self.selected
    }

    pub fn is_branches_open(&self) -> bool {
        self.show_branches
    }

    /// How the graph is sorted and drawn.
    pub fn options(&self) -> LogOptions {
        self.options
    }

    pub fn branches(&self) -> &Entity<BranchesPanel> {
        &self.branches
    }

    pub fn details(&self) -> &Entity<DetailsPanel> {
        &self.details
    }

    /// Shows the selected commits in the details panel when they changed.
    fn update_details(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        if self.shown_in_details == self.selected {
            return;
        }
        self.shown_in_details = self.selected.clone();
        let keys = self.selected.clone();
        self.details
            .update(cx, |details, cx| details.show(keys, data, cx));
    }

    /// Reads the project's repositories into one graph, off the main thread.
    fn rebuild_data(&mut self, cx: &mut Context<Self>) {
        let repos = self.project.read(cx).repos().to_vec();
        let build = cx.background_spawn(async move { Arc::new(LogData::build(&repos)) });
        self.building = Some(cx.spawn(async move |this, cx| {
            let data = build.await;
            this.update(cx, |this, cx| {
                this.building = None;
                this.branches
                    .update(cx, |branches, cx| branches.set_data(&data, cx));
                this.data = Some(data);
                this.rebuild_snapshot(cx);
                cx.emit(LogViewEvent::DataChanged);
            })
            .ok();
        }));
    }

    pub fn filters(&self) -> &LogFilters {
        &self.filters
    }

    pub fn text_filter(&self) -> &Entity<TextInput> {
        &self.text_filter
    }

    pub fn set_filters(&mut self, filters: LogFilters, cx: &mut Context<Self>) {
        if self.filters != filters {
            self.filters = filters;
            self.rebuild_snapshot(cx);
        }
    }

    pub fn is_filtering(&self) -> bool {
        self.filtering.is_some()
    }

    fn schedule_text_filter(&mut self, text: String, cx: &mut Context<Self>) {
        self.text_debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(220))
                .await;
            this.update(cx, |this, cx| {
                let mut filters = this.filters.clone();
                filters.text = text;
                this.set_filters(filters, cx);
            })
            .ok();
        }));
    }

    /// Lays out the graph again for the current filters and options, off the main thread.
    fn rebuild_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let project = self.project.read(cx);
        let repos: Vec<Arc<vcs::Repo>> = project
            .repos()
            .iter()
            .map(|state| state.repo.clone())
            .collect();
        let root = project.root().to_path_buf();
        let filters = self.filters.clone();
        let options = self.options;
        let build = cx.background_spawn(async move {
            let keep = matching_nodes(&data, &repos, &root, &filters)?;
            anyhow::Ok(LogSnapshot::build(data, keep, options))
        });
        self.filtering = Some(cx.spawn(async move |this, cx| {
            let result = build.await;
            this.update(cx, |this, cx| {
                this.filtering = None;
                match result {
                    Ok(snapshot) => {
                        this.filter_error = None;
                        this.set_snapshot(Arc::new(snapshot), cx);
                    }
                    Err(error) => {
                        this.filter_error = Some(format!("{error:#}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        }));
        cx.notify();
    }

    fn set_snapshot(&mut self, snapshot: Arc<LogSnapshot>, cx: &mut Context<Self>) {
        let first_load = self.snapshot.is_none();
        self.snapshot = Some(snapshot.clone());
        if first_load && self.selected.is_empty() {
            let head_row = snapshot
                .data
                .heads
                .iter()
                .flatten()
                .filter_map(|node| snapshot.row_of_node(*node))
                .min();
            if let Some(row) = head_row.or((!snapshot.is_empty()).then_some(0)) {
                let key = self.key_at(row);
                self.selected = vec![key];
                self.anchor = Some(key);
                self.cursor = Some(key);
            }
        }
        self.sync_rows();
        if self.selected_rows.is_empty() && !snapshot.is_empty() {
            // What was selected is filtered out: start from the top.
            let key = self.key_at(0);
            self.selected = vec![key];
            self.anchor = Some(key);
            self.cursor = Some(key);
            self.sync_rows();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.shown_in_details.clear();
        self.update_details(cx);
        cx.notify();
    }

    fn key_at(&self, row: usize) -> CommitKey {
        let snapshot = self
            .snapshot
            .as_ref()
            .expect("rows exist only with a snapshot");
        let (repo, commit) = snapshot.commit(row);
        CommitKey {
            repo,
            id: commit.id,
        }
    }

    fn row_of(&self, key: &CommitKey) -> Option<usize> {
        self.snapshot.as_ref()?.row_of_commit(key.repo, &key.id)
    }

    /// Maps the selected commits onto rows of the current snapshot.
    fn sync_rows(&mut self) {
        self.selected_rows = self
            .selected
            .iter()
            .filter_map(|key| self.row_of(key))
            .collect();
        self.cursor_row = self.cursor.as_ref().and_then(|key| self.row_of(key));
    }

    fn select_row(&mut self, row: usize, extend: bool, toggle: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot.clone() else {
            return;
        };
        if row >= snapshot.len() {
            return;
        }
        let key = self.key_at(row);
        if extend && let Some(anchor_row) = self.anchor.and_then(|anchor| self.row_of(&anchor)) {
            let range = anchor_row.min(row)..=anchor_row.max(row);
            self.selected = range.map(|row| self.key_at(row)).collect();
        } else if toggle {
            if let Some(position) = self.selected.iter().position(|selected| *selected == key) {
                self.selected.remove(position);
            } else {
                self.selected.push(key);
            }
            self.anchor = Some(key);
        } else {
            self.selected = vec![key];
            self.anchor = Some(key);
        }
        self.cursor = Some(key);
        self.sync_rows();
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        self.update_details(cx);
        cx.notify();
    }

    /// Selects `row` and scrolls it to the middle of the list.
    pub fn reveal_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.select_row(row, false, false, cx);
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
    }

    /// The menu of commands open over the log, if one is.
    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref().and_then(|popup| popup.view::<Menu>())
    }

    /// The selected commits in the order the log shows them, newest first.
    pub fn selected_in_order(&self) -> Vec<CommitKey> {
        let mut rows: Vec<usize> = self.selected_rows.iter().copied().collect();
        rows.sort_unstable();
        rows.into_iter().map(|row| self.key_at(row)).collect()
    }

    /// Copies the full hashes of the selected commits, one per line.
    pub fn copy_revisions(&mut self, cx: &mut Context<Self>) {
        let hashes: Vec<String> = self
            .selected_in_order()
            .iter()
            .map(|key| key.id.to_string())
            .collect();
        if !hashes.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(hashes.join("\n")));
        }
    }

    /// Selects commit `key` when the log shows it.
    pub fn go_to(&mut self, key: CommitKey, cx: &mut Context<Self>) {
        if let Some(row) = self.row_of(&key) {
            self.select_row(row, false, false, cx);
        }
    }

    /// Goes from the commit at the cursor to its first parent or to a child.
    fn go_along(&mut self, to_parent: bool, cx: &mut Context<Self>) {
        let (Some(data), Some(cursor)) = (self.data.clone(), self.cursor) else {
            return;
        };
        let selection = Selection::of(&data, vec![cursor]);
        let next = if to_parent {
            selection.parent
        } else {
            selection.child
        };
        if let Some(key) = next {
            self.go_to(key, cx);
        }
    }

    /// Opens the commands for the selected commits at `position`.
    pub fn open_commit_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let keys = self.selected_in_order();
        if keys.is_empty() {
            return;
        }
        let selection = Selection::of(&data, keys);
        let head = selection
            .repo
            .and_then(|repo| data.repos[repo].refs.head.target());
        let protected = crate::protected::ProtectedBranches::of(&crate::settings::project(
            cx,
            self.project.read(cx).root(),
        ));
        let publication = crate::history::menu::Publication::of(
            &selection,
            &data,
            &protected,
            crate::settings::get(cx).commit.cherry_pick_suffix,
        );
        let view = cx.entity().downgrade();
        let emit_view = view.clone();
        let emit: CommandHandler = Rc::new(move |command, _, cx| {
            emit_view
                .update(cx, |_, cx| cx.emit(LogViewEvent::Command(command)))
                .ok();
        });
        let copy_view = view.clone();
        let actions = LogActions {
            copy_hashes: Rc::new(move |_, cx| {
                copy_view
                    .update(cx, |this, cx| this.copy_revisions(cx))
                    .ok();
            }),
            go_to: Rc::new(move |key, _, cx| {
                view.update(cx, |this, cx| this.go_to(key, cx)).ok();
            }),
        };
        let menu = Menu::build(window, cx, |menu| {
            commit_menu(menu, &selection, head, publication, emit, actions)
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut LogView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        if snapshot.is_empty() {
            return;
        }
        let last = snapshot.len() as isize - 1;
        let row = match self.cursor_row {
            Some(row) => (row as isize + delta).clamp(0, last) as usize,
            None => 0,
        };
        self.select_row(row, extend, false, cx);
    }

    fn page_rows(&self) -> isize {
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        ((height / ROW_HEIGHT).floor() as isize - 1).max(1)
    }

    fn on_row_click(
        &mut self,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let modifiers = event.modifiers();
        self.select_row(row, modifiers.shift, modifiers.platform, cx);
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(snapshot) = self.snapshot.clone() else {
            return Vec::new();
        };
        let theme = cx.theme().clone();
        let settings = crate::settings::get(cx).log;
        let lanes = snapshot.layout.width(range.clone());
        let graph = graph_width(lanes);
        // The width the list had last frame decides which columns fit beside the subject.
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        let room = if width <= px(0.) {
            width
        } else {
            width - graph
        };
        let times = Times::current(cx);
        let shown = fitting_columns(settings.columns, times.secondary_zone().is_some(), room);
        if shown.columns.signature {
            let around = range.start.saturating_sub(signatures::AROUND)
                ..(range.end + signatures::AROUND).min(snapshot.len());
            let commits: Vec<(usize, ObjectId)> = around
                .map(|row| {
                    let (repo, commit) = snapshot.commit(row);
                    (repo, commit.id)
                })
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
        range
            .map(|row| self.render_row(row, &snapshot, graph, shown, settings, &times, &theme, cx))
            .collect()
    }

    /// The signatures read so far, for the column that shows them.
    pub fn signatures(&self) -> &Signatures {
        &self.signatures
    }

    /// The difference of the file chosen in the details.
    pub fn preview(&self) -> &Entity<DiffView> {
        &self.preview
    }

    /// Shows the file chosen in the details, or its first file, in the difference preview
    /// while the settings ask for one.
    fn update_preview(&mut self, cx: &mut Context<Self>) {
        if !crate::settings::get(cx).log.diff_preview {
            self.preview.update(cx, |preview, cx| preview.clear(cx));
            return;
        }
        let details = self.details.read(cx);
        let requests = details.diff_requests();
        let chosen = details.selected_file().unwrap_or(0);
        if requests.is_empty() {
            self.preview.update(cx, |preview, cx| preview.clear(cx));
        } else {
            self.preview
                .update(cx, |preview, cx| preview.retarget(requests, chosen, cx));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &self,
        row: usize,
        snapshot: &Arc<LogSnapshot>,
        graph: Pixels,
        shown: Shown,
        settings: LogSettings,
        times: &Times,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = shown.columns;
        let (repo, commit) = snapshot.commit(row);
        let node = snapshot.node(row);
        let is_head = snapshot.data.heads.get(repo).copied().flatten() == Some(node);
        let selected = self.selected_rows.contains(&row);
        let labels = group_labels(
            snapshot.labels(row),
            settings.compact_references,
            settings.tag_names,
        );
        let subject: SharedString = commit.subject.to_owned().into();
        let author = author_text(&commit);
        let time = if settings.commit_time {
            commit.commit_time
        } else {
            commit.author_time
        };
        let date: SharedString = times.relative(time).into();
        let secondary_date = shown
            .secondary_date
            .then(|| times.secondary(time))
            .flatten();
        let hash: SharedString = short_hash(&commit.id, 8).into();
        let signature = columns
            .signature
            .then(|| self.signatures.get(repo, &commit.id).cloned());
        let labels_element = (!labels.is_empty()).then(|| {
            div()
                .id(("log-labels", row))
                .debug_selector(move || format!("log-labels-{row}"))
                .flex()
                .flex_shrink(1.)
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(px(6.))
                .tooltip(ui::Tooltip::text(labels_tooltip(&labels)))
                .children(render_labels(&labels, theme))
        });
        let subject_element = div()
            .debug_selector(move || format!("log-subject-{row}"))
            .flex_1()
            .min_w(px(60.))
            .truncate()
            .text_color(theme.text)
            .when(is_head, |this| this.font_weight(FontWeight::MEDIUM))
            .child(subject);

        let graph_row = snapshot.layout.row(row);
        let snapshot_for_paint = snapshot.clone();
        let lanes = theme.lanes;
        let background = theme.panel;
        let row_background = if selected {
            theme.selected
        } else {
            gpui::transparent_black()
        };
        let paint_background = background.blend(row_background);

        div()
            .id(("log-row", row))
            .debug_selector(|| format!("log-row-{row}"))
            .h(ROW_HEIGHT)
            .w_full()
            .flex()
            .items_center()
            .bg(row_background)
            .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let elements = snapshot_for_paint.layout.elements(row);
                        paint_row(
                            bounds,
                            graph_row,
                            elements,
                            if is_head {
                                NodeStyle::Head
                            } else {
                                NodeStyle::Plain
                            },
                            |color| lanes[color as usize % lanes.len()],
                            paint_background,
                            window,
                        );
                    },
                )
                .flex_none()
                .w(graph)
                .h_full(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pr(px(12.))
                    .map(|this| {
                        if settings.references_left {
                            this.children(labels_element).child(subject_element)
                        } else {
                            this.child(subject_element).children(labels_element)
                        }
                    }),
            )
            .when(columns.author, |this| {
                this.child(
                    div()
                        .debug_selector(move || format!("log-author-{row}"))
                        .flex_none()
                        .w(AUTHOR_WIDTH)
                        .pr(px(12.))
                        .truncate()
                        .text_color(theme.text_secondary)
                        .child(author),
                )
            })
            .when(columns.hash, |this| {
                this.child(
                    div()
                        .debug_selector(move || format!("log-hash-{row}"))
                        .flex_none()
                        .w(HASH_WIDTH)
                        .pr(px(12.))
                        .truncate()
                        .font_family(theme.mono_font.clone())
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(hash),
                )
            })
            .when(columns.date, |this| {
                this.child(
                    div()
                        .id(("log-date", row))
                        .debug_selector(move || format!("log-date-{row}"))
                        .flex_none()
                        .w(DATE_WIDTH)
                        .pr(px(12.))
                        .truncate()
                        .text_color(theme.text_muted)
                        .tooltip(times.tooltip_view(time))
                        .child(date),
                )
            })
            .when_some(secondary_date, |this, secondary_date| {
                this.child(
                    div()
                        .id(("log-secondary-date", row))
                        .debug_selector(move || format!("log-secondary-date-{row}"))
                        .flex_none()
                        .w(SECONDARY_DATE_WIDTH)
                        .pr(px(12.))
                        .truncate()
                        .text_color(theme.text_muted)
                        .tooltip(times.tooltip_view(time))
                        .child(secondary_date),
                )
            })
            .when_some(signature, |this, signature| {
                this.child(
                    div()
                        .debug_selector(move || format!("log-signature-{row}"))
                        .flex_none()
                        .child(signatures::cell(
                            ("log-signature", row),
                            signature.as_ref(),
                            SIGNATURE_WIDTH,
                            theme,
                            cx,
                        )),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.on_row_click(row, event, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if !this.selected_rows.contains(&row) {
                        this.select_row(row, false, false, cx);
                    }
                    this.open_commit_menu(event.position, window, cx);
                }),
            )
            .into_any_element()
    }

    fn render_status(&self, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let project = self.project.read(cx);
        let message: SharedString = if let Some(error) = project.load_error() {
            format!("{}：{error}", t().load_failed).into()
        } else if let Some(error) = &self.filter_error {
            format!("{}：{error}", t().filter_failed).into()
        } else if self.snapshot.is_none() {
            match project.loading() {
                Some(count) if count > 0 => fill(t().loading_history, &[("count", &count)]).into(),
                _ => t().loading.into(),
            }
        } else if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.is_empty())
        {
            if self.filters.is_empty() {
                t().no_commits.into()
            } else {
                t().no_matching_commits.into()
            }
        } else {
            return None;
        };
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_color(theme.text_muted)
                .child(Icon::new(IconName::GitCommitHorizontal).size(px(20.)))
                .child(message)
                .into_any_element(),
        )
    }
}

/// The mark of a reference of kind `kind`.
fn ref_icon(kind: RefKind) -> IconName {
    match kind {
        RefKind::Head => IconName::Crosshair,
        RefKind::Local => IconName::GitBranch,
        RefKind::Remote => IconName::Cloud,
        RefKind::Tag => IconName::Tag,
    }
}

pub fn render_labels(labels: &[LabelGroup], theme: &Theme) -> Vec<AnyElement> {
    let mut elements: Vec<AnyElement> = labels
        .iter()
        .take(MAX_LABELS)
        .map(|label| {
            let colors = if label.detached || label.current {
                theme.label_head
            } else if label.kinds.contains(&RefKind::Local) {
                theme.label_branch
            } else if label.kinds.contains(&RefKind::Remote) {
                theme.label_remote
            } else {
                theme.label_tag
            };
            let mut pill = Pill::new(label.text.clone(), colors).strong(label.current);
            if label.detached {
                pill = pill.icon(IconName::TriangleAlert);
            } else {
                for kind in &label.kinds {
                    pill = pill.icon(ref_icon(*kind));
                }
            }
            pill.into_any_element()
        })
        .collect();
    if labels.len() > MAX_LABELS {
        elements.push(
            Pill::new(
                format!("+{}", labels.len() - MAX_LABELS),
                theme.label_remote,
            )
            .into_any_element(),
        );
    }
    elements
}

/// What hovering the labels of a commit tells: a detached `HEAD` warns, the rest lists the
/// references, ten at most.
fn labels_tooltip(labels: &[LabelGroup]) -> String {
    const LISTED: usize = 10;
    let mut lines: Vec<String> = Vec::new();
    if labels.iter().any(|label| label.detached) {
        lines.push(t().detached_head_label.to_owned());
    }
    let names: Vec<&SharedString> = labels
        .iter()
        .filter(|label| !label.detached)
        .flat_map(|label| label.names.iter())
        .collect();
    lines.extend(names.iter().take(LISTED).map(|name| name.to_string()));
    if names.len() > LISTED {
        lines.push(fill(
            t().more_references,
            &[("count", &(names.len() - LISTED))],
        ));
    }
    lines.join("\n")
}

impl LogView {
    fn render_branches(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let border = cx.theme().border;
        let view = cx.entity();
        let resize_view = view.clone();
        let handle = ui::splitter(
            "branches-splitter",
            gpui::Axis::Horizontal,
            window,
            cx,
            move |_, cx| view.update(cx, |this, _| this.resize_from = this.branches_width),
            move |delta, _, cx| {
                resize_view.update(cx, |this, cx| {
                    this.branches_width =
                        (this.resize_from + delta).clamp(MIN_PANEL_WIDTH, px(480.));
                    this.save_layout(cx);
                    cx.notify();
                })
            },
        );
        div()
            .relative()
            .flex_none()
            .w(self.branches_width)
            .h_full()
            .border_r_1()
            .border_color(border)
            .child(self.branches.clone())
            .child(div().absolute().top_0().right_0().h_full().child(handle))
    }

    /// Keeps which panels show, how wide they are and how the graph is drawn for the next
    /// time the project opens.
    pub(super) fn save_layout(&self, cx: &mut Context<Self>) {
        let root = self.project.read(cx).root().to_path_buf();
        let open = self.show_branches;
        let branches = self.branches_width;
        let details = self.details_width;
        let options = self.options;
        crate::settings::update_project_soon(cx, &root, move |state| {
            state.layout.branches_open = open;
            state.layout.branches_width = branches.into();
            state.layout.details_width = details.into();
            state.layout.sort = options.sort;
            state.layout.long_edges = options.show_long_edges;
        });
    }

    fn render_details(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let border = cx.theme().border;
        let view = cx.entity();
        let resize_view = view.clone();
        let handle = ui::splitter(
            "details-width-splitter",
            gpui::Axis::Horizontal,
            window,
            cx,
            move |_, cx| view.update(cx, |this, _| this.resize_from = this.details_width),
            move |delta, _, cx| {
                resize_view.update(cx, |this, cx| {
                    this.details_width = (this.resize_from - delta).clamp(px(240.), px(720.));
                    this.save_layout(cx);
                    cx.notify();
                })
            },
        );
        div()
            .relative()
            .flex_none()
            .w(self.details_width)
            .h_full()
            .border_l_1()
            .border_color(border)
            .child(self.details.clone())
            .child(div().absolute().top_0().left_0().h_full().child(handle))
    }
}

impl Render for LogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.snapshot.as_ref().map_or(0, |snapshot| snapshot.len());
        let mut context = KeyContext::default();
        context.add("List");
        context.add("LogList");
        let status = self.render_status(cx);
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar = ui::vertical_scrollbar("log-scrollbar", &scroll_handle, window, cx);
        let branches = self.render_branches(window, cx);
        let details = self.render_details(window, cx);
        let toolbar = self.render_toolbar(cx);
        let list = div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this, _: &ui::SelectNext, _, cx| this.move_cursor(1, false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ui::SelectPrevious, _, cx| this.move_cursor(-1, false, cx)),
            )
            .on_action(cx.listener(|this, _: &ui::ExtendNext, _, cx| this.move_cursor(1, true, cx)))
            .on_action(
                cx.listener(|this, _: &ui::ExtendPrevious, _, cx| this.move_cursor(-1, true, cx)),
            )
            .on_action(cx.listener(|this, _: &ui::SelectFirst, _, cx| {
                this.move_cursor(isize::MIN / 2, false, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::SelectLast, _, cx| {
                this.move_cursor(isize::MAX / 2, false, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::SelectPageDown, _, cx| {
                let page = this.page_rows();
                this.move_cursor(page, false, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::SelectPageUp, _, cx| {
                let page = this.page_rows();
                this.move_cursor(-page, false, cx)
            }))
            .on_action(cx.listener(|this, _: &CopyRevisions, _, cx| this.copy_revisions(cx)))
            .on_action(cx.listener(|this, _: &ui::Collapse, _, cx| this.go_along(true, cx)))
            .on_action(cx.listener(|this, _: &ui::Expand, _, cx| this.go_along(false, cx)))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(match status {
                Some(status) => status,
                None => div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list("log-rows", count, cx.processor(Self::render_rows))
                            .track_scroll(&self.scroll)
                            .size_full(),
                    )
                    .child(scrollbar)
                    .into_any_element(),
            });
        let table = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(list);
        let log = crate::settings::get(cx).log;
        let frame = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .child(table)
            .child(details);
        let content = if log.diff_preview {
            let bottom = log.diff_preview_place == crate::settings::PreviewPlace::Bottom;
            let axis = if bottom {
                gpui::Axis::Vertical
            } else {
                gpui::Axis::Horizontal
            };
            let view = cx.entity();
            let resize_view = view.clone();
            let handle = ui::splitter(
                "log-preview-splitter",
                axis,
                window,
                cx,
                move |_, cx| view.update(cx, |this, _| this.preview_from = this.preview_size),
                move |delta, window, cx| {
                    resize_view.update(cx, |this, cx| {
                        let limit = if bottom {
                            window.viewport_size().height - px(200.)
                        } else {
                            window.viewport_size().width - px(400.)
                        };
                        this.preview_size =
                            (this.preview_from - delta).clamp(px(120.), limit.max(px(120.)));
                        cx.notify();
                    })
                },
            );
            let preview = div()
                .debug_selector(|| "log-diff-preview".to_owned())
                .relative()
                .flex_none()
                .border_color(theme.border)
                .map(|this| {
                    if bottom {
                        this.w_full().h(self.preview_size).border_t_1()
                    } else {
                        this.h_full().w(self.preview_size).border_l_1()
                    }
                })
                .child(self.preview.clone())
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .map(|this| if bottom { this.w_full() } else { this.h_full() })
                        .child(handle),
                );
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .when(bottom, |this| this.flex_col())
                .child(frame)
                .child(preview)
                .into_any_element()
        } else {
            frame.into_any_element()
        };
        div()
            .size_full()
            .flex()
            .text_size(px(13.))
            .text_color(theme.text)
            .when(self.show_branches, |this| this.child(branches))
            .child(content)
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}
