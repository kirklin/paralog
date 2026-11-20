use std::collections::VecDeque;
use std::ops::Range;

use gpui::{
    AnyElement, App, AppContext as _, Axis, ClickEvent, ClipboardItem, Context, DismissEvent,
    Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding, KeyContext,
    MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollStrategy, SharedString, Subscription,
    Task, UniformListScrollHandle, WeakEntity, Window, actions, div, prelude::*, px, uniform_list,
};
use rustc_hash::FxHashSet;
use ui::{
    ActiveTheme, Button, CheckState, Checkbox, Icon, IconName, InputField, Menu, Popup, TextInput,
    Theme,
};
use vcs::commit::CommitOptions;
use vcs::status::{LocalChange, StageChange, StatusKind};

use super::check_dialog::CommitDecision;
use super::checks::{self, CommitProblem, CommittedFile};
use super::commit::{self, CommitPlan, PlanError};
use super::lists;
use super::model::{FileKey, Inclusion, LocalChanges, LocalChangesEvent};
use crate::commands::Command;
use crate::diff::view::{DiffView, DiffViewEvent};
use crate::diff::{DiffRequest, Source};
use crate::file_history::FileCommand;
use crate::file_icon::file_icon;
use crate::history::HistoryCommand;
use crate::i18n::{fill, t};
use crate::path_tree::{self, PathRow};
use crate::project::{Project, ProjectEvent};
use crate::remote::RemoteCommand;
use crate::settings::{ProjectState, RECENT_MESSAGES};
use crate::stash::StashCommand;

actions!(
    commit_panel,
    [CommitChanges, ShowDiff, RollbackChanges, MoveToChangelist]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-enter", CommitChanges, Some("CommitPanel")),
        KeyBinding::new("cmd-d", ShowDiff, Some("CommitPanel")),
        KeyBinding::new("alt-cmd-z", RollbackChanges, Some("CommitPanel")),
        KeyBinding::new("f6", MoveToChangelist, Some("CommitPanel")),
    ]);
}

/// The folders of the repositories of `project` from its folder, by repository; empty for a
/// repository at the project's folder or around it, as when a folder inside a repository is
/// opened.
pub fn repo_folders(project: &Project) -> Vec<String> {
    project
        .repos()
        .iter()
        .map(|state| {
            state
                .repo
                .root()
                .strip_prefix(project.root())
                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default()
        })
        .collect()
}

/// What the user asked of the changelists that needs a dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangelistRequest {
    /// Asks for the name of a new list, then moves `files` into it.
    New {
        files: Vec<FileKey>,
    },
    Rename(u32),
    /// Asks before deleting the list.
    Remove(u32),
    /// Asks which list to move the files to.
    Move(Vec<FileKey>),
}

const ROW_HEIGHT: Pixels = px(24.);
const INDENT: Pixels = px(14.);
/// How wide the list of changes is beside the difference of the chosen file, until the user
/// drags it wider or narrower.
pub const CHANGES_WIDTH: Pixels = px(420.);

/// The parts of the list of changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// The tracked changes of a changelist, by its id.
    Changes(u32),
    /// With the staging area: what the index holds that `HEAD` doesn't.
    Staged,
    /// With the staging area: what the working tree holds that the index doesn't.
    Unstaged,
    /// With the staging area: files in conflict.
    Unmerged,
    Unversioned,
    Ignored,
}

/// A file in the list: a tracked change, a staged or unstaged change, an untracked file or
/// an ignored path.
#[derive(Clone, Debug)]
pub struct Entry {
    pub group: Group,
    pub key: FileKey,
    pub change: Option<LocalChange>,
    /// The staged or unstaged change, in those groups.
    pub stage: Option<StageChange>,
}

impl Entry {
    /// The path without the slash that marks ignored folders.
    fn path(&self) -> &str {
        self.key.path.trim_end_matches('/')
    }
}

/// What a row stands for, kept across rebuilds of the tree.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowId {
    Group(Group),
    Repo(Group, usize),
    Folder {
        group: Group,
        repo: Option<usize>,
        path: String,
    },
    File(Group, FileKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowKind {
    Group,
    Repo,
    Folder,
    File,
}

#[derive(Clone, Debug)]
struct Row {
    id: RowId,
    kind: RowKind,
    depth: usize,
    label: SharedString,
    /// Where the file is, for files listed without their folders.
    hint: Option<SharedString>,
    /// The entries the row holds; a file row holds itself.
    entries: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitPanelEvent {
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    /// The user asked to roll these changes back: to `HEAD`, or to the index when
    /// `unstaged`.
    Rollback {
        files: Vec<(usize, LocalChange)>,
        unstaged: bool,
    },
    /// Something to run next, such as pushing what was just committed.
    Command(Command),
    Changelist(ChangelistRequest),
    /// Something the user asked of the difference beside the list failed.
    Failed {
        title: SharedString,
        error: String,
    },
    /// Asks about `problem` before committing; the answer goes to
    /// [`CommitPanel::answer_problem`] with `turn`.
    CommitProblem {
        problem: CommitProblem,
        turn: u64,
    },
}

/// A commit that is running and what to do once it is made.
struct PendingCommit {
    id: u64,
    message: String,
    /// The repositories to push afterwards, when the user asked to.
    push: Option<Vec<usize>>,
}

/// What a commit takes, worked out before its checks.
enum Prepared {
    /// The files and hunks chosen in the list.
    Chosen {
        plan: CommitPlan,
        options: CommitOptions,
    },
    /// What the index of each of `repos` holds, every tracked change staged first when
    /// `all_tracked`.
    Staged {
        repos: Vec<usize>,
        all_tracked: bool,
        count: usize,
        options: CommitOptions,
    },
}

/// A commit waiting for its checks, or for answers about what they found.
struct PreparedCommit {
    kind: Prepared,
    message: String,
    push: Option<Vec<usize>>,
    /// What is left to ask about, first first.
    problems: VecDeque<CommitProblem>,
    /// The repository from which to set `core.autocrlf` before committing.
    fix_crlf_in: Option<usize>,
    /// Counts the questions asked, so that an answer goes to the question it is for.
    turn: u64,
}

/// The local changes tab: the changes of the working trees as a tree with boxes to choose what
/// to commit, the commit message and the commit button, and the difference of the chosen file
/// beside them.
pub struct CommitPanel {
    project: Entity<Project>,
    changes: Entity<LocalChanges>,
    entries: Vec<Entry>,
    rows: Vec<Row>,
    collapsed: FxHashSet<RowId>,
    selected: FxHashSet<RowId>,
    anchor: Option<RowId>,
    cursor: Option<RowId>,
    by_directory: bool,
    by_repository: bool,
    scroll: UniformListScrollHandle,
    tree_focus: FocusHandle,
    message: Entity<TextInput>,
    message_height: Pixels,
    resize_from: Pixels,
    amend: bool,
    /// The message there was before amending filled in the last commit's.
    message_before_amend: Option<(SharedString, SharedString)>,
    author: Entity<TextInput>,
    sign_off: bool,
    run_hooks: bool,
    /// The messages of earlier commits, most recent first.
    history: Vec<String>,
    /// The message as last kept for the next time the project opens.
    draft: String,
    error: Option<SharedString>,
    /// The commit running now and its message.
    pending: Option<PendingCommit>,
    /// The commit waiting for its checks, or for answers about them.
    checking: Option<PreparedCommit>,
    _checks: Option<Task<()>>,
    /// The difference of the chosen file, beside the list.
    preview: Entity<DiffView>,
    preview_open: bool,
    /// How wide the list is while the difference shows beside it.
    width: Pixels,
    width_from: Pixels,
    /// Whether the list shows the staging area in place of changelists.
    staging: bool,
    /// With the staging area, the repositories whose staged changes the next commit leaves
    /// out.
    excluded_repos: FxHashSet<usize>,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CommitPanelEvent> for CommitPanel {}

impl Focusable for CommitPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CommitPanel {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let changes = project.read(cx).changes().clone();
        let saved = crate::settings::project(cx, project.read(cx).root());
        let message = cx.new(|cx| {
            let mut input = TextInput::new(window, cx)
                .multiline()
                .with_placeholder(t().commit_message_placeholder);
            input.set_text(saved.draft.clone(), cx);
            input
        });
        let author =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().author_placeholder));
        let folders = repo_folders(project.read(cx));
        if let Some(kept) = lists::from_saved(&saved.changelists, &folders) {
            changes.update(cx, |changes, cx| changes.restore_changelists(kept, cx));
        }
        let preview = cx.new(|cx| DiffView::new(project.clone(), cx));
        let subscriptions = vec![
            cx.subscribe(&preview, |this, _, event: &DiffViewEvent, cx| match event {
                DiffViewEvent::FileChanged(index) => this.follow_preview(*index, cx),
                DiffViewEvent::Failed { title, error } => cx.emit(CommitPanelEvent::Failed {
                    title: title.clone(),
                    error: error.clone(),
                }),
            }),
            cx.subscribe(
                &changes,
                |this, _, event: &LocalChangesEvent, cx| match event {
                    LocalChangesEvent::StatusChanged => this.rebuild(cx),
                    LocalChangesEvent::InclusionChanged => {
                        this.error = None;
                        cx.notify()
                    }
                    LocalChangesEvent::ChangelistsChanged => {
                        this.keep_changelists(cx);
                        this.rebuild(cx);
                    }
                    // The workspace asks what becomes of them.
                    LocalChangesEvent::ListsEmptied(_) => {}
                },
            ),
            cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
                if let ProjectEvent::OperationFinished { id, result, .. } = event {
                    this.operation_finished(*id, result.is_ok(), cx);
                }
            }),
            cx.observe(&message, |this, _, cx| {
                if this.error.is_some() {
                    this.error = None;
                    cx.notify();
                }
                this.keep_draft(cx);
            }),
            cx.observe_global::<crate::settings::SettingsStore>(|this, cx| {
                let staging = crate::settings::get(cx).commit.staging_area;
                if staging != this.staging {
                    this.staging = staging;
                    this.selected.clear();
                    this.cursor = None;
                    this.anchor = None;
                    this.error = None;
                    this.rebuild(cx);
                } else {
                    cx.notify();
                }
            }),
        ];
        let mut collapsed = FxHashSet::default();
        collapsed.insert(RowId::Group(Group::Unversioned));
        collapsed.insert(RowId::Group(Group::Ignored));
        let mut panel = Self {
            project,
            changes,
            entries: Vec::new(),
            rows: Vec::new(),
            collapsed,
            selected: FxHashSet::default(),
            anchor: None,
            cursor: None,
            by_directory: true,
            by_repository: true,
            scroll: UniformListScrollHandle::new(),
            tree_focus: cx.focus_handle(),
            message,
            message_height: px(96.),
            resize_from: px(0.),
            amend: false,
            message_before_amend: None,
            author,
            sign_off: false,
            run_hooks: true,
            history: saved.messages,
            draft: saved.draft,
            error: None,
            pending: None,
            checking: None,
            _checks: None,
            preview,
            preview_open: saved.layout.diff_preview,
            width: px(saved.layout.changes_width),
            width_from: px(saved.layout.changes_width),
            staging: crate::settings::get(cx).commit.staging_area,
            excluded_repos: FxHashSet::default(),
            popup: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        panel.rebuild(cx);
        panel
    }

    /// The difference shown beside the list.
    pub fn preview(&self) -> &Entity<DiffView> {
        &self.preview
    }

    pub fn is_preview_open(&self) -> bool {
        self.preview_open
    }

    /// Where the keyboard goes when the tab shows: the list of changes.
    pub fn tree_focus_handle(&self) -> FocusHandle {
        self.tree_focus.clone()
    }

    /// The tracked changes and untracked files, which can be compared; ignored paths can't.
    fn comparable(&self) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|index| self.entries[*index].group != Group::Ignored)
            .collect()
    }

    /// The entry the difference beside the list is for: the first of the row with the cursor,
    /// or of the chosen rows.
    fn previewed_entry(&self) -> Option<usize> {
        self.cursor
            .as_ref()
            .and_then(|id| self.row_index(id))
            .and_then(|row| self.rows[row].entries.first().copied())
            .or_else(|| self.selected_entries().first().copied())
    }

    /// Shows the chosen file beside the list, the other changes a step away, keeping what
    /// shows when it is still the same comparison.
    fn update_preview(&mut self, cx: &mut Context<Self>) {
        if !self.preview_open {
            return;
        }
        let comparable = self.comparable();
        let shown = self
            .previewed_entry()
            .and_then(|entry| comparable.iter().position(|candidate| *candidate == entry));
        let Some(index) = shown else {
            self.preview.update(cx, |preview, cx| preview.clear(cx));
            return;
        };
        let requests = comparable
            .iter()
            .map(|entry| self.request_for(&self.entries[*entry]))
            .collect();
        self.preview
            .update(cx, |preview, cx| preview.retarget(requests, index, cx));
    }

    /// Chooses the file the difference beside the list moved to.
    fn follow_preview(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.comparable().get(index).copied() {
            self.choose_entry(entry, cx);
        }
    }

    /// Chooses the row of entry `entry`, opening the folders it is in.
    pub fn choose_entry(&mut self, entry: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(entry) else {
            return;
        };
        let id = RowId::File(entry.group, entry.key.clone());
        let repo = entry.key.repo;
        let path = entry.path().to_owned();
        // Folders of a list without repository rows start at the project's folder.
        let prefix = repo_folders(self.project.read(cx))
            .get(repo)
            .cloned()
            .unwrap_or_default();
        let from_project = if prefix.is_empty() {
            path.clone()
        } else {
            format!("{prefix}/{path}")
        };
        self.collapsed.retain(|collapsed| match collapsed {
            RowId::Group(group) | RowId::Repo(group, _) if *group == entry.group => false,
            RowId::Folder {
                group,
                repo: folder_repo,
                path: folder,
            } if *group == entry.group => {
                let file = match folder_repo {
                    Some(folder_repo) if *folder_repo == repo => Some(path.as_str()),
                    Some(_) => None,
                    None => Some(from_project.as_str()),
                };
                !file.is_some_and(|file| {
                    file.strip_prefix(folder.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
                })
            }
            _ => true,
        });
        self.rebuild_rows(cx);
        if let Some(row) = self.row_index(&id) {
            self.select(row, false, false, cx);
        }
    }

    /// Shows or hides the difference beside the list.
    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_open = !self.preview_open;
        if self.preview_open {
            self.update_preview(cx);
        } else {
            self.preview.update(cx, |preview, cx| preview.clear(cx));
        }
        self.save_layout(false, cx);
        cx.notify();
    }

    /// Keeps whether the difference shows beside the list and how wide the list is for the
    /// next time the project opens, at once or, while the list is being dragged, once it rests.
    fn save_layout(&self, resizing: bool, cx: &mut Context<Self>) {
        let root = self.project.read(cx).root().to_path_buf();
        let open = self.preview_open;
        let width = self.width;
        let change = move |state: &mut ProjectState| {
            state.layout.diff_preview = open;
            state.layout.changes_width = width.into();
        };
        if resizing {
            crate::settings::update_project_soon(cx, &root, change);
        } else {
            crate::settings::update_project(cx, &root, change);
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn message(&self) -> &Entity<TextInput> {
        &self.message
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The row the cursor is on.
    pub fn cursor_row(&self) -> Option<usize> {
        self.cursor.as_ref().and_then(|id| self.row_index(id))
    }

    /// The label of each row and how deep it sits, top to bottom.
    pub fn row_labels(&self) -> Vec<(usize, String)> {
        self.rows
            .iter()
            .map(|row| (row.depth, row.label.to_string()))
            .collect()
    }

    pub fn is_amending(&self) -> bool {
        self.amend
    }

    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// The menu open over the panel, when one is.
    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref()?.view::<Menu>()
    }

    /// Keeps the message being written for the next time the project opens.
    fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let text = self.message.read(cx).text().to_string();
        if text == self.draft {
            return;
        }
        self.draft = text.clone();
        let root = self.project.read(cx).root().to_path_buf();
        crate::settings::update_project_soon(cx, &root, move |state| state.draft = text);
    }

    /// Keeps the changelists for the next time the project opens, once they rest.
    fn keep_changelists(&mut self, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        let root = project.root().to_path_buf();
        let saved = lists::to_saved(self.changes.read(cx).changelists(), &repo_folders(project));
        crate::settings::update_project_soon(cx, &root, move |state| state.changelists = saved);
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let changes = self.changes.read(cx);
        let lists = changes.changelists();
        let mut entries = Vec::new();
        let plain = |group: Group, repo: usize, path: &str| Entry {
            group,
            key: FileKey::new(repo, path),
            change: None,
            stage: None,
        };
        if self.staging {
            for (repo, status) in changes.statuses().iter().enumerate() {
                for (group, list) in [
                    (Group::Staged, &status.staged),
                    (Group::Unstaged, &status.unstaged),
                ] {
                    for change in list {
                        entries.push(Entry {
                            stage: Some(change.clone()),
                            ..plain(group, repo, &change.path)
                        });
                    }
                }
                for change in &status.changes {
                    if change.kind == StatusKind::Conflicted {
                        entries.push(Entry {
                            change: Some(change.clone()),
                            ..plain(Group::Unmerged, repo, &change.path)
                        });
                    }
                }
            }
        } else {
            for (repo, status) in changes.statuses().iter().enumerate() {
                for change in &status.changes {
                    let key = FileKey::new(repo, change.path.clone());
                    entries.push(Entry {
                        change: Some(change.clone()),
                        ..plain(Group::Changes(lists.list_of(&key)), repo, &change.path)
                    });
                }
            }
        }
        for (repo, status) in changes.statuses().iter().enumerate() {
            for path in &status.untracked {
                entries.push(plain(Group::Unversioned, repo, path));
            }
        }
        if changes.shows_ignored() {
            for (repo, status) in changes.statuses().iter().enumerate() {
                for path in &status.ignored {
                    entries.push(plain(Group::Ignored, repo, path));
                }
            }
        }
        let staged_repos: FxHashSet<usize> = entries
            .iter()
            .filter(|entry| entry.group == Group::Staged)
            .map(|entry| entry.key.repo)
            .collect();
        self.excluded_repos
            .retain(|repo| staged_repos.contains(repo));
        self.entries = entries;
        self.rebuild_rows(cx);
    }

    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let project = self.project.read(cx);
        let root = project.root().to_path_buf();
        let repos: Vec<(String, String)> = project
            .repos()
            .iter()
            .map(|state| {
                let prefix = state
                    .repo
                    .root()
                    .strip_prefix(&root)
                    .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                (state.repo.name().to_owned(), prefix)
            })
            .collect();
        let by_repository = self.by_repository && repos.len() > 1;
        let changelists = self.changes.read(cx).changelists().clone();
        // With more than one changelist, each shows, empty or not, for files to move into.
        let sorting = !self.staging && changelists.lists().len() > 1;
        let tracked: Vec<(Group, SharedString)> = if self.staging {
            vec![
                (Group::Staged, t().staged_group.into()),
                (Group::Unstaged, t().unstaged_group.into()),
                (Group::Unmerged, t().unmerged_group.into()),
            ]
        } else {
            changelists
                .lists()
                .iter()
                .map(|list| {
                    (
                        Group::Changes(list.id),
                        SharedString::from(list.name.clone()),
                    )
                })
                .collect()
        };
        let groups = tracked.into_iter().chain([
            (Group::Unversioned, t().unversioned_group.into()),
            (Group::Ignored, t().ignored_group.into()),
        ]);
        let mut rows = Vec::new();
        for (group, label) in groups {
            let members: Vec<usize> = (0..self.entries.len())
                .filter(|index| self.entries[*index].group == group)
                .collect();
            let kept = sorting && matches!(group, Group::Changes(_));
            if members.is_empty() && !kept {
                continue;
            }
            let id = RowId::Group(group);
            rows.push(Row {
                id: id.clone(),
                kind: RowKind::Group,
                depth: 0,
                label,
                hint: None,
                entries: members.clone(),
            });
            if self.collapsed.contains(&id) {
                continue;
            }
            let partitions: Vec<(Option<usize>, Vec<usize>)> = if by_repository {
                (0..repos.len())
                    .map(|repo| {
                        let files: Vec<usize> = members
                            .iter()
                            .copied()
                            .filter(|index| self.entries[*index].key.repo == repo)
                            .collect();
                        (Some(repo), files)
                    })
                    .filter(|(_, files)| !files.is_empty())
                    .collect()
            } else {
                vec![(None, members)]
            };
            for (repo, files) in partitions {
                let mut depth = 1;
                if let Some(repo) = repo {
                    let id = RowId::Repo(group, repo);
                    rows.push(Row {
                        id: id.clone(),
                        kind: RowKind::Repo,
                        depth: 1,
                        label: repos[repo].0.clone().into(),
                        hint: None,
                        entries: files.clone(),
                    });
                    if self.collapsed.contains(&id) {
                        continue;
                    }
                    depth = 2;
                }
                let display = |entry: &Entry| -> String {
                    let prefix = &repos[entry.key.repo].1;
                    if repo.is_some() || prefix.is_empty() {
                        entry.path().to_owned()
                    } else {
                        format!("{prefix}/{}", entry.path())
                    }
                };
                if self.by_directory {
                    let paths: Vec<String> = files
                        .iter()
                        .map(|index| display(&self.entries[*index]))
                        .collect();
                    let collapsed: FxHashSet<String> = self
                        .collapsed
                        .iter()
                        .filter_map(|id| match id {
                            RowId::Folder {
                                group: folder_group,
                                repo: folder_repo,
                                path,
                            } if *folder_group == group && *folder_repo == repo => {
                                Some(path.clone())
                            }
                            _ => None,
                        })
                        .collect();
                    for row in path_tree::build(paths.iter().map(String::as_str), &collapsed) {
                        match row {
                            PathRow::Folder {
                                path,
                                label,
                                depth: inner,
                                files: inside,
                                ..
                            } => rows.push(Row {
                                id: RowId::Folder { group, repo, path },
                                kind: RowKind::Folder,
                                depth: depth + inner,
                                label: label.into(),
                                hint: None,
                                entries: inside.iter().map(|index| files[*index]).collect(),
                            }),
                            PathRow::File {
                                index,
                                label,
                                depth: inner,
                            } => {
                                let entry = files[index];
                                rows.push(Row {
                                    id: RowId::File(group, self.entries[entry].key.clone()),
                                    kind: RowKind::File,
                                    depth: depth + inner,
                                    label: label.into(),
                                    hint: None,
                                    entries: vec![entry],
                                });
                            }
                        }
                    }
                } else {
                    let mut sorted = files.clone();
                    sorted.sort_by(|a, b| {
                        let name = |index: &usize| {
                            let path = self.entries[*index].path();
                            path.rsplit('/').next().unwrap_or(path).to_lowercase()
                        };
                        name(a).cmp(&name(b))
                    });
                    for entry in sorted {
                        let path = display(&self.entries[entry]);
                        let (folder, name) = match path.rsplit_once('/') {
                            Some((folder, name)) => (Some(folder.to_owned()), name.to_owned()),
                            None => (None, path.clone()),
                        };
                        rows.push(Row {
                            id: RowId::File(group, self.entries[entry].key.clone()),
                            kind: RowKind::File,
                            depth,
                            label: name.into(),
                            hint: folder.map(SharedString::from),
                            entries: vec![entry],
                        });
                    }
                }
            }
        }
        self.rows = rows;
        let ids: FxHashSet<&RowId> = self.rows.iter().map(|row| &row.id).collect();
        self.selected.retain(|id| ids.contains(id));
        if self.cursor.as_ref().is_some_and(|id| !ids.contains(id)) {
            self.cursor = None;
        }
        if self.anchor.as_ref().is_some_and(|id| !ids.contains(id)) {
            self.anchor = None;
        }
        self.update_preview(cx);
        cx.notify();
    }

    fn row_index(&self, id: &RowId) -> Option<usize> {
        self.rows.iter().position(|row| row.id == *id)
    }

    /// Whether the row's box is checked, partly checked or empty; ignored paths have none.
    /// With the staging area only the repositories of staged changes have one, which chooses
    /// whether the commit takes them.
    fn check_state(&self, row: &Row, changes: &LocalChanges) -> Option<CheckState> {
        if self.staging {
            return match row.id {
                RowId::Repo(Group::Staged, repo) => {
                    Some(CheckState::from_bool(!self.excluded_repos.contains(&repo)))
                }
                _ => None,
            };
        }
        let mut total = 0;
        let mut included = 0;
        let mut partial = false;
        for index in &row.entries {
            let entry = &self.entries[*index];
            match entry.group {
                Group::Changes(_) => {
                    total += 1;
                    match changes.inclusion(&entry.key) {
                        Inclusion::Whole => included += 1,
                        Inclusion::Partial => partial = true,
                        Inclusion::Excluded => {}
                    }
                }
                Group::Unversioned => {
                    total += 1;
                    if changes.is_added(&entry.key) {
                        included += 1;
                    }
                }
                Group::Staged | Group::Unstaged | Group::Unmerged | Group::Ignored => {}
            }
        }
        if total == 0 {
            return None;
        }
        Some(if partial {
            CheckState::Mixed
        } else {
            CheckState::from_counts(included, total)
        })
    }

    /// Checks the files of `rows` unless they all are, in which case it clears them. With the
    /// staging area, puts the repositories among `rows` into the commit or takes them out.
    fn toggle_rows(&mut self, rows: &[usize], cx: &mut Context<Self>) {
        if self.staging {
            let repos: Vec<usize> = rows
                .iter()
                .filter_map(|row| match self.rows.get(*row)?.id {
                    RowId::Repo(Group::Staged, repo) => Some(repo),
                    _ => None,
                })
                .collect();
            if repos.is_empty() {
                return;
            }
            let include = repos.iter().any(|repo| self.excluded_repos.contains(repo));
            for repo in repos {
                if include {
                    self.excluded_repos.remove(&repo);
                } else {
                    self.excluded_repos.insert(repo);
                }
            }
            self.error = None;
            cx.notify();
            return;
        }
        let changes = self.changes.read(cx);
        let mut keys: Vec<FileKey> = Vec::new();
        let mut all_checked = true;
        for row in rows {
            let Some(row) = self.rows.get(*row) else {
                continue;
            };
            if self.check_state(row, changes) != Some(CheckState::Checked) {
                all_checked = false;
            }
            for index in &row.entries {
                let entry = &self.entries[*index];
                if entry.group != Group::Ignored && !keys.contains(&entry.key) {
                    keys.push(entry.key.clone());
                }
            }
        }
        if keys.is_empty() {
            return;
        }
        self.changes.update(cx, |changes, cx| {
            changes.set_included(&keys, !all_checked, cx)
        });
    }

    fn selected_rows(&self) -> Vec<usize> {
        let mut rows: Vec<usize> = self
            .selected
            .iter()
            .filter_map(|id| self.row_index(id))
            .collect();
        rows.sort_unstable();
        rows
    }

    /// The entries of the selected rows, each once, in list order.
    fn selected_entries(&self) -> Vec<usize> {
        let mut entries: Vec<usize> = self
            .selected_rows()
            .into_iter()
            .flat_map(|row| self.rows[row].entries.clone())
            .collect();
        entries.sort_unstable();
        entries.dedup();
        entries
    }

    fn select(&mut self, row: usize, extend: bool, toggle: bool, cx: &mut Context<Self>) {
        let Some(id) = self.rows.get(row).map(|row| row.id.clone()) else {
            return;
        };
        if toggle {
            if !self.selected.remove(&id) {
                self.selected.insert(id.clone());
            }
            self.anchor = Some(id.clone());
        } else if extend
            && let Some(anchor) = self.anchor.as_ref().and_then(|id| self.row_index(id))
        {
            let (start, end) = if anchor <= row {
                (anchor, row)
            } else {
                (row, anchor)
            };
            self.selected = self.rows[start..=end]
                .iter()
                .map(|row| row.id.clone())
                .collect();
        } else {
            self.selected = [id.clone()].into_iter().collect();
            self.anchor = Some(id.clone());
        }
        self.cursor = Some(id);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        self.update_preview(cx);
        cx.notify();
    }

    fn move_cursor(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let current = self.cursor.as_ref().and_then(|id| self.row_index(id));
        let next = match current {
            Some(row) => (row as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.select(next, extend, false, cx);
    }

    fn set_collapsed(&mut self, id: RowId, collapsed: bool, cx: &mut Context<Self>) {
        if collapsed {
            self.collapsed.insert(id);
        } else {
            self.collapsed.remove(&id);
        }
        self.rebuild_rows(cx);
    }

    fn toggle_expanded(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(row) else {
            return;
        };
        if row.kind == RowKind::File {
            return;
        }
        let id = row.id.clone();
        let collapsed = !self.collapsed.contains(&id);
        self.set_collapsed(id, collapsed, cx);
    }

    fn collapse_or_parent(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.cursor.as_ref().and_then(|id| self.row_index(id)) else {
            return;
        };
        let current = &self.rows[row];
        if current.kind != RowKind::File && !self.collapsed.contains(&current.id) {
            let id = current.id.clone();
            self.set_collapsed(id, true, cx);
            return;
        }
        let depth = current.depth;
        if let Some(parent) = (0..row)
            .rev()
            .find(|candidate| self.rows[*candidate].depth < depth)
        {
            self.select(parent, false, false, cx);
        }
    }

    fn expand_or_child(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.cursor.as_ref().and_then(|id| self.row_index(id)) else {
            return;
        };
        let current = &self.rows[row];
        if current.kind == RowKind::File {
            return;
        }
        if self.collapsed.contains(&current.id) {
            let id = current.id.clone();
            self.set_collapsed(id, false, cx);
        } else if row + 1 < self.rows.len() {
            self.select(row + 1, false, false, cx);
        }
    }

    pub fn set_all_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if expanded {
            self.collapsed.clear();
        } else {
            for row in &self.rows {
                if row.kind != RowKind::File {
                    self.collapsed.insert(row.id.clone());
                }
            }
        }
        self.rebuild_rows(cx);
    }

    fn set_grouping(&mut self, by_directory: bool, by_repository: bool, cx: &mut Context<Self>) {
        self.by_directory = by_directory;
        self.by_repository = by_repository;
        self.rebuild_rows(cx);
    }

    fn request_for(&self, entry: &Entry) -> DiffRequest {
        if let Some(change) = &entry.stage {
            let staged = entry.group == Group::Staged;
            let deleted = change.kind == StatusKind::Deleted;
            let (old, new, old_label, new_label) = if staged {
                (
                    change
                        .base
                        .map_or(Source::Empty, |base| Source::Blob(base.id)),
                    if deleted {
                        Source::Empty
                    } else {
                        Source::Index
                    },
                    SharedString::from("HEAD"),
                    SharedString::from(t().staged_version),
                )
            } else {
                (
                    Source::Index,
                    if deleted {
                        Source::Empty
                    } else {
                        Source::Worktree
                    },
                    t().staged_version.into(),
                    t().working_tree.into(),
                )
            };
            return DiffRequest {
                repo: entry.key.repo,
                path: entry.key.path.clone(),
                old_path: change
                    .old_path
                    .clone()
                    .unwrap_or_else(|| entry.key.path.clone()),
                old,
                new,
                old_label,
                new_label,
            };
        }
        let (old, new) = match &entry.change {
            Some(change) => (
                Source::Head,
                if change.kind == StatusKind::Deleted {
                    Source::Empty
                } else {
                    Source::Worktree
                },
            ),
            None => (Source::Empty, Source::Worktree),
        };
        DiffRequest {
            repo: entry.key.repo,
            path: entry.key.path.clone(),
            old_path: entry
                .change
                .as_ref()
                .and_then(|change| change.old_path.clone())
                .unwrap_or_else(|| entry.key.path.clone()),
            old,
            new,
            old_label: "HEAD".into(),
            new_label: t().working_tree.into(),
        }
    }

    /// Asks to compare entry `entry` with `HEAD`, the other changes a step away.
    pub fn open_diff(&mut self, entry: usize, cx: &mut Context<Self>) {
        // A file in conflict opens where its sides are put together.
        if let Some(Entry {
            key,
            change: Some(change),
            ..
        }) = self.entries.get(entry)
            && change.kind == StatusKind::Conflicted
        {
            cx.emit(CommitPanelEvent::Command(
                HistoryCommand::MergeFile {
                    repo: key.repo,
                    path: key.path.clone(),
                }
                .into(),
            ));
            return;
        }
        let comparable = self.comparable();
        let Some(index) = comparable.iter().position(|candidate| *candidate == entry) else {
            return;
        };
        let requests = comparable
            .iter()
            .map(|index| self.request_for(&self.entries[*index]))
            .collect();
        cx.emit(CommitPanelEvent::OpenDiff { requests, index });
    }

    fn show_diff(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.previewed_entry() {
            self.open_diff(entry, cx);
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.cursor.as_ref().and_then(|id| self.row_index(id)) else {
            return;
        };
        if self.rows[row].kind == RowKind::File {
            let entry = self.rows[row].entries[0];
            self.open_diff(entry, cx);
        } else {
            self.toggle_expanded(row, cx);
        }
    }

    /// Asks to roll back the tracked changes among `entries`; with the staging area, their
    /// unstaged changes.
    fn rollback(&mut self, entries: &[usize], cx: &mut Context<Self>) {
        if self.staging {
            let files = self.unstaged(entries);
            if !files.is_empty() {
                cx.emit(CommitPanelEvent::Rollback {
                    files,
                    unstaged: true,
                });
            }
            return;
        }
        let files: Vec<(usize, LocalChange)> = entries
            .iter()
            .filter_map(|index| {
                let entry = &self.entries[*index];
                entry.change.clone().map(|change| (entry.key.repo, change))
            })
            .collect();
        if !files.is_empty() {
            cx.emit(CommitPanelEvent::Rollback {
                files,
                unstaged: false,
            });
        }
    }

    /// The tracked changes among `entries`, which changelists hold.
    fn movable(&self, entries: &[usize]) -> Vec<FileKey> {
        entries
            .iter()
            .map(|index| &self.entries[*index])
            .filter(|entry| matches!(entry.group, Group::Changes(_)))
            .map(|entry| entry.key.clone())
            .collect()
    }

    /// Asks which changelist the chosen changes go to.
    fn move_selected(&mut self, cx: &mut Context<Self>) {
        let files = self.movable(&self.selected_entries());
        if !files.is_empty() {
            cx.emit(CommitPanelEvent::Changelist(ChangelistRequest::Move(files)));
        }
    }

    fn untracked(&self, entries: &[usize]) -> Vec<(usize, String)> {
        entries
            .iter()
            .map(|index| &self.entries[*index])
            .filter(|entry| entry.group == Group::Unversioned)
            .map(|entry| (entry.key.repo, entry.key.path.clone()))
            .collect()
    }

    /// The files among `entries` that staging takes: unstaged changes and untracked files.
    fn stageable(&self, entries: &[usize]) -> Vec<(usize, String)> {
        let mut files: Vec<(usize, String)> = Vec::new();
        for entry in entries.iter().map(|index| &self.entries[*index]) {
            let file = (entry.key.repo, entry.key.path.clone());
            if matches!(entry.group, Group::Unstaged | Group::Unversioned) && !files.contains(&file)
            {
                files.push(file);
            }
        }
        files
    }

    /// The staged files among `entries`, with where renamed ones came from, so that
    /// unstaging puts the old name back too.
    fn unstageable(&self, entries: &[usize]) -> Vec<(usize, String)> {
        let mut files: Vec<(usize, String)> = Vec::new();
        for entry in entries.iter().map(|index| &self.entries[*index]) {
            let Some(change) = entry
                .stage
                .as_ref()
                .filter(|_| entry.group == Group::Staged)
            else {
                continue;
            };
            for path in std::iter::once(&change.path).chain(&change.old_path) {
                let file = (entry.key.repo, path.clone());
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
        files
    }

    /// The unstaged changes among `entries` that rolling back takes back to the index; new
    /// files only meant to be added have nothing there to go back to.
    fn unstaged(&self, entries: &[usize]) -> Vec<(usize, LocalChange)> {
        entries
            .iter()
            .map(|index| &self.entries[*index])
            .filter(|entry| entry.group == Group::Unstaged)
            .filter_map(|entry| {
                let change = entry
                    .stage
                    .as_ref()
                    .filter(|change| change.kind != StatusKind::Added)?;
                Some((
                    entry.key.repo,
                    LocalChange {
                        kind: change.kind,
                        path: change.path.clone(),
                        old_path: None,
                        head: change.base,
                        staged: false,
                        unstaged: true,
                    },
                ))
            })
            .collect()
    }

    /// Stages `files`, or tracks untracked ones with nothing staged when `without_content`.
    fn stage(
        &mut self,
        files: Vec<(usize, String)>,
        without_content: bool,
        cx: &mut Context<Self>,
    ) {
        if files.is_empty() {
            return;
        }
        self.error = None;
        self.project.update(cx, |project, cx| {
            project.run_operation(
                t().staging,
                move |context| {
                    if without_content {
                        super::actions::stage_without_content(context, files)
                    } else {
                        super::actions::stage(context, files)
                    }
                },
                cx,
            );
        });
    }

    fn unstage(&mut self, files: Vec<(usize, String)>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.project.update(cx, |project, cx| {
            project.run_operation(
                t().unstaging,
                move |context| super::actions::unstage(context, files),
                cx,
            );
        });
    }

    /// Stages every unstaged change of the tracked files.
    pub fn stage_all_tracked(&mut self, cx: &mut Context<Self>) {
        let entries: Vec<usize> = (0..self.entries.len())
            .filter(|index| self.entries[*index].group == Group::Unstaged)
            .collect();
        let files = self.stageable(&entries);
        self.stage(files, false, cx);
    }

    /// Stages or unstages the files of row `row`, or of every chosen row when it is chosen.
    fn stage_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let rows = match self.rows.get(row) {
            Some(target) if self.selected.contains(&target.id) => self.selected_rows(),
            Some(_) => vec![row],
            None => return,
        };
        let entries: Vec<usize> = rows
            .iter()
            .flat_map(|row| self.rows[*row].entries.iter().copied())
            .collect();
        match self.rows[row].id {
            RowId::Group(Group::Staged)
            | RowId::Repo(Group::Staged, _)
            | RowId::Folder {
                group: Group::Staged,
                ..
            }
            | RowId::File(Group::Staged, _) => {
                let files = self.unstageable(&entries);
                self.unstage(files, cx);
            }
            _ => {
                let files = self.stageable(&entries);
                self.stage(files, false, cx);
            }
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.project
            .update(cx, |project, cx| project.refresh_changes(cx));
    }

    fn set_amend(&mut self, amend: bool, cx: &mut Context<Self>) {
        self.amend = amend;
        cx.notify();
        if !amend {
            if let Some((before, filled)) = self.message_before_amend.take()
                && *self.message.read(cx).text() == filled
            {
                self.message
                    .update(cx, |input, cx| input.set_text(before, cx));
            }
            return;
        }
        let current = self.message.read(cx).text().clone();
        if !current.trim().is_empty() {
            return;
        }
        let project = self.project.read(cx);
        let Some(state) = project.repos().first().cloned() else {
            return;
        };
        let Some(head) = state.refs.head.target() else {
            return;
        };
        let read =
            cx.background_spawn(async move { vcs::history::details(&state.repo.gix(), head) });
        cx.spawn(async move |this, cx| {
            let Ok(details) = read.await else {
                return;
            };
            this.update(cx, |this, cx| {
                if !this.amend || !this.message.read(cx).text().trim().is_empty() {
                    return;
                }
                let filled: SharedString = details.message.trim_end().to_owned().into();
                this.message_before_amend = Some((current, filled.clone()));
                this.message
                    .update(cx, |input, cx| input.set_text(filled, cx));
            })
            .ok();
        })
        .detach();
    }

    pub fn commit(&mut self, cx: &mut Context<Self>) {
        self.commit_then(false, cx);
    }

    /// Commits, then asks to push the repositories committed to.
    pub fn commit_and_push(&mut self, cx: &mut Context<Self>) {
        self.commit_then(true, cx);
    }

    /// With the staging area, what the next commit takes: the repositories, whether every
    /// tracked change is staged first because nothing is staged, and how many files go in.
    fn staged_plan(&self, cx: &App) -> (Vec<usize>, bool, usize) {
        let in_group = |group: Group| {
            let mut repos: Vec<usize> = Vec::new();
            let mut count = 0;
            for entry in self.entries.iter().filter(|entry| entry.group == group) {
                if group == Group::Staged && self.excluded_repos.contains(&entry.key.repo) {
                    continue;
                }
                count += 1;
                if !repos.contains(&entry.key.repo) {
                    repos.push(entry.key.repo);
                }
            }
            repos.sort_unstable();
            (repos, count)
        };
        let (staged, count) = in_group(Group::Staged);
        let any_staged = self
            .entries
            .iter()
            .any(|entry| entry.group == Group::Staged);
        if !any_staged && !self.amend && crate::settings::get(cx).commit.commit_all {
            let (changed, count) = in_group(Group::Unstaged);
            if !changed.is_empty() {
                return (changed, true, count);
            }
        }
        (staged, false, count)
    }

    /// Whether the commit button commits every tracked change, as nothing is staged.
    fn commits_all(&self, cx: &App) -> bool {
        self.staging && self.staged_plan(cx).1
    }

    fn commit_then(&mut self, push: bool, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.checking.is_some() {
            return;
        }
        let message = self.message.read(cx).text().to_string();
        if message.trim().is_empty() {
            self.error = Some(t().empty_message_error.into());
            cx.notify();
            return;
        }
        if self.staging {
            self.commit_staged(message, push, cx);
            return;
        }
        let plan = match commit::plan(self.changes.read(cx)) {
            Ok(plan) => plan,
            Err(PlanError::Nothing) if self.amend => CommitPlan::default(),
            Err(PlanError::Nothing) => {
                self.error = Some(t().nothing_selected_error.into());
                cx.notify();
                return;
            }
            Err(PlanError::Conflicted(path)) => {
                self.error = Some(fill(t().conflict_error, &[("path", &path)]).into());
                cx.notify();
                return;
            }
        };
        let author = self.author.read(cx).text().trim().to_owned();
        let options = CommitOptions {
            message: message.clone(),
            amend: self.amend,
            sign_off: self.sign_off,
            skip_hooks: !self.run_hooks,
            author: (!author.is_empty()).then_some(author),
        };
        self.error = None;
        let mut repos: Vec<usize> = plan.repos.iter().map(|(repo, _)| *repo).collect();
        if repos.is_empty() {
            repos.push(0);
        }
        let changes = self.changes.read(cx);
        let files: Vec<CommittedFile> = plan
            .repos
            .iter()
            .flat_map(|(repo, planned)| planned.iter().map(move |file| (*repo, file)))
            .map(|(repo, file)| {
                let (path, deleted) = match file {
                    commit::Planned::Whole(vcs::commit::CommitFile::Removal { path }) => {
                        (path.clone(), true)
                    }
                    commit::Planned::Whole(
                        vcs::commit::CommitFile::Worktree { path, .. }
                        | vcs::commit::CommitFile::Content { path, .. },
                    )
                    | commit::Planned::Partial { path, .. } => (path.clone(), false),
                };
                let key = FileKey::new(repo, path.clone());
                let new_name = changes.change(&key).is_none_or(|change| {
                    matches!(change.kind, StatusKind::Added | StatusKind::Renamed)
                });
                CommittedFile {
                    repo,
                    path,
                    deleted,
                    new_name,
                }
            })
            .collect();
        self.check_then_commit(
            PreparedCommit {
                kind: Prepared::Chosen { plan, options },
                message,
                push: push.then_some(repos),
                problems: VecDeque::new(),
                fix_crlf_in: None,
                turn: 0,
            },
            files,
            cx,
        );
    }

    /// Looks for what the user should hear about before the commit, then asks about each
    /// problem in turn, or commits when there are none.
    fn check_then_commit(
        &mut self,
        prepared: PreparedCommit,
        files: Vec<CommittedFile>,
        cx: &mut Context<Self>,
    ) {
        let repos: Vec<std::sync::Arc<vcs::Repo>> = self
            .project
            .read(cx)
            .repos()
            .iter()
            .map(|state| state.repo.clone())
            .collect();
        let settings = crate::settings::get(cx).commit;
        let find = cx.background_spawn(async move { checks::find(&repos, &files, settings) });
        self.checking = Some(prepared);
        self._checks = Some(cx.spawn(async move |this, cx| {
            let found = find.await;
            this.update(cx, |this, cx| {
                match found {
                    Ok(problems) => {
                        if let Some(prepared) = &mut this.checking {
                            prepared.problems = problems.into();
                        }
                        this.next_problem(cx);
                    }
                    Err(error) => {
                        this.checking = None;
                        this.error = Some(format!("{error:#}").into());
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Asks about the next problem with the commit, or makes it when none is left.
    fn next_problem(&mut self, cx: &mut Context<Self>) {
        let Some(prepared) = &mut self.checking else {
            return;
        };
        match prepared.problems.front().cloned() {
            Some(problem) => {
                prepared.turn += 1;
                let turn = prepared.turn;
                cx.emit(CommitPanelEvent::CommitProblem { problem, turn });
            }
            None => {
                let prepared = self.checking.take().expect("a commit waits");
                self.start_commit(prepared, cx);
            }
        }
    }

    /// Goes on with the commit waiting on problem `turn` as `decision` says.
    pub fn answer_problem(&mut self, turn: u64, decision: CommitDecision, cx: &mut Context<Self>) {
        let Some(prepared) = self
            .checking
            .as_mut()
            .filter(|prepared| prepared.turn == turn)
        else {
            return;
        };
        let Some(problem) = prepared.problems.pop_front() else {
            return;
        };
        if !decision.proceed {
            self.checking = None;
            cx.notify();
            return;
        }
        if decision.fix_crlf
            && let CommitProblem::Crlf { repo, .. } = &problem
        {
            prepared.fix_crlf_in = Some(*repo);
        }
        if decision.stop_warning {
            crate::settings::update(cx, |settings| match problem {
                CommitProblem::Crlf { .. } => settings.commit.warn_crlf = false,
                CommitProblem::DetachedHead { .. } | CommitProblem::Rebasing { .. } => {
                    settings.commit.warn_detached_head = false
                }
                CommitProblem::LargeFiles { .. } => settings.commit.warn_large_files = false,
                CommitProblem::ReservedName { .. } | CommitProblem::InvalidCharacters { .. } => {
                    settings.commit.warn_bad_file_names = false
                }
            });
        }
        self.next_problem(cx);
    }

    /// Gives up the commit waiting on problem `turn`, as when its question went away without
    /// an answer.
    pub fn abandon_problem(&mut self, turn: u64, cx: &mut Context<Self>) {
        if self
            .checking
            .as_ref()
            .is_some_and(|prepared| prepared.turn == turn)
        {
            self.checking = None;
            cx.notify();
        }
    }

    /// Whether a commit waits for its checks or for an answer about them.
    pub fn is_checking(&self) -> bool {
        self.checking.is_some()
    }

    fn start_commit(&mut self, prepared: PreparedCommit, cx: &mut Context<Self>) {
        if let Some(repo) = prepared.fix_crlf_in {
            self.project.update(cx, |project, cx| {
                project.run_operation(
                    t().setting_autocrlf,
                    move |context| {
                        context.git(repo, |git| {
                            git.args([
                                "config",
                                "--global",
                                "core.autocrlf",
                                checks::recommended_autocrlf(),
                            ])
                        })?;
                        Ok(crate::project::Report::default())
                    },
                    cx,
                );
            });
        }
        // The lists the commit takes files from, which it may leave empty.
        let lists: Vec<u32> = {
            let changes = self.changes.read(cx);
            let keys = match &prepared.kind {
                Prepared::Chosen { .. } => changes.included(),
                Prepared::Staged { repos, .. } => changes
                    .statuses()
                    .iter()
                    .enumerate()
                    .filter(|(repo, _)| repos.contains(repo))
                    .flat_map(|(repo, status)| {
                        status
                            .changes
                            .iter()
                            .map(move |change| FileKey::new(repo, change.path.clone()))
                    })
                    .collect(),
            };
            keys.iter()
                .map(|key| changes.changelists().list_of(key))
                .collect()
        };
        let id = self.project.update(cx, |project, cx| match prepared.kind {
            Prepared::Chosen { plan, options } => project.run_operation(
                t().commit,
                move |context| commit::run(context, plan, options),
                cx,
            ),
            Prepared::Staged {
                repos,
                all_tracked,
                count,
                options,
            } => project.run_operation(
                t().commit,
                move |context| commit::run_staged(context, repos, all_tracked, count, options),
                cx,
            ),
        });
        self.changes
            .update(cx, |changes, _| changes.watch_for_emptied(id, lists));
        self.pending = Some(PendingCommit {
            id,
            message: prepared.message,
            push: prepared.push,
        });
        cx.notify();
    }

    /// Commits what is staged, or every tracked change when nothing is.
    fn commit_staged(&mut self, message: String, push: bool, cx: &mut Context<Self>) {
        let (mut repos, all_tracked, count) = self.staged_plan(cx);
        if repos.is_empty() {
            if !self.amend {
                self.error = Some(t().nothing_staged_error.into());
                cx.notify();
                return;
            }
            // Amending with nothing staged only rewrites the message of the first repository.
            repos.push(0);
        }
        if let Some(entry) = self
            .entries
            .iter()
            .find(|entry| entry.group == Group::Unmerged && repos.contains(&entry.key.repo))
        {
            self.error = Some(fill(t().conflict_error, &[("path", &entry.key.path)]).into());
            cx.notify();
            return;
        }
        let author = self.author.read(cx).text().trim().to_owned();
        let options = CommitOptions {
            message: message.clone(),
            amend: self.amend,
            sign_off: self.sign_off,
            skip_hooks: !self.run_hooks,
            author: (!author.is_empty()).then_some(author),
        };
        self.error = None;
        let group = if all_tracked {
            Group::Unstaged
        } else {
            Group::Staged
        };
        let files: Vec<CommittedFile> = self
            .entries
            .iter()
            .filter(|entry| entry.group == group && repos.contains(&entry.key.repo))
            .filter_map(|entry| {
                let change = entry.stage.as_ref()?;
                Some(CommittedFile {
                    repo: entry.key.repo,
                    path: change.path.clone(),
                    deleted: change.kind == StatusKind::Deleted,
                    new_name: matches!(change.kind, StatusKind::Added | StatusKind::Renamed),
                })
            })
            .collect();
        self.check_then_commit(
            PreparedCommit {
                kind: Prepared::Staged {
                    repos: repos.clone(),
                    all_tracked,
                    count,
                    options,
                },
                message,
                push: push.then_some(repos),
                problems: VecDeque::new(),
                fix_crlf_in: None,
                turn: 0,
            },
            files,
            cx,
        );
    }

    fn operation_finished(&mut self, id: u64, succeeded: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.pending.take_if(|pending| pending.id == id) else {
            return;
        };
        if succeeded {
            self.history.retain(|previous| *previous != pending.message);
            self.history.insert(0, pending.message);
            self.history.truncate(RECENT_MESSAGES);
            let messages = self.history.clone();
            let root = self.project.read(cx).root().to_path_buf();
            crate::settings::update_project(cx, &root, |state| state.messages = messages);
            self.message.update(cx, |input, cx| input.set_text("", cx));
            self.amend = false;
            self.message_before_amend = None;
            if let Some(repos) = pending.push {
                cx.emit(CommitPanelEvent::Command(
                    RemoteCommand::PushAfterCommit { repos }.into(),
                ));
            }
        }
        cx.notify();
    }

    fn open_menu(
        &mut self,
        menu: Entity<Menu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut CommitPanel| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn open_context_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.tree_focus, cx);
        if self
            .rows
            .get(row)
            .is_some_and(|row| !self.selected.contains(&row.id))
        {
            self.select(row, false, false, cx);
        }
        let entries = self.selected_entries();
        let list = match self.rows.get(row).map(|row| &row.id) {
            Some(RowId::Group(Group::Changes(id))) => Some(*id),
            _ => None,
        };
        if entries.is_empty() && list.is_none() {
            return;
        }
        let movable = self.movable(&entries);
        let active_list = self.changes.read(cx).changelists().active();
        let changes = self.changes.clone();
        let staging = self.staging;
        let tracked = if staging {
            !self.unstaged(&entries).is_empty()
        } else {
            entries
                .iter()
                .any(|index| self.entries[*index].change.is_some())
        };
        let untracked = self.untracked(&entries);
        let stageable = if staging {
            self.stageable(&entries)
        } else {
            Vec::new()
        };
        let unstageable = if staging {
            self.unstageable(&entries)
        } else {
            Vec::new()
        };
        let conflicted: Vec<(usize, String)> = entries
            .iter()
            .map(|index| &self.entries[*index])
            .filter(|entry| entry.group == Group::Unmerged)
            .map(|entry| (entry.key.repo, entry.key.path.clone()))
            .collect();
        let comparable = entries
            .iter()
            .any(|index| self.entries[*index].group != Group::Ignored);
        let single = (entries.len() == 1).then(|| {
            let entry = &self.entries[entries[0]];
            let project = self.project.read(cx);
            (
                project.repos()[entry.key.repo]
                    .repo
                    .root()
                    .join(entry.path()),
                entry.key.path.clone(),
            )
        });
        // A tracked file alone has a past to show.
        let past = (entries.len() == 1)
            .then(|| &self.entries[entries[0]])
            .filter(|entry| {
                matches!(
                    entry.group,
                    Group::Changes(_) | Group::Staged | Group::Unstaged | Group::Unmerged
                )
            })
            .map(|entry| (entry.key.repo, entry.key.path.clone()));
        let panel = cx.entity().downgrade();
        let project = self.project.clone();
        let menu = Menu::build(window, cx, |mut menu| {
            if let Some(id) = list {
                let active = id == active_list;
                let request = |request: ChangelistRequest| {
                    let panel = panel.clone();
                    move |_: &mut Window, cx: &mut App| {
                        let request = request.clone();
                        panel
                            .update(cx, |_, cx| cx.emit(CommitPanelEvent::Changelist(request)))
                            .ok();
                    }
                };
                menu = menu
                    .entry_with(
                        t().new_changelist_action,
                        Some(IconName::Plus),
                        None,
                        false,
                        request(ChangelistRequest::New { files: Vec::new() }),
                    )
                    .entry_with(
                        t().rename_changelist_action,
                        Some(IconName::Pencil),
                        None,
                        false,
                        request(ChangelistRequest::Rename(id)),
                    )
                    .entry_with(
                        t().set_active_changelist,
                        Some(IconName::Check),
                        None,
                        active,
                        move |_, cx| {
                            changes.update(cx, |changes, cx| changes.set_active_changelist(id, cx))
                        },
                    )
                    .entry_with(
                        t().remove_changelist_action,
                        Some(IconName::Trash2),
                        None,
                        active,
                        request(ChangelistRequest::Remove(id)),
                    )
                    .separator();
            }
            if let Some((repo, path)) = conflicted.first().cloned() {
                let paths: Vec<String> = conflicted.iter().map(|(_, path)| path.clone()).collect();
                let command = |command: HistoryCommand| {
                    let panel = panel.clone();
                    move |_: &mut Window, cx: &mut App| {
                        let command = command.clone();
                        panel
                            .update(cx, |_, cx| {
                                cx.emit(CommitPanelEvent::Command(command.into()))
                            })
                            .ok();
                    }
                };
                menu = menu
                    .entry_with(
                        t().merge_ellipsis,
                        Some(IconName::GitMerge),
                        None,
                        conflicted.len() != 1,
                        command(HistoryCommand::MergeFile { repo, path }),
                    )
                    .entry_with(
                        t().accept_theirs,
                        None,
                        None,
                        false,
                        command(HistoryCommand::AcceptSide {
                            repo,
                            paths: paths.clone(),
                            ours: false,
                        }),
                    )
                    .entry_with(
                        t().accept_yours,
                        None,
                        None,
                        false,
                        command(HistoryCommand::AcceptSide {
                            repo,
                            paths,
                            ours: true,
                        }),
                    )
                    .separator();
            }
            if !stageable.is_empty() {
                let panel = panel.clone();
                let files = stageable.clone();
                menu = menu.entry_with(
                    t().stage,
                    Some(IconName::Plus),
                    None,
                    false,
                    move |_, cx| {
                        let files = files.clone();
                        panel
                            .update(cx, |this, cx| this.stage(files, false, cx))
                            .ok();
                    },
                );
            }
            if staging && !untracked.is_empty() {
                let panel = panel.clone();
                let files = untracked.clone();
                menu = menu.entry_with(
                    t().stage_without_content,
                    None,
                    None,
                    false,
                    move |_, cx| {
                        let files = files.clone();
                        panel
                            .update(cx, |this, cx| this.stage(files, true, cx))
                            .ok();
                    },
                );
            }
            if !unstageable.is_empty() {
                let panel = panel.clone();
                let files = unstageable.clone();
                menu = menu.entry_with(
                    t().unstage,
                    Some(IconName::Minus),
                    None,
                    false,
                    move |_, cx| {
                        let files = files.clone();
                        panel.update(cx, |this, cx| this.unstage(files, cx)).ok();
                    },
                );
            }
            if staging && (!stageable.is_empty() || !unstageable.is_empty()) {
                menu = menu.separator();
            }
            if comparable {
                let panel = panel.clone();
                menu = menu.entry_with(
                    t().show_diff,
                    Some(IconName::FileDiff),
                    Some("⌘D"),
                    false,
                    move |_, cx| {
                        panel.update(cx, |this, cx| this.show_diff(cx)).ok();
                    },
                );
            }
            if tracked {
                let panel = panel.clone();
                let entries = entries.clone();
                menu = menu.entry_with(
                    t().rollback,
                    Some(IconName::Undo2),
                    Some("⌥⌘Z"),
                    false,
                    move |_, cx| {
                        panel
                            .update(cx, |this, cx| this.rollback(&entries, cx))
                            .ok();
                    },
                );
            }
            if !movable.is_empty() {
                let panel = panel.clone();
                let files = movable.clone();
                menu = menu.entry_with(
                    t().move_to_changelist_action,
                    Some(IconName::FolderInput),
                    Some("F6"),
                    false,
                    move |_, cx| {
                        let request = ChangelistRequest::Move(files.clone());
                        panel
                            .update(cx, |_, cx| cx.emit(CommitPanelEvent::Changelist(request)))
                            .ok();
                    },
                );
            }
            if let Some((repo, path)) = past.clone() {
                let exists = single.as_ref().is_some_and(|(full, _)| full.exists());
                let (history, annotate) = (panel.clone(), panel.clone());
                let annotated = path.clone();
                menu = menu
                    .separator()
                    .entry_with(
                        t().show_history,
                        Some(IconName::History),
                        None,
                        false,
                        move |_, cx| {
                            let command = FileCommand::ShowHistory {
                                repo,
                                path: path.clone(),
                            };
                            history
                                .update(cx, |_, cx| {
                                    cx.emit(CommitPanelEvent::Command(command.into()))
                                })
                                .ok();
                        },
                    )
                    .entry_with(
                        t().annotate,
                        Some(IconName::TextSearch),
                        None,
                        !exists,
                        move |_, cx| {
                            let command = FileCommand::Annotate {
                                repo,
                                path: annotated.clone(),
                                revision: None,
                                line: None,
                            };
                            annotate
                                .update(cx, |_, cx| {
                                    cx.emit(CommitPanelEvent::Command(command.into()))
                                })
                                .ok();
                        },
                    );
            }
            if !untracked.is_empty() {
                let add = untracked.clone();
                let delete = untracked.clone();
                let ignore = untracked.clone();
                let (first, second, third) = (project.clone(), project.clone(), project.clone());
                menu = menu.separator();
                // With the staging area, staging is how untracked files start being tracked.
                if !staging {
                    menu = menu.entry_with(
                        t().add_to_git,
                        Some(IconName::Plus),
                        None,
                        false,
                        move |_, cx| {
                            let files = add.clone();
                            first.update(cx, |project, cx| {
                                project.run_operation(
                                    t().add_to_git,
                                    move |context| super::actions::add_to_git(context, files),
                                    cx,
                                );
                            });
                        },
                    );
                }
                menu = menu
                    .entry_with(
                        t().add_to_gitignore,
                        Some(IconName::EyeOff),
                        None,
                        false,
                        move |_, cx| {
                            let files = ignore.clone();
                            second.update(cx, |project, cx| {
                                project.run_operation(
                                    t().add_to_gitignore,
                                    move |context| super::actions::add_to_gitignore(context, files),
                                    cx,
                                );
                            });
                        },
                    )
                    .entry_with(
                        t().delete_files,
                        Some(IconName::Trash2),
                        None,
                        false,
                        move |_, cx| {
                            let files = delete.clone();
                            third.update(cx, |project, cx| {
                                project.run_operation(
                                    t().delete_files,
                                    move |context| super::actions::move_to_trash(context, files),
                                    cx,
                                );
                            });
                        },
                    );
            }
            if let Some((full, relative)) = single {
                let open = full.clone();
                let reveal = full.clone();
                menu = menu
                    .separator()
                    .entry_with(t().open_file, None, None, !full.exists(), move |_, cx| {
                        cx.open_with_system(&open);
                    })
                    .entry_with(
                        t().reveal_in_finder,
                        None,
                        None,
                        !full.exists(),
                        move |_, cx| {
                            cx.reveal_path(&reveal);
                        },
                    )
                    .entry_with(
                        t().copy_path,
                        Some(IconName::Copy),
                        None,
                        false,
                        move |_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(relative.clone()));
                        },
                    );
            }
            menu
        });
        self.open_menu(menu, position, window, cx);
    }

    fn open_view_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let by_directory = self.by_directory;
        let by_repository = self.by_repository;
        let several = self.project.read(cx).repos().len() > 1;
        let ignored = self.changes.read(cx).shows_ignored();
        let project = self.project.clone();
        let changes = self.changes.clone();
        let staging = self.staging;
        let commit_all = crate::settings::get(cx).commit.commit_all;
        let menu = Menu::build(window, cx, |menu| {
            let directory = panel.clone();
            let repository = panel.clone();
            let use_staging = |on: bool| {
                move |_: &mut Window, cx: &mut App| {
                    crate::settings::update(cx, |settings| settings.commit.staging_area = on)
                }
            };
            let mut menu = menu
                .header(t().commit_with)
                .toggle(t().staging_area, staging, use_staging(true))
                .toggle(t().changelists, !staging, use_staging(false));
            if staging {
                menu = menu.toggle(
                    t().commit_all_when_nothing_staged,
                    commit_all,
                    move |_, cx| {
                        crate::settings::update(cx, |settings| {
                            settings.commit.commit_all = !commit_all
                        })
                    },
                );
            }
            let menu =
                menu.separator()
                    .toggle(t().group_by_directory, by_directory, move |_, cx| {
                        directory
                            .update(cx, |this, cx| {
                                this.set_grouping(!by_directory, by_repository, cx)
                            })
                            .ok();
                    });
            let menu = if several {
                menu.toggle(t().group_by_repository, by_repository, move |_, cx| {
                    repository
                        .update(cx, |this, cx| {
                            this.set_grouping(by_directory, !by_repository, cx)
                        })
                        .ok();
                })
            } else {
                menu
            };
            menu.separator()
                .toggle(t().show_ignored, ignored, move |_, cx| {
                    let repos = project.read(cx).repos().to_vec();
                    changes.update(cx, |changes, cx| {
                        changes.set_show_ignored(!ignored, repos, cx)
                    });
                })
        });
        self.open_menu(menu, position, window, cx);
    }

    fn open_history(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let message = self.message.clone();
        let history = self.history.clone();
        let menu = Menu::build(window, cx, |mut menu| {
            menu = menu.header(t().recent_messages);
            if history.is_empty() {
                menu = menu.entry_with(t().no_recent_messages, None, None, true, |_, _| {});
            }
            for text in history {
                let label: String = text.lines().next().unwrap_or("").chars().take(60).collect();
                let message = message.clone();
                menu = menu.entry(label, move |window, cx| {
                    message.update(cx, |input, cx| input.set_text(text.clone(), cx));
                    window.focus(&message.focus_handle(cx), cx);
                });
            }
            menu
        });
        self.open_menu(menu, position, window, cx);
    }

    fn open_options(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity();
        let author = self.author.clone();
        let options = cx.new(|cx| CommitOptionsPopover {
            panel: panel.downgrade(),
            author,
            focus_handle: cx.focus_handle(),
            _observe: cx.observe(&panel, |_, _, cx| cx.notify()),
        });
        self.popup = Some(Popup::at(
            options,
            position,
            |this: &mut CommitPanel| &mut this.popup,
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
            .filter(|row| *row < self.rows.len())
            .map(|row| self.render_row(row, &theme, cx))
            .collect()
    }

    fn render_row(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let changes = self.changes.read(cx);
        let row = &self.rows[index];
        let selected = self.selected.contains(&row.id);
        let focused = self.cursor.as_ref() == Some(&row.id);
        let state = self.check_state(row, changes);
        let merging = row.entries.iter().any(|entry| {
            let entry = &self.entries[*entry];
            matches!(entry.group, Group::Changes(_)) && changes.is_merging(entry.key.repo)
        });
        let expandable = row.kind != RowKind::File;
        let expanded = expandable && !self.collapsed.contains(&row.id);
        let mut label_color = theme.text;
        let mut struck = false;
        let mut icon = IconName::Folder;
        let mut icon_color = theme.text_muted;
        // A file shows the mark of its kind; the other rows show a plain sign.
        let mut file: Option<String> = None;
        let detail: Option<SharedString>;
        match row.kind {
            RowKind::Group => {
                icon = match row.id {
                    RowId::Group(Group::Changes(_) | Group::Unstaged) => IconName::FilePen,
                    RowId::Group(Group::Staged) => IconName::FileCheck,
                    RowId::Group(Group::Unmerged) => IconName::GitMerge,
                    RowId::Group(Group::Unversioned) => IconName::FileQuestionMark,
                    _ => IconName::EyeOff,
                };
                let files = fill(t().files_changed, &[("count", &row.entries.len())]);
                let lists = changes.changelists();
                let active = matches!(
                    row.id,
                    RowId::Group(Group::Changes(id)) if id == lists.active() && lists.lists().len() > 1
                );
                detail = Some(if active {
                    format!("{} · {files}", t().active_changelist).into()
                } else {
                    files.into()
                });
            }
            RowKind::Repo => {
                icon = IconName::GitBranch;
                detail = Some(row.entries.len().to_string().into());
            }
            RowKind::Folder => {
                detail = Some(row.entries.len().to_string().into());
            }
            RowKind::File => {
                let entry = &self.entries[row.entries[0]];
                if !entry.key.path.ends_with('/') {
                    file = Some(entry.path().to_owned());
                }
                let kind = entry
                    .change
                    .as_ref()
                    .map(|change| change.kind)
                    .or(entry.stage.as_ref().map(|change| change.kind));
                label_color = match (kind, entry.group) {
                    (Some(kind), _) => match kind {
                        StatusKind::Added => theme.git_added,
                        StatusKind::Modified => theme.git_modified,
                        StatusKind::Deleted => theme.git_deleted,
                        StatusKind::Renamed => theme.git_renamed,
                        StatusKind::Conflicted => theme.git_conflict,
                    },
                    (None, Group::Ignored) => theme.git_ignored,
                    (None, _) => theme.git_untracked,
                };
                icon_color = label_color;
                struck = kind == Some(StatusKind::Deleted);
                let old_path = entry
                    .change
                    .as_ref()
                    .and_then(|change| change.old_path.as_ref())
                    .or(entry
                        .stage
                        .as_ref()
                        .and_then(|change| change.old_path.as_ref()));
                detail = old_path
                    .map(|old| fill(t().moved_from, &[("path", old)]).into())
                    .or_else(|| row.hint.clone());
            }
        }
        let rows_for_toggle = if selected {
            self.selected_rows()
        } else {
            vec![index]
        };
        // With the staging area, a row stages or unstages its files from a button that shows
        // while the pointer is over it.
        let row_group = match &row.id {
            RowId::Group(group) | RowId::Repo(group, _) | RowId::File(group, _) => *group,
            RowId::Folder { group, .. } => *group,
        };
        let stage_button = match row_group {
            Group::Staged if self.staging => Some((IconName::Minus, t().unstage)),
            Group::Unstaged | Group::Unversioned if self.staging => {
                Some((IconName::Plus, t().stage))
            }
            _ => None,
        }
        .map(|(icon, tooltip)| {
            Button::new(("change-stage", index))
                .ghost()
                .small()
                .icon(icon)
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.stage_row(index, cx)
                }))
        });
        let has_detail = detail.is_some();
        let content = div()
            .id(("change-row", index))
            .debug_selector(move || format!("change-row-{index}"))
            .group("change-row")
            .size_full()
            .pr(px(6.))
            .pl(px(4.) + INDENT * row.depth as f32)
            .rounded(px(5.))
            .flex()
            .items_center()
            .gap(px(5.))
            .when(selected, |this| this.bg(theme.selected))
            .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
            .when(focused && !selected, |this| {
                this.border_1().border_color(theme.border)
            })
            .child(
                div()
                    .id(("change-chevron", index))
                    .debug_selector(move || format!("change-chevron-{index}"))
                    .flex_none()
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(expandable, |this| {
                        this.child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(px(12.))
                            .text_color(theme.text_muted),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_expanded(index, cx)
                        }))
                    }),
            )
            .when_some(state, |this, state| {
                this.child(
                    div()
                        .debug_selector(move || format!("change-check-{index}"))
                        .child(
                            Checkbox::new(("change-check", index), state)
                                .disabled(merging)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_rows(&rows_for_toggle, cx)
                                })),
                        ),
                )
            })
            .child(match file {
                Some(path) => file_icon(&path, px(14.), theme).into_any_element(),
                None => Icon::new(icon)
                    .size(px(14.))
                    .text_color(icon_color)
                    .into_any_element(),
            })
            .child(
                div()
                    .flex_none()
                    .max_w(px(260.))
                    .truncate()
                    .text_color(label_color)
                    .when(row.kind == RowKind::Group, |this| {
                        this.font_weight(FontWeight::MEDIUM)
                    })
                    .when(struck, |this| this.line_through())
                    .child(row.label.clone()),
            )
            .when_some(detail, |this, detail| {
                this.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(detail),
                )
            })
            .when_some(stage_button, |this, button| {
                this.when(!has_detail, |this| this.child(div().flex_1()))
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(move || format!("change-stage-{index}"))
                            .invisible()
                            .group_hover("change-row", |style| style.visible())
                            .when(selected, |this| this.visible())
                            .child(button),
                    )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.tree_focus, cx);
                let modifiers = event.modifiers();
                this.select(index, modifiers.shift, modifiers.platform, cx);
                if event.click_count() >= 2 {
                    this.confirm(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_context_menu(index, event.position, window, cx)
                }),
            );
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(6.))
            .child(content)
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let refreshing = self.changes.read(cx).is_refreshing();
        let has_rows = !self.rows.is_empty();
        let rollback_entries: Vec<usize> = if self.selected.is_empty() {
            (0..self.entries.len()).collect()
        } else {
            self.selected_entries()
        };
        let can_rollback = if self.staging {
            !self.unstaged(&rollback_entries).is_empty()
        } else {
            rollback_entries
                .iter()
                .any(|index| self.entries[*index].change.is_some())
        };
        let can_stash = self.entries.iter().any(|entry| {
            matches!(
                entry.group,
                Group::Changes(_) | Group::Staged | Group::Unstaged
            )
        });
        let staging = self.staging;
        let can_stage_all = self
            .entries
            .iter()
            .any(|entry| entry.group == Group::Unstaged);
        let repos: Vec<usize> = (0..self.project.read(cx).repos().len()).collect();
        let border = cx.theme().border;
        let separator = move || div().w(px(16.)).h(px(1.)).my(px(4.)).bg(border);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(36.))
            .pt(px(6.))
            .gap(px(2.))
            .child(
                Button::new("changes-refresh")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .tooltip(t().refresh)
                    .disabled(refreshing)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                Button::new("changes-rollback")
                    .ghost()
                    .small()
                    .icon(IconName::Undo2)
                    .tooltip(t().rollback)
                    .shortcut("⌥⌘Z")
                    .disabled(!can_rollback)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.rollback(&rollback_entries, cx)),
                    ),
            )
            .child(
                Button::new("changes-diff")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeftRight)
                    .tooltip(t().show_diff)
                    .shortcut("⌘D")
                    .disabled(!has_rows)
                    .on_click(cx.listener(|this, _, _, cx| this.show_diff(cx))),
            )
            .when(staging, |this| {
                this.child(
                    Button::new("changes-stage-all")
                        .ghost()
                        .small()
                        .icon(IconName::Plus)
                        .tooltip(t().stage_all_tracked)
                        .disabled(!can_stage_all)
                        .on_click(cx.listener(|this, _, _, cx| this.stage_all_tracked(cx))),
                )
            })
            .child(
                Button::new("changes-stash")
                    .ghost()
                    .small()
                    .icon(IconName::Archive)
                    .tooltip(t().stash_changes_action)
                    .disabled(!can_stash)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(CommitPanelEvent::Command(
                            StashCommand::Save {
                                repos: repos.clone(),
                                spec: None,
                            }
                            .into(),
                        ))
                    })),
            )
            .child(
                Button::new("changes-view")
                    .ghost()
                    .small()
                    .icon(IconName::Eye)
                    .tooltip(t().view_options)
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.open_view_menu(event.position(), window, cx)
                    })),
            )
            .child(separator())
            .child(
                Button::new("changes-preview")
                    .ghost()
                    .small()
                    .icon(IconName::PanelRight)
                    .selected(self.preview_open)
                    .tooltip(t().show_diff_preview)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
            )
            .child(separator())
            .child(
                Button::new("changes-expand")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronsUpDown)
                    .tooltip(t().expand_all)
                    .disabled(!has_rows)
                    .on_click(cx.listener(|this, _, _, cx| this.set_all_expanded(true, cx))),
            )
            .child(
                Button::new("changes-collapse")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronsDownUp)
                    .tooltip(t().collapse_all)
                    .disabled(!has_rows)
                    .on_click(cx.listener(|this, _, _, cx| this.set_all_expanded(false, cx))),
            )
    }

    fn render_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let changes = self.changes.read(cx);
        let merging = (0..changes.statuses().len()).any(|repo| changes.is_merging(repo));
        let placeholder = |title: SharedString, detail: Option<&'static str>| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .px(px(20.))
                .child(div().text_color(theme.text_secondary).child(title))
                .when_some(detail, |this, detail| {
                    this.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(detail),
                    )
                })
                .into_any_element()
        };
        if let Some(error) = changes.error() {
            return placeholder(error.to_owned().into(), None);
        }
        if self.rows.is_empty() {
            return if changes.is_loaded() {
                placeholder(t().no_changes.into(), Some(t().no_changes_detail))
            } else {
                placeholder(t().reading_changes.into(), None)
            };
        }
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar = ui::vertical_scrollbar("changes-scrollbar", &scroll_handle, window, cx);
        let mut context = KeyContext::default();
        context.add("List");
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(merging, |this| {
                this.child(
                    div()
                        .mx(px(10.))
                        .mb(px(4.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(theme.warning_soft)
                        .text_size(px(12.))
                        .text_color(theme.warning_text)
                        .child(t().merging_notice),
                )
            })
            .child(
                div()
                    .key_context(context)
                    .track_focus(&self.tree_focus)
                    .on_action(
                        cx.listener(|this, _: &ui::SelectNext, _, cx| {
                            this.move_cursor(1, false, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                        this.move_cursor(-1, false, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &ui::ExtendNext, _, cx| {
                            this.move_cursor(1, true, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &ui::ExtendPrevious, _, cx| {
                        this.move_cursor(-1, true, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ui::SelectFirst, _, cx| {
                        this.move_cursor(isize::MIN / 2, false, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ui::SelectLast, _, cx| {
                        this.move_cursor(isize::MAX / 2, false, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &ui::Collapse, _, cx| this.collapse_or_parent(cx)),
                    )
                    .on_action(cx.listener(|this, _: &ui::Expand, _, cx| this.expand_or_child(cx)))
                    .on_action(cx.listener(|this, _: &ui::Toggle, _, cx| {
                        let rows = this.selected_rows();
                        this.toggle_rows(&rows, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "change-rows",
                            self.rows.len(),
                            cx.processor(Self::render_rows),
                        )
                        .track_scroll(&self.scroll)
                        .size_full()
                        .pb(px(4.)),
                    )
                    .child(scrollbar),
            )
            .into_any_element()
    }

    fn render_message(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let entity = cx.entity();
        let splitter = ui::splitter(
            "commit-message-splitter",
            Axis::Vertical,
            window,
            cx,
            {
                let entity = entity.clone();
                move |_, cx| {
                    entity.update(cx, |this, _| this.resize_from = this.message_height);
                }
            },
            move |delta, _, cx| {
                entity.update(cx, |this, cx| {
                    this.message_height = (this.resize_from - delta).clamp(px(56.), px(420.));
                    cx.notify();
                });
            },
        );
        let pending = self.pending.is_some();
        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(8.))
            .px(px(10.))
            .pt(px(10.))
            .pb(px(10.))
            .border_t_1()
            .border_color(theme.border)
            .child(splitter)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div().debug_selector(|| "amend-checkbox".to_owned()).child(
                            Checkbox::new("amend", CheckState::from_bool(self.amend))
                                .label(t().amend)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let amend = !this.amend;
                                    this.set_amend(amend, cx)
                                })),
                        ),
                    )
                    .child(
                        Button::new("commit-history")
                            .ghost()
                            .small()
                            .icon(IconName::History)
                            .tooltip(t().recent_messages)
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                this.open_history(event.position(), window, cx)
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("commit-options")
                            .ghost()
                            .small()
                            .icon(IconName::Settings2)
                            .tooltip(t().commit_options)
                            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                this.open_options(event.position(), window, cx)
                            })),
                    ),
            )
            .child(InputField::new(&self.message).height(self.message_height))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div()
                        .debug_selector(|| "commit-error".to_owned())
                        .text_size(px(12.))
                        .text_color(theme.danger_text)
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        Button::new("commit")
                            .primary()
                            .label(if self.commits_all(cx) {
                                t().commit_all
                            } else {
                                t().commit
                            })
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| this.commit(cx))),
                    )
                    .child(
                        Button::new("commit-and-push")
                            .label(t().commit_and_push)
                            .disabled(pending)
                            .on_click(cx.listener(|this, _, _, cx| this.commit_and_push(cx))),
                    ),
            )
    }
}

impl Render for CommitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("CommitPanel");
        let toolbar = self.render_toolbar(cx);
        let tree = self.render_tree(window, cx);
        let message = self.render_message(window, cx);
        let entity = cx.entity();
        let splitter = ui::splitter(
            "changes-splitter",
            Axis::Horizontal,
            window,
            cx,
            {
                let entity = entity.clone();
                move |_, cx| entity.update(cx, |this, _| this.width_from = this.width)
            },
            move |delta, window, cx| {
                let limit = window.viewport_size().width * 0.7;
                entity.update(cx, |this, cx| {
                    this.width = (this.width_from + delta).clamp(px(260.), limit);
                    this.save_layout(true, cx);
                    cx.notify();
                });
            },
        );
        let list = div()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .map(|this| {
                if self.preview_open {
                    this.flex_none().w(self.width)
                } else {
                    this.flex_1()
                }
            })
            .child(
                div().flex_1().min_h_0().flex().child(toolbar).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .pt(px(4.))
                        .child(tree),
                ),
            )
            .child(message);
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &CommitChanges, _, cx| this.commit(cx)))
            .on_action(cx.listener(|this, _: &ShowDiff, _, cx| this.show_diff(cx)))
            .on_action(cx.listener(|this, _: &RollbackChanges, _, cx| {
                let entries = this.selected_entries();
                this.rollback(&entries, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveToChangelist, _, cx| this.move_selected(cx)))
            .size_full()
            .flex()
            .text_size(px(13.))
            .text_color(theme.text)
            .child(list)
            .when(self.preview_open, |this| {
                this.child(div().relative().w(px(0.)).h_full().child(splitter))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .border_l_1()
                            .border_color(theme.border)
                            .child(self.preview.clone()),
                    )
            })
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}

/// The popover with the commit's author and its sign-off and hook settings.
struct CommitOptionsPopover {
    panel: WeakEntity<CommitPanel>,
    author: Entity<TextInput>,
    focus_handle: FocusHandle,
    _observe: Subscription,
}

impl EventEmitter<DismissEvent> for CommitOptionsPopover {}

impl Focusable for CommitOptionsPopover {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CommitOptionsPopover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(panel) = self.panel.upgrade() else {
            return div().into_any_element();
        };
        let (sign_off, run_hooks) = {
            let panel = panel.read(cx);
            (panel.sign_off, panel.run_hooks)
        };
        let mut context = KeyContext::default();
        context.add("Popover");
        ui::popover_panel(cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .w(px(300.))
            .p(px(14.))
            .gap(px(12.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t().commit_options),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_secondary)
                            .child(t().author),
                    )
                    .child(InputField::new(&self.author)),
            )
            .child(
                Checkbox::new("sign-off", CheckState::from_bool(sign_off))
                    .label(t().sign_off)
                    .on_click({
                        let panel = panel.clone();
                        move |_, _, cx| {
                            panel.update(cx, |panel, cx| {
                                panel.sign_off = !panel.sign_off;
                                cx.notify();
                            })
                        }
                    }),
            )
            .child(
                Checkbox::new("run-hooks", CheckState::from_bool(run_hooks))
                    .label(t().run_hooks)
                    .on_click({
                        let panel = panel.clone();
                        move |_, _, cx| {
                            panel.update(cx, |panel, cx| {
                                panel.run_hooks = !panel.run_hooks;
                                cx.notify();
                            })
                        }
                    }),
            )
            .into_any_element()
    }
}
