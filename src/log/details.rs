use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyContext, Length, MouseButton, MouseDownEvent, Pixels, Point,
    Render, ScrollHandle, SharedString, Task, UniformListScrollHandle, Window, canvas, div,
    prelude::*, px, relative, uniform_list,
};
use rustc_hash::FxHashSet;
use ui::{ActiveTheme, Button, Icon, IconName, Menu, Pill, Popup, Theme};
use vcs::ObjectId;
use vcs::changes::{self, ChangeKind, FileChange};
use vcs::history::{self, CommitDetails};
use vcs::signature::Signature;

use super::model::{LogData, RefKind, RefLabel};
use super::view::CommitKey;
use crate::commands::Command;
use crate::diff::{DiffRequest, Source};
use crate::file_history::FileCommand;
use crate::file_icon::{change_color, file_icon};
use crate::format::{Times, short_hash};
use crate::i18n::{fill, t};
use crate::path_tree::{self, PathRow};
use crate::project::Project;

const FILE_ROW_HEIGHT: Pixels = px(22.);
const INDENT: Pixels = px(14.);
const MIN_AREA: Pixels = px(80.);
/// How much of the panel the list of files takes until the user drags the divider.
const FILES_SHARE: f32 = 0.45;

/// The commit shown in the details, with what the log already knows about it.
pub struct CommitInfo {
    pub repo: usize,
    pub repo_name: SharedString,
    pub details: CommitDetails,
    pub labels: Vec<RefLabel>,
    pub branches: Vec<RefLabel>,
    /// How the commit is signed, read while the log shows signatures.
    pub signature: Option<Signature>,
}

/// A part of the list of changed files: the changes of the chosen commits, or those of a
/// merge commit against one of its parents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Names the parent the changes are against.
    pub heading: Option<SharedString>,
    pub files: Range<usize>,
}

/// A row of the list of changed files.
#[derive(Clone, Debug)]
enum FileRow {
    Heading(SharedString),
    /// Says a merge commit changed nothing that its parents didn't, with a link that lists
    /// its changes against each parent.
    NoMergeChanges {
        with_link: bool,
    },
    /// A folder or a file of section `section`.
    Path {
        section: usize,
        row: PathRow,
    },
}

/// What reading the chosen commits found.
struct Loaded {
    state: State,
    files: Vec<FileChange>,
    origins: Vec<FileOrigin>,
    sections: Vec<Section>,
    /// A merge commit whose own changes are none.
    no_merge_changes: bool,
}

enum State {
    Empty,
    Loading,
    Single(Box<CommitInfo>),
    Multiple(usize),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailsEvent {
    /// The user asked to see how a file changed; `index` is that file among `requests`.
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    /// The user picked a command for a file of the commit.
    Command(Command),
    /// Another file of the list was chosen, or the list was read again.
    FileChosen,
}

/// The commit a listed file changed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileOrigin {
    repo: usize,
    commit: ObjectId,
    parent: Option<ObjectId>,
}

/// The changed files and the message of the commits selected in the log.
pub struct DetailsPanel {
    project: Entity<Project>,
    state: State,
    files: Vec<FileChange>,
    file_origins: Vec<FileOrigin>,
    sections: Vec<Section>,
    no_merge_changes: bool,
    rows: Vec<FileRow>,
    /// The folders folded, by section and path.
    collapsed: FxHashSet<(usize, String)>,
    /// The commits shown, to read again when the settings change how.
    shown: Option<(Vec<CommitKey>, Arc<LogData>)>,
    /// The settings the commits were read with.
    read_with: (bool, bool),
    selected_row: Option<usize>,
    files_scroll: UniformListScrollHandle,
    message_scroll: ScrollHandle,
    /// The height the user dragged the list of files to.
    files_height: Option<Pixels>,
    resize_from: Pixels,
    /// How tall the panel was when last laid out.
    panel_height: Pixels,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    loading: Option<Task<()>>,
    _settings: gpui::Subscription,
}

impl EventEmitter<DetailsEvent> for DetailsPanel {}

impl Focusable for DetailsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DetailsPanel {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let settings = cx.observe_global::<crate::settings::SettingsStore>(|this, cx| {
            if this.read_with != reading_settings(cx)
                && let Some((keys, data)) = this.shown.clone()
            {
                this.show(keys, data, cx);
            }
        });
        Self {
            project,
            state: State::Empty,
            files: Vec::new(),
            file_origins: Vec::new(),
            sections: Vec::new(),
            no_merge_changes: false,
            rows: Vec::new(),
            collapsed: FxHashSet::default(),
            shown: None,
            read_with: reading_settings(cx),
            selected_row: None,
            files_scroll: UniformListScrollHandle::new(),
            message_scroll: ScrollHandle::new(),
            files_height: None,
            resize_from: px(0.),
            panel_height: px(0.),
            popup: None,
            focus_handle: cx.focus_handle(),
            loading: None,
            _settings: settings,
        }
    }

    /// The file of tree row `row`, when it shows one.
    fn file_at(&self, row: usize) -> Option<usize> {
        match self.rows.get(row)? {
            FileRow::Path {
                row: PathRow::File { index, .. },
                ..
            } => Some(*index),
            _ => None,
        }
    }

    /// The parts the list of files is in.
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// Whether the list says a merge commit changed nothing of its own.
    pub fn shows_no_merge_changes(&self) -> bool {
        self.no_merge_changes
    }

    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref()?.view::<Menu>()
    }

    /// Opens the menu of the file listed in tree row `row`: compare it, compare its version
    /// with the working tree, blame or restore its version, show its history, or copy its
    /// path.
    pub fn open_file_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.file_at(row) else {
            return;
        };
        self.selected_row = Some(row);
        let change = self.files[file].clone();
        let origin = self.file_origins[file];
        let repo = origin.repo;
        let deleted = change.new.is_none();
        let panel = cx.entity().downgrade();
        let menu = Menu::build(window, cx, |menu| {
            let (diff, local, annotate, restore, history) = (
                panel.clone(),
                panel.clone(),
                panel.clone(),
                panel.clone(),
                panel.clone(),
            );
            let compared = DiffRequest {
                repo,
                path: change.path.clone(),
                old_path: change.path.clone(),
                old: change
                    .new
                    .map_or(Source::Empty, |version| Source::Blob(version.id)),
                new: Source::Worktree,
                old_label: short_hash(&origin.commit, 8).into(),
                new_label: t().local.into(),
            };
            let annotated = FileCommand::Annotate {
                repo,
                path: change.path.clone(),
                revision: Some(origin.commit),
                line: None,
            };
            let restored = FileCommand::Restore {
                repo,
                commit: origin.commit,
                path_then: change.path.clone(),
                path: change.path.clone(),
            };
            let shown = FileCommand::ShowHistory {
                repo,
                path: change.path.clone(),
            };
            let copied = change.path.clone();
            let emit = |panel: gpui::WeakEntity<DetailsPanel>, command: FileCommand| {
                move |_: &mut Window, cx: &mut App| {
                    let command = command.clone();
                    panel
                        .update(cx, |_, cx| cx.emit(DetailsEvent::Command(command.into())))
                        .ok();
                }
            };
            menu.entry_with(
                t().show_diff,
                Some(IconName::FileDiff),
                None,
                false,
                move |_, cx| {
                    diff.update(cx, |this, cx| this.open_row(row, cx)).ok();
                },
            )
            .entry_with(t().compare_with_local, None, None, deleted, move |_, cx| {
                let compared = compared.clone();
                local
                    .update(cx, |_, cx| {
                        cx.emit(DetailsEvent::OpenDiff {
                            requests: vec![compared],
                            index: 0,
                        })
                    })
                    .ok();
            })
            .separator()
            .entry_with(
                t().annotate_revision,
                Some(IconName::TextSearch),
                None,
                deleted,
                emit(annotate, annotated),
            )
            .entry_with(
                t().show_history,
                Some(IconName::History),
                None,
                false,
                emit(history, shown),
            )
            .entry_with(
                t().restore_revision,
                None,
                None,
                deleted,
                emit(restore, restored),
            )
            .separator()
            .entry_with(
                t().copy_path,
                Some(IconName::Copy),
                None,
                false,
                move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())),
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut DetailsPanel| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    pub fn files(&self) -> &[FileChange] {
        &self.files
    }

    pub fn info(&self) -> Option<&CommitInfo> {
        match &self.state {
            State::Single(info) => Some(info),
            _ => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, State::Loading)
    }

    /// Shows the commits in `keys`, reading their details off the main thread.
    pub fn show(&mut self, keys: Vec<CommitKey>, data: Arc<LogData>, cx: &mut Context<Self>) {
        self.read_with = reading_settings(cx);
        if keys.is_empty() {
            self.state = State::Empty;
            self.files.clear();
            self.file_origins.clear();
            self.sections.clear();
            self.no_merge_changes = false;
            self.shown = None;
            self.rebuild_rows();
            self.loading = None;
            cx.emit(DetailsEvent::FileChosen);
            cx.notify();
            return;
        }
        self.shown = Some((keys.clone(), data.clone()));
        self.state = State::Loading;
        let repos: Vec<Arc<vcs::Repo>> = self
            .project
            .read(cx)
            .repos()
            .iter()
            .map(|state| state.repo.clone())
            .collect();
        let (by_parent, signature) = self.read_with;
        let load =
            cx.background_spawn(async move { load(&keys, &repos, &data, by_parent, signature) });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(loaded) => {
                        this.state = loaded.state;
                        this.files = loaded.files;
                        this.file_origins = loaded.origins;
                        this.sections = loaded.sections;
                        this.no_merge_changes = loaded.no_merge_changes;
                    }
                    Err(error) => {
                        this.state = State::Failed(format!("{error:#}"));
                        this.files.clear();
                        this.file_origins.clear();
                        this.sections.clear();
                        this.no_merge_changes = false;
                    }
                }
                this.selected_row = None;
                this.rebuild_rows();
                cx.emit(DetailsEvent::FileChosen);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        if self.no_merge_changes {
            rows.push(FileRow::NoMergeChanges {
                with_link: self.sections.len() <= 1,
            });
        }
        for (section_index, section) in self.sections.iter().enumerate() {
            if let Some(heading) = &section.heading {
                rows.push(FileRow::Heading(heading.clone()));
            }
            let collapsed: FxHashSet<String> = self
                .collapsed
                .iter()
                .filter(|(section, _)| *section == section_index)
                .map(|(_, path)| path.clone())
                .collect();
            let files = &self.files[section.files.clone()];
            for row in path_tree::build(files.iter().map(|file| file.path.as_str()), &collapsed) {
                let row = match row {
                    PathRow::File {
                        index,
                        label,
                        depth,
                    } => PathRow::File {
                        index: section.files.start + index,
                        label,
                        depth,
                    },
                    PathRow::Folder {
                        path,
                        label,
                        depth,
                        expanded,
                        files,
                    } => PathRow::Folder {
                        path,
                        label,
                        depth,
                        expanded,
                        files: files
                            .into_iter()
                            .map(|file| section.files.start + file)
                            .collect(),
                    },
                };
                rows.push(FileRow::Path {
                    section: section_index,
                    row,
                });
            }
        }
        self.rows = rows;
    }

    fn toggle_folder(&mut self, section: usize, path: &str, cx: &mut Context<Self>) {
        let key = (section, path.to_owned());
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.rebuild_rows();
        cx.notify();
    }

    /// What comparing each listed file shows: its version before and in its commit.
    pub fn diff_requests(&self) -> Vec<DiffRequest> {
        self.files
            .iter()
            .zip(&self.file_origins)
            .map(|(file, origin)| {
                let source = |version: Option<vcs::changes::Version>| match version {
                    Some(version) => Source::Blob(version.id),
                    None => Source::Empty,
                };
                DiffRequest {
                    repo: origin.repo,
                    path: file.path.clone(),
                    old_path: file.old_path.clone().unwrap_or_else(|| file.path.clone()),
                    old: source(file.old),
                    new: source(file.new),
                    old_label: origin
                        .parent
                        .map(|parent| short_hash(&parent, 8))
                        .unwrap_or_default()
                        .into(),
                    new_label: short_hash(&origin.commit, 8).into(),
                }
            })
            .collect()
    }

    /// Asks to compare the file in tree row `index`.
    pub fn open_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(file) = self.file_at(index) {
            cx.emit(DetailsEvent::OpenDiff {
                requests: self.diff_requests(),
                index: file,
            });
        }
    }

    /// The tree row showing file `file`.
    pub fn row_of_file(&self, file: usize) -> Option<usize> {
        (0..self.rows.len()).find(|row| self.file_at(*row) == Some(file))
    }

    /// The file on the chosen row, which the difference preview shows.
    pub fn selected_file(&self) -> Option<usize> {
        self.selected_row.and_then(|row| self.file_at(row))
    }

    /// Lists the changes of the merge commit against each of its parents.
    fn show_changes_to_parents(&mut self, cx: &mut Context<Self>) {
        crate::settings::update(cx, |settings| settings.log.changes_from_parents = true);
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let next = match self.selected_row {
            Some(row) => (row as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected_row = Some(next);
        self.files_scroll
            .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        cx.emit(DetailsEvent::FileChosen);
        cx.notify();
    }

    fn render_file_row(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (section, row) = match &self.rows[index] {
            FileRow::Heading(text) => {
                return div()
                    .w_full()
                    .h(FILE_ROW_HEIGHT)
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(theme.text_secondary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        Icon::new(IconName::GitCommitVertical)
                            .size(px(13.))
                            .text_color(theme.text_muted),
                    )
                    .child(div().truncate().child(text.clone()))
                    .into_any_element();
            }
            FileRow::NoMergeChanges { with_link } => {
                return div()
                    .w_full()
                    .h(FILE_ROW_HEIGHT)
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(t().no_merge_changes)
                    .when(*with_link, |this| {
                        this.child(
                            div()
                                .id("show-changes-to-parents")
                                .debug_selector(|| "show-changes-to-parents".to_owned())
                                .cursor_pointer()
                                .text_color(theme.accent_text)
                                .hover(|style| style.underline())
                                .child(t().show_changes_to_parents)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.show_changes_to_parents(cx)),
                                ),
                        )
                    })
                    .into_any_element();
            }
            FileRow::Path { section, row } => (*section, row),
        };
        let selected = self.selected_row == Some(index);
        let base = div()
            .id(("file-row", index))
            .debug_selector(|| format!("file-row-{index}"))
            .size_full()
            .px(px(6.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .gap(px(5.))
            .when(selected, |this| this.bg(theme.selected))
            .when(!selected, |this| this.hover(|style| style.bg(theme.hover)));
        let content = match row {
            PathRow::Folder {
                path,
                label,
                depth,
                expanded,
                files,
            } => {
                let path = path.clone();
                base.pl(px(6.) + INDENT * *depth as f32)
                    .child(
                        Icon::new(if *expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(12.))
                        .text_color(theme.text_muted),
                    )
                    .child(
                        Icon::new(IconName::Folder)
                            .size(px(14.))
                            .text_color(theme.text_muted),
                    )
                    .child(div().truncate().text_color(theme.text).child(label.clone()))
                    .child(
                        div()
                            .text_color(theme.text_muted)
                            .child(files.len().to_string()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.selected_row = Some(index);
                        this.toggle_folder(section, &path, cx);
                    }))
                    .into_any_element()
            }
            PathRow::File {
                index: file,
                label,
                depth,
            } => {
                let change = &self.files[*file];
                let color = change_color(change.kind, theme);
                base.pl(px(6.) + INDENT * *depth as f32 + px(17.))
                    .child(file_icon(&change.path, px(14.), theme))
                    .child(
                        div()
                            .truncate()
                            .text_color(color)
                            .when(change.kind == ChangeKind::Deleted, |this| {
                                this.line_through()
                            })
                            .child(label.clone()),
                    )
                    .when_some(change.old_path.clone(), |this, old| {
                        this.child(
                            div()
                                .truncate()
                                .text_color(theme.text_muted)
                                .child(format!("← {old}")),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.selected_row = Some(index);
                            if event.click_count() >= 2 {
                                this.open_row(index, cx);
                            }
                            cx.emit(DetailsEvent::FileChosen);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.open_file_menu(index, event.position, window, cx)
                        }),
                    )
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .h(FILE_ROW_HEIGHT)
            .px(px(4.))
            .child(content)
            .into_any_element()
    }

    fn render_message(&self, info: &CommitInfo, times: &Times, theme: &Theme) -> AnyElement {
        let details = &info.details;
        let hash = details.id.to_hex().to_string();
        let author = fill(
            t().details_by,
            &[
                (
                    "name",
                    &format!("{} <{}>", details.author.name, details.author.email),
                ),
                ("date", &times.absolute(details.author.time)),
            ],
        );
        let committer = (details.committer.name != details.author.name
            || details.committer.email != details.author.email
            || details.committer.time != details.author.time)
            .then(|| {
                fill(
                    t().details_committed_by,
                    &[
                        ("name", &details.committer.name),
                        ("date", &times.absolute(details.committer.time)),
                    ],
                )
            });
        let branches = if info.branches.is_empty() {
            t().in_no_branch.to_owned()
        } else {
            let names: Vec<&str> = info
                .branches
                .iter()
                .take(8)
                .map(|label| label.name.as_ref())
                .collect();
            let mut names = names.join(", ");
            if info.branches.len() > 8 {
                names.push_str(", …");
            }
            fill(
                t().in_branches,
                &[("count", &info.branches.len()), ("names", &names)],
            )
        };
        let body = details.body().to_owned();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(details.subject().to_owned()),
            )
            .when(!body.is_empty(), |this| {
                this.child(
                    div()
                        .text_color(theme.text_secondary)
                        .whitespace_normal()
                        .child(body),
                )
            })
            .when(!info.labels.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(info.labels.iter().map(|label| {
                            let colors = match label.kind {
                                RefKind::Head => theme.label_head,
                                RefKind::Local if label.current => theme.label_head,
                                RefKind::Local => theme.label_branch,
                                RefKind::Remote => theme.label_remote,
                                RefKind::Tag => theme.label_tag,
                            };
                            Pill::new(label.name.clone(), colors).strong(label.current)
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(theme.mono_font.clone())
                                    .text_color(theme.text_secondary)
                                    .child(short_hash(&details.id, 10)),
                            )
                            .child(
                                Button::new("copy-hash")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Copy)
                                    .tooltip(t().copy_hash)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            hash.clone(),
                                        ))
                                    }),
                            )
                            .when(!info.repo_name.is_empty(), |this| {
                                this.child(div().child(info.repo_name.clone()))
                            })
                            .when_some(
                                info.signature.as_ref().and_then(|signature| {
                                    super::signatures::presentation(signature, theme).map(|shown| {
                                        (shown, super::signatures::description(signature, theme))
                                    })
                                }),
                                |this, ((icon, color, summary), description)| {
                                    this.child(
                                        div()
                                            .id("details-signature")
                                            .debug_selector(|| "details-signature".to_owned())
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_color(color)
                                            .child(Icon::new(icon).size(px(13.)))
                                            .child(summary)
                                            .tooltip(ui::Tooltip::text(description)),
                                    )
                                },
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "details-author".to_owned())
                            .child(author),
                    )
                    .when_some(committer, |this, committer| {
                        this.child(
                            div()
                                .debug_selector(|| "details-committer".to_owned())
                                .child(committer),
                        )
                    })
                    .child(branches),
            )
            .into_any_element()
    }
}

/// The settings that change what reading the chosen commits finds: whether a merge commit
/// lists its changes against each parent, and whether signatures are read.
fn reading_settings(cx: &App) -> (bool, bool) {
    let log = crate::settings::get(cx).log;
    (log.changes_from_parents, log.columns.signature)
}

/// The changes of a merge commit of its own: the files that differ from every parent, as
/// against the first. A file kept the same way against every parent keeps that kind; one
/// deleted against some parent counts as deleted, any other as modified.
pub fn combined_changes(against_parents: &[Vec<FileChange>]) -> Vec<FileChange> {
    let Some((first, others)) = against_parents.split_first() else {
        return Vec::new();
    };
    first
        .iter()
        .filter_map(|change| {
            let mut kinds = vec![change.kind];
            for other in others {
                kinds.push(other.iter().find(|file| file.path == change.path)?.kind);
            }
            let kind = if kinds.iter().all(|kind| *kind == change.kind) {
                change.kind
            } else if kinds.contains(&ChangeKind::Deleted) {
                ChangeKind::Deleted
            } else {
                ChangeKind::Modified
            };
            Some(FileChange {
                kind,
                ..change.clone()
            })
        })
        .collect()
}

fn load(
    keys: &[CommitKey],
    repos: &[Arc<vcs::Repo>],
    data: &LogData,
    by_parent: bool,
    with_signature: bool,
) -> anyhow::Result<Loaded> {
    if let [key] = keys {
        let gix = repos[key.repo].gix();
        let details = history::details(&gix, key.id)?;
        let origin = |parent: Option<ObjectId>| FileOrigin {
            repo: key.repo,
            commit: key.id,
            parent,
        };
        let mut files = Vec::new();
        let mut origins = Vec::new();
        let mut sections = Vec::new();
        let mut no_merge_changes = false;
        if details.parents.len() > 1 {
            let against: Vec<Vec<FileChange>> = (0..details.parents.len())
                .map(|parent| changes::of_commit(&gix, key.id, parent))
                .collect::<anyhow::Result<_>>()?;
            let combined = combined_changes(&against);
            no_merge_changes = combined.is_empty();
            origins.extend(std::iter::repeat_n(
                origin(details.parents.first().copied()),
                combined.len(),
            ));
            sections.push(Section {
                heading: None,
                files: 0..combined.len(),
            });
            files.extend(combined);
            if by_parent {
                for (parent, changes) in details.parents.iter().zip(against) {
                    if changes.is_empty() {
                        continue;
                    }
                    let subject = history::details(&gix, *parent)
                        .map(|parent| parent.subject().chars().take(50).collect::<String>())
                        .unwrap_or_default();
                    let start = files.len();
                    origins.extend(std::iter::repeat_n(origin(Some(*parent)), changes.len()));
                    files.extend(changes);
                    sections.push(Section {
                        heading: Some(
                            fill(
                                t().changes_to_parent,
                                &[("hash", &short_hash(parent, 8)), ("subject", &subject)],
                            )
                            .into(),
                        ),
                        files: start..files.len(),
                    });
                }
            }
        } else {
            files = changes::of_commit(&gix, key.id, 0)?;
            origins = vec![origin(details.parents.first().copied()); files.len()];
            sections.push(Section {
                heading: None,
                files: 0..files.len(),
            });
        }
        let signature = if with_signature {
            vcs::signature::read(
                &repos[key.repo],
                &[key.id],
                &vcs::command::Console::default(),
            )?
            .into_iter()
            .next()
            .map(|(_, signature)| signature)
        } else {
            None
        };
        let node = data.node_of(key.repo, &key.id);
        let labels = node
            .and_then(|node| data.labels.get(&node))
            .map(|labels| labels.to_vec())
            .unwrap_or_default();
        let branches = node
            .map(|node| data.containing_branches(node))
            .unwrap_or_default();
        let repo_name = if data.has_several_histories() {
            data.repos[key.repo].name.clone()
        } else {
            SharedString::default()
        };
        return Ok(Loaded {
            state: State::Single(Box::new(CommitInfo {
                repo: key.repo,
                repo_name,
                details,
                labels,
                branches,
                signature,
            })),
            files,
            origins,
            sections,
            no_merge_changes,
        });
    }
    let mut merged: Vec<(FileOrigin, FileChange)> = Vec::new();
    for key in keys {
        let gix = repos[key.repo].gix();
        let parent = gix
            .find_commit(key.id)?
            .parent_ids()
            .next()
            .map(|parent| parent.detach());
        let origin = FileOrigin {
            repo: key.repo,
            commit: key.id,
            parent,
        };
        for file in changes::of_commit(&gix, key.id, 0)? {
            if !merged.iter().any(|(known_origin, known)| {
                known_origin.repo == key.repo && known.path == file.path
            }) {
                merged.push((origin, file));
            }
        }
    }
    merged.sort_by(|a, b| (a.0.repo, &a.1.path).cmp(&(b.0.repo, &b.1.path)));
    let origins: Vec<FileOrigin> = merged.iter().map(|(origin, _)| *origin).collect();
    let files: Vec<FileChange> = merged.into_iter().map(|(_, file)| file).collect();
    Ok(Loaded {
        state: State::Multiple(keys.len()),
        sections: vec![Section {
            heading: None,
            files: 0..files.len(),
        }],
        files,
        origins,
        no_merge_changes: false,
    })
}

impl Render for DetailsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let placeholder = |text: String| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .px(px(16.))
                .text_color(theme.text_muted)
                .child(text)
                .into_any_element()
        };
        let message = match &self.state {
            State::Empty => return placeholder(t().select_commit.to_owned()),
            State::Loading if self.files.is_empty() => return placeholder(t().loading.to_owned()),
            State::Failed(error) => return placeholder(error.clone()),
            State::Loading => None,
            State::Single(info) => Some(self.render_message(info, &Times::current(cx), &theme)),
            State::Multiple(count) => Some(
                div()
                    .p(px(14.))
                    .text_color(theme.text_secondary)
                    .child(fill(t().commits_selected, &[("count", count)]))
                    .into_any_element(),
            ),
        };

        let view = cx.entity();
        let resize_view = view.clone();
        let measure_view = view.clone();
        let files_height: Length = match self.files_height {
            Some(height) => height.into(),
            None => relative(FILES_SHARE).into(),
        };
        let handle = ui::splitter(
            "details-splitter",
            gpui::Axis::Vertical,
            window,
            cx,
            move |_, cx| {
                view.update(cx, |this, _| {
                    this.resize_from = this.files_height.unwrap_or(this.panel_height * FILES_SHARE)
                })
            },
            move |delta, _, cx| {
                resize_view.update(cx, |this, cx| {
                    this.files_height = Some((this.resize_from + delta).max(MIN_AREA));
                    cx.notify();
                })
            },
        );
        let file_count = self.files.len();
        let row_count = self.rows.len();
        let mut context = KeyContext::default();
        context.add("List");
        let theme_for_rows = theme.clone();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        measure_view.update(cx, |this, _| this.panel_height = bounds.size.height)
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .flex_none()
                    .h(files_height)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(30.))
                            .px(px(12.))
                            .gap(px(6.))
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(fill(t().files_changed, &[("count", &file_count)])),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .key_context(context)
                            .track_focus(&self.focus_handle)
                            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                                this.move_selection(1, cx)
                            }))
                            .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                                this.move_selection(-1, cx)
                            }))
                            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| {
                                if let Some(row) = this.selected_row {
                                    this.open_row(row, cx);
                                }
                            }))
                            .child(
                                uniform_list(
                                    "file-rows",
                                    row_count,
                                    cx.processor(
                                        move |this, range: std::ops::Range<usize>, _, cx| {
                                            range
                                                .map(|index| {
                                                    this.render_file_row(index, &theme_for_rows, cx)
                                                })
                                                .collect::<Vec<_>>()
                                        },
                                    ),
                                )
                                .track_scroll(&self.files_scroll)
                                .size_full(),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(1.))
                    .bg(theme.border)
                    .child(handle),
            )
            .child(
                div()
                    .id("details-message")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.message_scroll)
                    .children(message),
            )
            .children(self.popup.as_ref().map(|popup| popup.render()))
            .into_any_element()
    }
}
