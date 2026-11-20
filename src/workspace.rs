use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable, FontWeight, IntoElement, KeyBinding, KeyContext, Pixels, Render, SharedString,
    Subscription, Window, actions, div, img, point, prelude::*, pulsating_between, px,
};
use ui::{ActiveTheme, Button, Icon, IconName, Modal, Popup, ToastAction, ToastKind, Toasts};
use vcs::command::GitProblem;

use crate::annotate::{AnnotateEvent, AnnotateView};
use crate::branches::compare::CompareView;
use crate::branches::dialogs::{
    BlockedDialog, CheckoutRevisionDialog, ConfirmDialog, NewBranchDialog, NewTagDialog,
    RenameDialog,
};
use crate::branches::popup::{BranchPopup, BranchPopupEvent, Stopped};
use crate::branches::{BranchCommand, Mode, RefTarget, operations};
use crate::changes::changelist_dialogs::{ChangelistDialog, MoveToChangelistDialog};
use crate::changes::check_dialog::{CommitCheckDialog, CommitDecision};
use crate::changes::model::{FileKey, LocalChangesEvent};
use crate::changes::panel::{ChangelistRequest, CommitPanel, CommitPanelEvent};
use crate::changes::rollback::RollbackDialog;
use crate::commands::Command;
use crate::console::ConsoleView;
use crate::diff::view::{DiffViewEvent, title_of};
use crate::diff::{DiffRequest, DiffView};
use crate::file_history::FileCommand;
use crate::file_history::view::{FileHistoryEvent, FileHistoryView};
use crate::file_icon::{FileKind, kind_of};
use crate::history::HistoryCommand;
use crate::history::dialogs::{MessageDialog, MessageFor, ResetDialog};
use crate::history::menu::Selection;
use crate::history::operations::operation_name;
use crate::history::rebase_dialog::RebaseDialog;
use crate::i18n::{fill, t};
use crate::log::LogView;
use crate::log::model::RefKind;
use crate::log::view::{CommitKey, LogViewEvent};
use crate::menus::Find;
use crate::merge::conflicts::{ConflictsDialog, ConflictsEvent, conflicted_files};
use crate::merge::view::{MergeView, MergeViewEvent};
use crate::project::{Notice, Project, ProjectEvent, Report};
use crate::protected::ProtectedBranches;
use crate::remote::askpass;
use crate::remote::dialogs::{
    CredentialsDialog, PullDialog, PushRejectedDialog, UpdateChoice, UpdateProjectDialog,
};
use crate::remote::incoming::{Tracking, arrow_count, incoming_tooltip};
use crate::remote::push::{DefineRemote, PushDialog};
use crate::remote::remotes::{RemoteRequested, RemotesDialog};
use crate::remote::{PushSpec, RemoteCommand};
use crate::revision::{RevisionEvent, RevisionView};
use crate::settings::dialog::{Category, SettingsApplied, SettingsDialog, restart_question};
use crate::settings::{
    self, AfterPatch, EmptyChangelist, IncomingCheck, SavedTab, SavedWindow, SettingsStore,
    UpdateMethod,
};
use crate::stash::StashCommand;
use crate::stash::dialogs::{StashBranchDialog, StashDialog};
use crate::stash::panel::{StashPanel, StashPanelEvent};
use crate::windows::OpenSettings;
use crate::worktrees::WorktreeCommand;
use crate::worktrees::dialog::{NewWorktreeDialog, WorktreeChosen};
use crate::worktrees::view::{WorktreesEvent, WorktreesView};

pub const TITLE_BAR_HEIGHT: gpui::Pixels = px(40.);

actions!(
    workspace,
    [
        ShowLocalChanges,
        FocusCommitMessage,
        Refresh,
        ShowBranches,
        NewBranch,
        UpdateProject,
        Push,
        Pull,
        Fetch,
        NewTag,
        CheckoutRevision,
        StashChanges,
        ManageRemotes,
        ShowStashes,
        ShowLog,
        ShowConsole,
        ShowWorktrees,
        /// Closes the tab shown, when it is one that opened for a file or commits.
        CloseTab
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Workspace");
    cx.bind_keys([
        KeyBinding::new("cmd-0", ShowLocalChanges, context),
        KeyBinding::new("cmd-k", FocusCommitMessage, context),
        KeyBinding::new("cmd-r", Refresh, context),
        KeyBinding::new("ctrl-shift-`", ShowBranches, context),
        KeyBinding::new("alt-cmd-n", NewBranch, context),
        KeyBinding::new("cmd-t", UpdateProject, context),
        KeyBinding::new("cmd-shift-k", Push, context),
        KeyBinding::new("cmd-9", ShowLog, context),
        KeyBinding::new("cmd-w", CloseTab, context),
        KeyBinding::new("cmd-f", Find, context),
        KeyBinding::new("cmd-,", OpenSettings, context),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// The local changes, to commit from.
    Changes,
    Stash,
    Log,
    Console,
    Worktrees,
    /// Page number `n` of the open ones.
    Page(usize),
}

impl Tab {
    /// The tab as kept between runs; pages close with the window.
    fn saved(self) -> Option<SavedTab> {
        match self {
            Tab::Changes => Some(SavedTab::Changes),
            Tab::Stash => Some(SavedTab::Stash),
            Tab::Log => Some(SavedTab::Log),
            Tab::Console => Some(SavedTab::Console),
            Tab::Worktrees => Some(SavedTab::Worktrees),
            Tab::Page(_) => None,
        }
    }
}

impl From<SavedTab> for Tab {
    fn from(saved: SavedTab) -> Self {
        match saved {
            SavedTab::Changes => Tab::Changes,
            SavedTab::Stash => Tab::Stash,
            SavedTab::Log => Tab::Log,
            SavedTab::Console => Tab::Console,
            SavedTab::Worktrees => Tab::Worktrees,
        }
    }
}

/// What an extra tab shows.
#[derive(Clone)]
pub enum PageView {
    /// Two versions of a file.
    Diff(Entity<DiffView>),
    /// The commits two branches don't share.
    Compare(Entity<CompareView>),
    /// A conflicted file being merged.
    Merge(Entity<MergeView>),
    /// The commits that changed a file.
    FileHistory(Entity<FileHistoryView>),
    /// A file with who last changed each line.
    Annotate(Entity<AnnotateView>),
    /// The files of a repository as a commit has them.
    Revision(Entity<RevisionView>),
}

impl PageView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            PageView::Diff(view) => view.focus_handle(cx),
            PageView::Compare(view) => view.focus_handle(cx),
            PageView::Merge(view) => view.focus_handle(cx),
            PageView::FileHistory(view) => view.focus_handle(cx),
            PageView::Annotate(view) => view.focus_handle(cx),
            PageView::Revision(view) => view.focus_handle(cx),
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            PageView::Diff(view) => view.clone().into_any_element(),
            PageView::Compare(view) => view.clone().into_any_element(),
            PageView::Merge(view) => view.clone().into_any_element(),
            PageView::FileHistory(view) => view.clone().into_any_element(),
            PageView::Annotate(view) => view.clone().into_any_element(),
            PageView::Revision(view) => view.clone().into_any_element(),
        }
    }
}

struct Page {
    view: PageView,
    title: SharedString,
    icon: PageIcon,
    _subscription: Subscription,
}

/// The sign on a page's tab: the mark of the file it compares, or what kind of page it is.
pub enum PageIcon {
    Plain(IconName),
    File(FileKind),
}

impl From<IconName> for PageIcon {
    fn from(icon: IconName) -> Self {
        PageIcon::Plain(icon)
    }
}

/// The root of a window: the title bar, the tabs and the panel of the active tab.
pub struct Workspace {
    project: Entity<Project>,
    log: Entity<LogView>,
    console: Entity<ConsoleView>,
    commit_panel: Entity<CommitPanel>,
    stash_panel: Entity<StashPanel>,
    worktrees: Entity<WorktreesView>,
    pages: Vec<Page>,
    toasts: Entity<Toasts>,
    modal: Option<Modal>,
    popup: Option<Popup>,
    active_tab: Tab,
    /// The tab other than a page shown last, which closing the last page goes back to.
    fixed_tab: Tab,
    /// A push asked for while the history was being read again, to open once it is read.
    pending_push: Option<RemoteCommand>,
    /// Watches the question about the commit being made, which gives it up when it goes away.
    commit_question: Option<Subscription>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _credentials: gpui::Task<()>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let log = cx.new(|cx| LogView::new(project.clone(), window, cx));
        let console = cx.new(|cx| ConsoleView::new(project.clone(), cx));
        let commit_panel = cx.new(|cx| CommitPanel::new(project.clone(), window, cx));
        let stash_panel = cx.new(|cx| StashPanel::new(project.clone(), cx));
        let worktrees = cx.new(|cx| WorktreesView::new(project.clone(), cx));
        let toasts = cx.new(|_| Toasts::new());
        let layout = settings::project(cx, project.read(cx).root()).layout;
        let changes = project.read(cx).changes().clone();
        let subscriptions = vec![
            cx.subscribe_in(
                &changes,
                window,
                |this, _, event: &LocalChangesEvent, window, cx| {
                    if let LocalChangesEvent::ListsEmptied(lists) = event {
                        this.lists_emptied(lists.clone(), window, cx);
                    }
                },
            ),
            cx.observe_window_appearance(window, |_, window, cx| settings::apply_theme(window, cx)),
            cx.observe_global_in::<SettingsStore>(window, |_, window, cx| {
                settings::apply_theme(window, cx)
            }),
            cx.observe_window_bounds(window, |this, window, cx| this.keep_window(window, cx)),
            cx.observe(&project, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &project,
                window,
                |this, _, event: &ProjectEvent, window, cx| {
                    if let ProjectEvent::OperationFinished { title, result, .. } = event {
                        this.report(title, result, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &log,
                window,
                |this, _, event: &LogViewEvent, window, cx| match event {
                    LogViewEvent::OpenDiff { requests, index } => {
                        this.open_diff(requests.clone(), *index, window, cx)
                    }
                    LogViewEvent::Command(command) => this.run_command(command.clone(), window, cx),
                    LogViewEvent::DataChanged => {
                        // The arrows of the current branch come from the new history.
                        cx.notify();
                        if let Some(command) = this.pending_push.take() {
                            this.run_remote_command(command, window, cx);
                        }
                    }
                },
            ),
            cx.subscribe_in(
                &commit_panel,
                window,
                |this, _, event: &CommitPanelEvent, window, cx| match event {
                    CommitPanelEvent::OpenDiff { requests, index } => {
                        this.open_diff(requests.clone(), *index, window, cx)
                    }
                    CommitPanelEvent::Rollback { files, unstaged } => {
                        this.confirm_rollback(files.clone(), *unstaged, window, cx)
                    }
                    CommitPanelEvent::Command(command) => {
                        this.run_command(command.clone(), window, cx)
                    }
                    CommitPanelEvent::Changelist(request) => {
                        this.ask_about_changelist(request.clone(), window, cx)
                    }
                    CommitPanelEvent::Failed { title, error } => {
                        this.report(title, &Err(error.clone()), window, cx)
                    }
                    CommitPanelEvent::CommitProblem { problem, turn } => {
                        this.ask_about_commit(problem.clone(), *turn, window, cx)
                    }
                },
            ),
            cx.subscribe_in(
                &worktrees,
                window,
                |this, _, event: &WorktreesEvent, window, cx| match event {
                    WorktreesEvent::Command(command) => {
                        this.run_command(command.clone(), window, cx)
                    }
                },
            ),
            cx.subscribe_in(
                &stash_panel,
                window,
                |this, _, event: &StashPanelEvent, window, cx| match event {
                    StashPanelEvent::OpenDiff { requests, index } => {
                        this.open_diff(requests.clone(), *index, window, cx)
                    }
                    StashPanelEvent::Command(command) => {
                        this.run_command(command.clone(), window, cx)
                    }
                },
            ),
        ];
        // Git asks for passwords from threads of its own; the prompts are picked up here.
        let credentials = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let asked = this.update_in(cx, |this, window, cx| this.ask_credentials(window, cx));
                if asked.is_err() {
                    break;
                }
            }
        });
        // The Git program the user chose runs once as the window opens, in the console, to tell
        // at once when it can't be used.
        let check = {
            let project = project.read(cx);
            let root = project.root().to_path_buf();
            let label = project.name().to_owned();
            let console = project.console().clone();
            cx.background_spawn(async move {
                vcs::command::check_git(&vcs::command::program_for(&root), &root, &label, &console)
            })
        };
        cx.spawn(async move |this, cx| {
            if let Err(problem) = check.await {
                this.update(cx, |this, cx| this.show_git_problem(problem, cx))
                    .ok();
            }
        })
        .detach();
        let tab = Tab::from(layout.tab);
        let workspace = Self {
            project,
            log,
            console,
            commit_panel,
            stash_panel,
            worktrees,
            pages: Vec::new(),
            toasts,
            modal: None,
            popup: None,
            active_tab: tab,
            fixed_tab: tab,
            pending_push: None,
            commit_question: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
            _credentials: credentials,
        };
        settings::apply_theme(window, cx);
        window.focus(&workspace.focus_of(tab, cx), cx);
        workspace
    }

    pub fn project(&self) -> &Entity<Project> {
        &self.project
    }

    pub fn log(&self) -> &Entity<LogView> {
        &self.log
    }

    pub fn console(&self) -> &Entity<ConsoleView> {
        &self.console
    }

    pub fn toasts(&self) -> &Entity<Toasts> {
        &self.toasts
    }

    pub fn commit_panel(&self) -> &Entity<CommitPanel> {
        &self.commit_panel
    }

    pub fn stash_panel(&self) -> &Entity<StashPanel> {
        &self.stash_panel
    }

    pub fn worktrees(&self) -> &Entity<WorktreesView> {
        &self.worktrees
    }

    /// Does what a command about working trees asks: asks where to add one, asks before
    /// removing one, opens one in a window of its own, or runs it.
    pub fn run_worktree_command(
        &mut self,
        command: WorktreeCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        match command {
            WorktreeCommand::New { repo, branch } => {
                let dialog =
                    cx.new(|cx| NewWorktreeDialog::new(&project, repo, branch, window, cx));
                let subscription = cx.subscribe_in(
                    &dialog,
                    window,
                    |this, _, chosen: &WorktreeChosen, window, cx| {
                        this.run_worktree_command(chosen.0.clone(), window, cx)
                    },
                );
                self.popup = None;
                self.modal = Some(
                    Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx)
                        .keep(subscription),
                );
                cx.notify();
            }
            WorktreeCommand::Remove {
                repo,
                path,
                force,
                confirmed: false,
            } => {
                let name = crate::worktrees::folder_name(&path);
                let (title, detail) = if force {
                    (
                        fill(t().force_remove_worktree_title, &[("name", &name)]),
                        t().force_remove_worktree_detail.to_owned(),
                    )
                } else {
                    (
                        fill(t().remove_worktree_title, &[("name", &name)]),
                        fill(t().remove_worktree_detail, &[("path", &path.display())]),
                    )
                };
                let command = WorktreeCommand::Remove {
                    repo,
                    path,
                    force,
                    confirmed: true,
                };
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        title,
                        detail,
                        t().delete_files,
                        move |_, cx| {
                            project.update(cx, |project, cx| {
                                project.run_operation(
                                    command.title(),
                                    move |context| crate::worktrees::run(context, command),
                                    cx,
                                );
                            });
                        },
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            WorktreeCommand::Open { path } => {
                if let Err(error) = crate::windows::open_project(&path, cx) {
                    self.show_error(t().open_in_new_window, format!("{error:#}"), window, cx);
                }
            }
            command => {
                project.update(cx, |project, cx| {
                    project.run_operation(
                        command.title(),
                        move |context| crate::worktrees::run(context, command),
                        cx,
                    );
                });
            }
        }
    }

    /// Does what a command about stashes asks: opens the dialog that asks for more, asks
    /// before deleting, or runs it.
    pub fn run_stash_command(
        &mut self,
        command: StashCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        let run = |command: StashCommand, cx: &mut App| {
            project.update(cx, |project, cx| {
                project.run_operation(
                    command.title(),
                    move |context| crate::stash::run(context, command),
                    cx,
                );
            });
        };
        match command {
            StashCommand::Save { repos, spec: None } => {
                let project = self.project.clone();
                let dialog = cx.new(|cx| StashDialog::new(project, repos, window, cx));
                self.open_modal(dialog, window, cx);
            }
            StashCommand::Branch {
                repo,
                commit,
                name: None,
            } => {
                let project = self.project.clone();
                let dialog = cx.new(|cx| StashBranchDialog::new(project, repo, commit, window, cx));
                self.open_modal(dialog, window, cx);
            }
            StashCommand::Drop {
                repo,
                commit,
                confirmed: false,
            } => {
                let project = self.project.clone();
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        t().drop_stash_title,
                        t().cannot_undo,
                        t().drop_stash,
                        move |_, cx| {
                            let command = StashCommand::Drop {
                                repo,
                                commit,
                                confirmed: true,
                            };
                            project.update(cx, |project, cx| {
                                project.run_operation(
                                    command.title(),
                                    move |context| crate::stash::run(context, command),
                                    cx,
                                );
                            });
                        },
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            StashCommand::Clear {
                repo,
                confirmed: false,
            } => {
                let count = self.project.read(cx).repos()[repo].refs.stashes.len();
                let project = self.project.clone();
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        t().clear_stashes_title,
                        fill(t().clear_stashes_detail, &[("count", &count)]),
                        t().clear_stashes,
                        move |_, cx| {
                            let command = StashCommand::Clear {
                                repo,
                                confirmed: true,
                            };
                            project.update(cx, |project, cx| {
                                project.run_operation(
                                    command.title(),
                                    move |context| crate::stash::run(context, command),
                                    cx,
                                );
                            });
                        },
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            command => run(command, cx),
        }
    }

    pub fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    /// Shows the local changes with the cursor in the commit message, ready to write it.
    pub fn focus_commit_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(Tab::Changes, window, cx);
        let message = self.commit_panel.read(cx).message().clone();
        window.focus(&message.focus_handle(cx), cx);
    }

    /// Tells that the chosen Git program can't be used, with a way to the setting that picks
    /// it.
    fn show_git_problem(&mut self, problem: GitProblem, cx: &mut Context<Self>) {
        let (title, detail) = match problem {
            GitProblem::Unusable(reason) => (t().git_failed.to_owned(), reason),
            GitProblem::TooOld(version) => {
                let [major, minor, _] = vcs::command::OLDEST_GIT;
                let required = format!("{major}.{minor}");
                (
                    t().git_too_old.to_owned(),
                    fill(
                        t().git_too_old_detail,
                        &[("version", &version), ("required", &required)],
                    ),
                )
            }
        };
        let workspace = cx.entity().downgrade();
        let settings = ToastAction::new(t().git_settings_action, move |window, cx| {
            workspace
                .update(cx, |this, cx| this.open_git_settings(window, cx))
                .ok();
        });
        self.toasts.update(cx, |toasts, cx| {
            toasts.show(
                ToastKind::Error,
                title,
                Some(detail.into()),
                vec![settings],
                cx,
            )
        });
    }

    /// Opens the settings where the Git program is chosen.
    pub fn open_git_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(dialog) = self.modal_view::<SettingsDialog>() {
            dialog.update(cx, |dialog, cx| dialog.select(Category::Git, cx));
        }
    }

    /// Opens the settings of the app and of this project, offering to restart when the
    /// language changes.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.project.clone();
        let dialog = cx.new(|cx| SettingsDialog::new(Some(project), window, cx));
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            |_, _, applied: &SettingsApplied, window, cx| {
                if applied.language_changed {
                    cx.defer_in(window, |this, window, cx| {
                        let question = restart_question(cx);
                        this.open_modal(question, window, cx);
                    });
                }
            },
        );
        self.popup = None;
        self.modal = Some(
            Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx)
                .keep(subscription),
        );
        cx.notify();
    }

    /// Keeps where the window is for the next time the project opens.
    fn keep_window(&self, window: &Window, cx: &mut Context<Self>) {
        let root = self.project.read(cx).root().to_path_buf();
        let saved = SavedWindow::new(window.window_bounds());
        settings::update_project_soon(cx, &root, move |state| state.window = Some(saved));
    }

    /// Opens the dialog a request about the changelists needs.
    pub fn ask_about_changelist(
        &mut self,
        request: ChangelistRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changes = self.project.read(cx).changes().clone();
        match request {
            ChangelistRequest::New { files } => {
                let dialog = cx.new(|cx| ChangelistDialog::new(changes, None, files, window, cx));
                self.open_modal(dialog, window, cx);
            }
            ChangelistRequest::Rename(id) => {
                let dialog =
                    cx.new(|cx| ChangelistDialog::new(changes, Some(id), Vec::new(), window, cx));
                self.open_modal(dialog, window, cx);
            }
            ChangelistRequest::Move(files) => {
                let dialog = cx.new(|cx| MoveToChangelistDialog::new(changes, files, window, cx));
                self.open_modal(dialog, window, cx);
            }
            ChangelistRequest::Remove(id) => {
                let lists = changes.read(cx).changelists();
                let name = lists.get(id).expect("the list exists").name.clone();
                let active = lists
                    .get(lists.active())
                    .expect("the active list exists")
                    .name
                    .clone();
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        fill(t().remove_changelist_title, &[("name", &name)]),
                        fill(t().remove_changelist_detail, &[("active", &active)]),
                        t().delete,
                        move |_, cx| {
                            changes.update(cx, |changes, cx| changes.remove_changelist(id, cx))
                        },
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
        }
    }

    /// Deletes changelists `lists`, left without files while another list is active, or
    /// asks whether to, as the project's settings say.
    fn lists_emptied(&mut self, lists: Vec<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.project.read(cx).root().to_path_buf();
        let changes = self.project.read(cx).changes().clone();
        let remove = {
            let changes = changes.clone();
            let lists = lists.clone();
            move |cx: &mut App| {
                changes.update(cx, |changes, cx| {
                    for &id in &lists {
                        if changes.changelists().get(id).is_some()
                            && changes.changelists().active() != id
                        {
                            changes.remove_changelist(id, cx);
                        }
                    }
                })
            }
        };
        match settings::project(cx, &root).empty_changelist {
            EmptyChangelist::Keep => {}
            EmptyChangelist::Remove => remove(cx),
            EmptyChangelist::Ask => {
                let names = {
                    let changelists = changes.read(cx).changelists();
                    lists
                        .iter()
                        .filter_map(|id| changelists.get(*id))
                        .map(|list| list.name.clone())
                        .collect::<Vec<_>>()
                        .join(t().list_separator)
                };
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        t().remove_empty_changelist_title,
                        fill(t().remove_empty_changelist_detail, &[("name", &names)]),
                        t().delete,
                        move |_, cx| remove(cx),
                        cx,
                    )
                    .cancel_label(t().keep_it)
                    .dont_ask_again(move |went_ahead, cx| {
                        let choice = if went_ahead {
                            EmptyChangelist::Remove
                        } else {
                            EmptyChangelist::Keep
                        };
                        settings::update_project(cx, &root, |state| {
                            state.empty_changelist = choice
                        });
                    })
                });
                self.open_modal(dialog, window, cx);
            }
        }
    }

    /// Offers a new changelist named after `subject` for `files`, active once made.
    fn offer_changelist(
        &mut self,
        subject: &str,
        files: Vec<FileKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if subject.trim().is_empty() {
            return;
        }
        let changes = self.project.read(cx).changes().clone();
        let name = changes.read(cx).changelists().unique_name(subject);
        let dialog = cx.new(|cx| {
            let mut dialog = ChangelistDialog::new(changes, None, files, window, cx);
            dialog.suggest(&name, cx);
            dialog
        });
        self.open_modal(dialog, window, cx);
    }

    /// Drops `commits` of `repo`, asking first when they are pushed or the settings say so.
    fn drop_commits(
        &mut self,
        repo: usize,
        commits: Vec<vcs::ObjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        let pushed = self
            .selection_of(repo, &commits, cx)
            .is_some_and(|selection| selection.pushed);
        if !pushed && !settings::get(cx).confirm.drop_commits {
            run_history_operation(&project, HistoryCommand::Drop { repo, commits }, cx);
            return;
        }
        let count = commits.len();
        let subjects: Vec<String> = commits
            .iter()
            .map(|commit| {
                let message = self.message_of(repo, *commit, cx);
                message.lines().next().unwrap_or_default().to_owned()
            })
            .collect();
        let title = match project.read(cx).repos()[repo].refs.head.branch() {
            Some(branch) => fill(
                t().drop_commits_title,
                &[("branch", &branch), ("count", &count)],
            ),
            None => fill(t().drop_detached_title, &[("count", &count)]),
        };
        let listed = crate::history::operations::listed_subjects(&subjects);
        let detail = if pushed {
            format!("{}\n\n{listed}", t().pushed_warning)
        } else {
            listed
        };
        let command = HistoryCommand::Drop { repo, commits };
        let dialog = cx.new(|cx| {
            let dialog = ConfirmDialog::new(
                title,
                detail,
                t().action_drop,
                move |_, cx| run_history_operation(&project, command, cx),
                cx,
            );
            if pushed {
                dialog
            } else {
                dialog.dont_ask_again(|went_ahead, cx| {
                    if went_ahead {
                        settings::update(cx, |settings| settings.confirm.drop_commits = false);
                    }
                })
            }
        });
        self.open_modal(dialog, window, cx);
    }

    /// Runs `command`, a cherry-pick or a revert starting with `commit` of `repo`, with the
    /// changes it brings gathered in a changelist named after that commit.
    fn apply_with_auto_list(
        &mut self,
        repo: usize,
        commit: vcs::ObjectId,
        command: HistoryCommand,
        cx: &mut Context<Self>,
    ) {
        let message = self.message_of(repo, commit, cx);
        let subject = message.lines().next().unwrap_or_default().trim().to_owned();
        let changes = self.project.read(cx).changes().clone();
        let id = self.project.update(cx, |project, cx| {
            project.run_operation(
                command.title(),
                move |context| crate::history::operations::run(context, command),
                cx,
            )
        });
        if !subject.is_empty() {
            changes.update(cx, |changes, cx| changes.begin_auto_list(&subject, id, cx));
        }
    }

    /// Shows the patch written to `path` in its folder, or asks whether to, as the settings
    /// say.
    fn patch_created(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match settings::get(cx).confirm.after_patch {
            AfterPatch::Nothing => {}
            AfterPatch::Reveal => cx.reveal_path(&path),
            AfterPatch::Ask => {
                let reveal = path.clone();
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        t().show_patch_title,
                        path.display().to_string(),
                        t().show_action,
                        move |_, cx| cx.reveal_path(&reveal),
                        cx,
                    )
                    .harmless()
                    .dont_ask_again(|went_ahead, cx| {
                        let after = if went_ahead {
                            AfterPatch::Reveal
                        } else {
                            AfterPatch::Nothing
                        };
                        settings::update(cx, |settings| settings.confirm.after_patch = after);
                    })
                });
                self.open_modal(dialog, window, cx);
            }
        }
    }

    /// Asks whether to go on with the commit despite `problem`; the answer goes back to the
    /// commit panel.
    fn ask_about_commit(
        &mut self,
        problem: crate::changes::checks::CommitProblem,
        turn: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| CommitCheckDialog::new(problem, cx));
        let panel = self.commit_panel.clone();
        let answer = cx.subscribe(&dialog, move |_, _, decision: &CommitDecision, cx| {
            let decision = *decision;
            panel.update(cx, |panel, cx| panel.answer_problem(turn, decision, cx));
        });
        // A question that goes away unanswered, as when another dialog takes its place, gives
        // the commit up.
        let panel = self.commit_panel.clone();
        self.commit_question = Some(cx.observe_release(&dialog, move |_, _, cx| {
            panel.update(cx, |panel, cx| panel.abandon_problem(turn, cx));
        }));
        self.popup = None;
        self.modal = Some(
            Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx).keep(answer),
        );
        cx.notify();
    }

    fn confirm_rollback(
        &mut self,
        files: Vec<(usize, vcs::status::LocalChange)>,
        unstaged: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        let dialog = cx.new(|cx| RollbackDialog::new(project, files, unstaged, cx));
        self.open_modal(dialog, window, cx);
    }

    fn open_modal<T>(&mut self, dialog: Entity<T>, window: &mut Window, cx: &mut Context<Self>)
    where
        T: Render + Focusable + gpui::EventEmitter<gpui::DismissEvent>,
    {
        self.popup = None;
        self.modal = Some(Modal::open(
            dialog,
            |this: &mut Workspace| &mut this.modal,
            window,
            cx,
        ));
        cx.notify();
    }

    /// The dialog open in the window, to drive it from tests.
    pub fn modal_view<T: 'static>(&self) -> Option<Entity<T>> {
        self.modal.as_ref().and_then(|modal| modal.view::<T>())
    }

    pub fn branch_popup(&self) -> Option<Entity<BranchPopup>> {
        self.popup
            .as_ref()
            .and_then(|popup| popup.view::<BranchPopup>())
    }

    /// Opens the list of branches with its actions at `position`, below the branch name.
    pub fn show_branches(
        &mut self,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tracking = self
            .log
            .read(cx)
            .data()
            .map(|data| data.tracking.clone())
            .unwrap_or_default();
        let protected = ProtectedBranches::of(&settings::project(cx, self.project.read(cx).root()));
        let (entries, current, repos, stopped) = {
            let project = self.project.read(cx);
            let many = project.repos().len() > 1;
            let stopped = project
                .repos()
                .iter()
                .enumerate()
                .filter_map(|(repo, state)| {
                    let operation = state.refs.operation?;
                    Some(Stopped {
                        repo,
                        operation,
                        repo_name: many.then(|| state.repo.name().to_owned()),
                        conflicts: vcs::status::has_conflicts(&state.repo)
                            .expect("the index can be read"),
                    })
                })
                .collect();
            (
                crate::branches::popup::collect_entries(project, &tracking, &protected),
                project
                    .repos()
                    .first()
                    .and_then(|state| state.refs.head.branch().map(str::to_owned)),
                project.repos().len(),
                stopped,
            )
        };
        let popup = cx.new(|cx| BranchPopup::new(entries, current, repos, stopped, window, cx));
        let subscription = cx.subscribe_in(
            &popup,
            window,
            |this, _, event: &BranchPopupEvent, window, cx| match event {
                BranchPopupEvent::Command(command) => {
                    this.popup = None;
                    this.run_command(command.clone(), window, cx);
                }
            },
        );
        self.popup = Some(
            Popup::at(
                popup,
                position,
                |this: &mut Workspace| &mut this.popup,
                window,
                cx,
            )
            .keep(subscription),
        );
        cx.notify();
    }

    /// Does what a command asks: opens the dialog that asks for more, or runs it.
    pub fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Branch(command) => self.run_branch_command(command, window, cx),
            Command::Remote(command) => self.run_remote_command(command, window, cx),
            Command::History(command) => self.run_history_command(command, window, cx),
            Command::Stash(command) => self.run_stash_command(command, window, cx),
            Command::File(command) => self.run_file_command(command, window, cx),
            Command::Worktree(command) => self.run_worktree_command(command, window, cx),
        }
    }

    /// What the log knows about `commits` of repository `repo`, from its latest graph.
    fn selection_of(&self, repo: usize, commits: &[vcs::ObjectId], cx: &App) -> Option<Selection> {
        let data = self.log.read(cx).data()?;
        let keys = commits
            .iter()
            .map(|id| CommitKey { repo, id: *id })
            .collect();
        Some(Selection::of(data, keys))
    }

    /// The whole message of `commit` in repository `repo`.
    fn message_of(&self, repo: usize, commit: vcs::ObjectId, cx: &App) -> String {
        let gix = self.project.read(cx).repos()[repo].repo.gix();
        vcs::history::details(&gix, commit)
            .expect("a commit picked in the log can be read")
            .message
    }

    /// Puts `message` into the commit panel and shows the panel with the message focused.
    fn fill_commit_message(
        &mut self,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.commit_panel.read(cx).message().clone();
        input.update(cx, |input, cx| input.set_text(message, cx));
        self.focus_commit_message(window, cx);
    }

    /// Does what a command about commits asks: opens the dialog that asks for more, or runs it.
    pub fn run_history_command(
        &mut self,
        command: HistoryCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        match command {
            HistoryCommand::Reset {
                repo,
                commit,
                mode: None,
            } => {
                let message = self.message_of(repo, commit, cx);
                let subject = message.lines().next().unwrap_or_default().to_owned();
                let dialog = cx.new(|cx| ResetDialog::new(project, repo, commit, &subject, cx));
                self.open_modal(dialog, window, cx);
            }
            HistoryCommand::Reword {
                repo,
                commit,
                message: None,
            } => {
                let message = self.message_of(repo, commit, cx);
                let pushed = self
                    .selection_of(repo, &[commit], cx)
                    .is_some_and(|selection| selection.pushed);
                let dialog = cx.new(|cx| {
                    MessageDialog::new(
                        project,
                        MessageFor::Reword { repo, commit },
                        message,
                        pushed,
                        window,
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            HistoryCommand::Squash {
                repo,
                commits,
                message: None,
            } => {
                let message = commits
                    .iter()
                    .map(|commit| self.message_of(repo, *commit, cx))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let pushed = self
                    .selection_of(repo, &commits, cx)
                    .is_some_and(|selection| selection.pushed);
                let dialog = cx.new(|cx| {
                    MessageDialog::new(
                        project,
                        MessageFor::Squash { repo, commits },
                        message,
                        pushed,
                        window,
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            HistoryCommand::Rebase {
                repo,
                base,
                steps: None,
            } => {
                let Some(data) = self.log.read(cx).data().cloned() else {
                    return;
                };
                let selection = Selection::of(&data, vec![CommitKey { repo, id: base }]);
                let line = selection
                    .line
                    .expect("the menu offers rebasing only along a line of commits");
                let dialog = cx.new(|cx| {
                    RebaseDialog::new(project, data, repo, &line, selection.pushed, window, cx)
                });
                self.open_modal(dialog, window, cx);
            }
            HistoryCommand::Drop { repo, commits } => self.drop_commits(repo, commits, window, cx),
            HistoryCommand::PatchCreated { path } => self.patch_created(path, window, cx),
            HistoryCommand::Undone {
                repo,
                message,
                files,
            } => {
                let subject = message.lines().next().unwrap_or_default().to_owned();
                self.fill_commit_message(message, window, cx);
                if settings::get(cx).changelists.create_automatically && !files.is_empty() {
                    let files = files
                        .into_iter()
                        .map(|path| FileKey::new(repo, path))
                        .collect();
                    self.offer_changelist(&subject, files, window, cx);
                }
            }
            HistoryCommand::CreatePatch {
                repo,
                commits,
                path: None,
            } => {
                let root = self.project.read(cx).repos()[repo].repo.root().to_owned();
                let subject = self
                    .message_of(repo, commits[commits.len() - 1], cx)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let name = format!("{}.patch", patch_file_stem(&subject));
                let chosen = cx.prompt_for_new_path(&root, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let path = match chosen.await {
                        Ok(Ok(Some(path))) => path,
                        Ok(Ok(None)) | Err(_) => return,
                        Ok(Err(error)) => {
                            this.update_in(cx, |this, window, cx| {
                                this.show_error(t().create_patch, format!("{error:#}"), window, cx)
                            })
                            .ok();
                            return;
                        }
                    };
                    this.update_in(cx, |this, window, cx| {
                        this.run_history_command(
                            HistoryCommand::CreatePatch {
                                repo,
                                commits,
                                path: Some(path),
                            },
                            window,
                            cx,
                        )
                    })
                    .ok();
                })
                .detach();
            }
            HistoryCommand::PrepareFixup {
                repo,
                commit,
                squash,
            } => {
                let subject = self
                    .message_of(repo, commit, cx)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let prefix = if squash { "squash!" } else { "fixup!" };
                self.fill_commit_message(format!("{prefix} {subject}"), window, cx);
            }
            HistoryCommand::FillMessage(message) => self.fill_commit_message(message, window, cx),
            HistoryCommand::ResolveConflicts { repo } => {
                if conflicted_files(project.read(cx), repo, cx).is_empty() {
                    self.show_notice(Notice::info(t().no_conflicts), window, cx);
                    return;
                }
                let dialog = cx.new(|cx| ConflictsDialog::new(project, repo, cx));
                let subscription = cx.subscribe_in(
                    &dialog,
                    window,
                    |this, _, event: &ConflictsEvent, window, cx| {
                        let ConflictsEvent::Command(command) = event;
                        this.run_history_command(command.clone(), window, cx);
                    },
                );
                self.popup = None;
                self.modal = Some(
                    Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx)
                        .keep(subscription),
                );
                cx.notify();
            }
            HistoryCommand::MergeFile { repo, path } => self.open_merge(repo, path, window, cx),
            command => match command
                .applied_commit()
                .filter(|_| settings::get(cx).changelists.create_automatically)
            {
                Some((repo, commit)) => self.apply_with_auto_list(repo, commit, command, cx),
                None => run_history_operation(&project, command, cx),
            },
        }
    }

    /// Shows the next password or passphrase git waits for, unless a dialog is open.
    fn ask_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let Some(request) = askpass::next_request() else {
            return;
        };
        let dialog = cx.new(|cx| CredentialsDialog::new(request, window, cx));
        self.open_modal(dialog, window, cx);
    }

    pub fn run_remote_command(
        &mut self,
        command: RemoteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        match command {
            RemoteCommand::PushAfterCommit { repos } => {
                // Where the branches go comes from the graph, which a commit just made may
                // not have reached yet.
                let Some(data) = self.log.read(cx).current_data(cx).cloned() else {
                    self.pending_push = Some(RemoteCommand::PushAfterCommit { repos });
                    return;
                };
                let settings = settings::get(cx);
                let push = settings.push;
                let check_remote = settings.remote.incoming != IncomingCheck::None;
                let state = settings::project(cx, project.read(cx).root());
                let protected = ProtectedBranches::of(&state);
                let states = project.read(cx).repos().to_vec();
                let pushes: Vec<PushSpec> = repos
                    .iter()
                    .filter_map(|&repo| {
                        let target = crate::remote::push::default_push(&states[repo], None)?;
                        let remote = target.remote?;
                        let commits = crate::remote::push::commits_to_push(
                            &states[repo],
                            &data,
                            repo,
                            &target.source,
                            &remote,
                            None,
                        );
                        Some(PushSpec {
                            repo,
                            remote,
                            source: target.source,
                            up_to: None,
                            target: target.target,
                            set_upstream: !target.has_upstream,
                            force: false,
                            tags: crate::remote::PushTags::None,
                            commits: commits.len(),
                        })
                    })
                    .collect();
                let to_protected = pushes.iter().any(|spec| protected.matches(&spec.target));
                let show_dialog = (push.dialog_after_commit
                    && (!push.dialog_only_protected || to_protected))
                    || pushes.is_empty();
                let command = if show_dialog {
                    RemoteCommand::Push {
                        repos,
                        branch: None,
                        up_to: None,
                    }
                } else {
                    RemoteCommand::PushUnlessDiverged {
                        pushes,
                        repos,
                        check_remote,
                    }
                };
                self.run_remote_command(command, window, cx);
            }
            RemoteCommand::Push {
                repos,
                branch,
                up_to,
            } => {
                // The commits to push come from the graph, so it must show the latest refs,
                // which a commit just made may not have reached yet.
                let Some(data) = self.log.read(cx).current_data(cx).cloned() else {
                    self.pending_push = Some(RemoteCommand::Push {
                        repos,
                        branch,
                        up_to,
                    });
                    return;
                };
                let dialog =
                    cx.new(|cx| PushDialog::new(project, data, repos, branch, up_to, window, cx));
                let subscription = cx.subscribe_in(
                    &dialog,
                    window,
                    |_, _, defined: &DefineRemote, window, cx| {
                        let repo = defined.0;
                        cx.defer_in(window, move |this, window, cx| {
                            this.run_remote_command(
                                RemoteCommand::ManageRemotes {
                                    repo: Some(repo),
                                    adding: true,
                                },
                                window,
                                cx,
                            )
                        });
                    },
                );
                self.popup = None;
                self.modal = Some(
                    Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx)
                        .keep(subscription),
                );
                cx.notify();
            }
            RemoteCommand::ResolveRejected { pushes, attempts } => {
                let elsewhere = crate::remote::operations::rejected_elsewhere(
                    &pushes,
                    project.read(cx).repos(),
                );
                if let Some(notice) = elsewhere {
                    self.show_notice(notice, window, cx);
                    return;
                }
                // Pushes of the current branch to its upstream take the remote's commits in
                // without asking, while the settings say so and the updates don't go round
                // forever.
                let silently = crate::settings::get(cx).push.update_when_rejected
                    && attempts < crate::remote::operations::MAX_UPDATES
                    && pushes.iter().all(|push| {
                        let refs = &project.read(cx).repos()[push.repo].refs;
                        !push.force
                            && refs.head.branch() == Some(push.source.as_str())
                            && refs
                                .branch(&push.source)
                                .and_then(|branch| branch.upstream.clone())
                                == Some(format!("{}/{}", push.remote, push.target))
                    });
                if silently {
                    let rebase = settings::project(cx, project.read(cx).root())
                        .update
                        .is_some_and(UpdateMethod::rebases);
                    self.run_remote_command(
                        RemoteCommand::UpdateAndPush {
                            pushes,
                            rebase,
                            attempts,
                        },
                        window,
                        cx,
                    );
                    return;
                }
                let dialog = cx.new(|cx| PushRejectedDialog::new(project, pushes, attempts, cx));
                self.open_modal(dialog, window, cx);
            }
            RemoteCommand::Pull { repos } => {
                let dialog = cx.new(|cx| PullDialog::new(project, repos, cx));
                self.open_modal(dialog, window, cx);
            }
            RemoteCommand::ManageRemotes { repo, adding } => {
                let dialog = cx.new(|cx| {
                    RemotesDialog::new(project.clone(), repo.unwrap_or(0), adding, window, cx)
                });
                let subscription =
                    cx.subscribe(&dialog, move |_, _, requested: &RemoteRequested, cx| {
                        let command = requested.0.clone();
                        project.update(cx, |project, cx| {
                            project.run_operation(
                                command.title(),
                                move |context| crate::remote::operations::run(context, command),
                                cx,
                            );
                        });
                    });
                self.popup = None;
                self.modal = Some(
                    Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx)
                        .keep(subscription),
                );
                cx.notify();
            }
            RemoteCommand::UpdateProject {
                repos,
                rebase: None,
            } => match settings::project(cx, project.read(cx).root()).update {
                Some(method) => self.run_remote_command(
                    RemoteCommand::UpdateProject {
                        repos,
                        rebase: Some(method.rebases()),
                    },
                    window,
                    cx,
                ),
                None => {
                    let dialog = cx.new(UpdateProjectDialog::new);
                    let subscription = cx.subscribe_in(
                        &dialog,
                        window,
                        move |this, _, choice: &UpdateChoice, window, cx| {
                            if choice.remember {
                                let root = this.project.read(cx).root().to_path_buf();
                                let method = UpdateMethod::from_rebase(choice.rebase);
                                settings::update_project(cx, &root, |state| {
                                    state.update = Some(method)
                                });
                            }
                            this.run_remote_command(
                                RemoteCommand::UpdateProject {
                                    repos: repos.clone(),
                                    rebase: Some(choice.rebase),
                                },
                                window,
                                cx,
                            );
                        },
                    );
                    self.popup = None;
                    self.modal = Some(
                        Modal::open(dialog, |this: &mut Workspace| &mut this.modal, window, cx)
                            .keep(subscription),
                    );
                    cx.notify();
                }
            },
            // A fetch the user runs offers, a few times, to fetch automatically.
            RemoteCommand::Fetch { repos } => {
                let remote = settings::get(cx).remote;
                let offer = remote.incoming != IncomingCheck::Fetch
                    && remote.auto_fetch_offers < settings::MAX_AUTO_FETCH_OFFERS;
                project.update(cx, |project, cx| {
                    project.run_operation(
                        t().fetching,
                        move |context| crate::remote::operations::fetch(context, &repos, offer),
                        cx,
                    );
                });
            }
            RemoteCommand::EnableAutoFetch => {
                settings::update(cx, |settings| {
                    settings.remote.incoming = IncomingCheck::Fetch
                });
                self.show_notice(Notice::new(t().auto_fetch_enabled), window, cx);
            }
            command => {
                project.update(cx, |project, cx| {
                    project.run_operation(
                        command.title(),
                        move |context| crate::remote::operations::run(context, command),
                        cx,
                    );
                });
            }
        }
    }

    fn all_repos(&self, cx: &App) -> Vec<usize> {
        (0..self.project.read(cx).repos().len()).collect()
    }

    /// Does what a branch command asks: opens the dialog that asks for more, or runs it.
    pub fn run_branch_command(
        &mut self,
        command: BranchCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        match command {
            BranchCommand::NewBranch { repos, start } => {
                let dialog = cx.new(|cx| NewBranchDialog::new(project, repos, start, window, cx));
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::NewTag { repos, target } => {
                let dialog = cx.new(|cx| NewTagDialog::new(project, repos, target, window, cx));
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::Rename(target) => {
                let dialog = cx.new(|cx| RenameDialog::new(project, target, window, cx));
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::CheckoutRevision {
                repos,
                revision: None,
                ..
            } => {
                let dialog = cx.new(|cx| CheckoutRevisionDialog::new(project, repos, window, cx));
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::ResolveBlocked { blocked, files } => {
                let dialog = cx.new(|cx| BlockedDialog::new(project, *blocked, files, cx));
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::Delete(target) if target.kind == RefKind::Remote => {
                let command = BranchCommand::Delete(target.clone());
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        fill(t().delete_remote_title, &[("name", &target.name)]),
                        t().delete_remote_detail,
                        t().delete_ref,
                        move |_, cx| {
                            project.update(cx, |project, cx| {
                                project.run_operation(
                                    command.title(),
                                    move |context| operations::run(context, command),
                                    cx,
                                );
                            });
                        },
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::Rebase { target, mode } if self.rebases_published(&target, cx) => {
                let command = BranchCommand::Rebase { target, mode };
                let dialog = cx.new(|cx| {
                    ConfirmDialog::new(
                        t().rebase_published_title,
                        t().rebase_published_detail,
                        t().rebase_anyway,
                        move |_, cx| {
                            project.update(cx, |project, cx| {
                                project.run_operation(
                                    command.title(),
                                    move |context| operations::run(context, command),
                                    cx,
                                );
                            });
                        },
                        cx,
                    )
                });
                self.open_modal(dialog, window, cx);
            }
            BranchCommand::ToggleFavorite(target) => {
                project.update(cx, |project, cx| {
                    project.toggle_favorite(target.kind, &target.name, cx)
                });
            }
            BranchCommand::Compare(target) => {
                crate::branches::compare::open_compare(self, target, window, cx)
            }
            BranchCommand::DiffWithWorktree(target) => {
                crate::branches::compare::open_worktree_diff(self, target, window, cx)
            }
            command => {
                project.update(cx, |project, cx| {
                    project.run_operation(
                        command.title(),
                        move |context| operations::run(context, command),
                        cx,
                    );
                });
            }
        }
    }

    /// Whether rebasing the current branches onto `target` moves commits that a protected
    /// branch already has, which would duplicate them.
    fn rebases_published(&self, target: &RefTarget, cx: &App) -> bool {
        let Some(data) = self.log.read(cx).data() else {
            return false;
        };
        let protected = ProtectedBranches::of(&settings::project(cx, self.project.read(cx).root()));
        target.repos.iter().any(|&repo| {
            let refs = &data.repos[repo].refs;
            let onto = match target.kind {
                RefKind::Local | RefKind::Head => refs.branch(&target.name).map(|b| b.target),
                RefKind::Remote => refs.remote_branch(&target.name).map(|b| b.target),
                RefKind::Tag => refs
                    .tags
                    .iter()
                    .find(|tag| tag.name == target.name)
                    .map(|tag| tag.target),
            };
            let (Some(head), Some(onto)) = (
                data.heads.get(repo).copied().flatten(),
                onto.and_then(|onto| data.node_of(repo, &onto)),
            ) else {
                return false;
            };
            let tips: Vec<u32> = refs
                .remote_branches
                .iter()
                .filter(|branch| protected.matches(&branch.name))
                .filter_map(|branch| data.node_of(repo, &branch.target))
                .collect();
            if tips.is_empty() {
                return false;
            }
            let mine = data.dag.reachable(&[head]);
            let theirs = data.dag.reachable(&[onto]);
            let published = data.dag.reachable(&tips);
            (0..data.dag.len()).any(|node| mine[node] && !theirs[node] && published[node])
        })
    }

    pub fn active_tab(&self) -> Tab {
        self.active_tab
    }

    /// The position of the active tab among the extra tabs, when it is one of them.
    fn active_page_index(&self) -> Option<usize> {
        match self.active_tab {
            Tab::Page(index) if index < self.pages.len() => Some(index),
            _ => None,
        }
    }

    /// Shows the log with the cursor in its text filter, its text selected to be typed over.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(Tab::Log, window, cx);
        let filter = self.log.read(cx).text_filter().clone();
        window.focus(&filter.focus_handle(cx), cx);
        filter.update(cx, |filter, cx| filter.select_all_text(cx));
    }

    /// What the active tab shows, when it is one of the extra tabs.
    fn active_page(&self) -> Option<&PageView> {
        match self.active_tab {
            Tab::Page(index) => Some(&self.pages.get(index)?.view),
            _ => None,
        }
    }

    /// The comparison shown in the active tab.
    pub fn active_diff(&self) -> Option<&Entity<DiffView>> {
        match self.active_page()? {
            PageView::Diff(view) => Some(view),
            _ => None,
        }
    }

    /// The comparison of branches shown in the active tab.
    pub fn active_compare(&self) -> Option<&Entity<CompareView>> {
        match self.active_page()? {
            PageView::Compare(view) => Some(view),
            _ => None,
        }
    }

    /// The merge shown in the active tab.
    pub fn active_merge(&self) -> Option<&Entity<MergeView>> {
        match self.active_page()? {
            PageView::Merge(view) => Some(view),
            _ => None,
        }
    }

    /// The file history shown in the active tab.
    pub fn active_file_history(&self) -> Option<&Entity<FileHistoryView>> {
        match self.active_page()? {
            PageView::FileHistory(view) => Some(view),
            _ => None,
        }
    }

    /// The blamed file shown in the active tab.
    pub fn active_annotate(&self) -> Option<&Entity<AnnotateView>> {
        match self.active_page()? {
            PageView::Annotate(view) => Some(view),
            _ => None,
        }
    }

    /// Does what a command about a file asks: shows its history or who changed its lines,
    /// finds a commit in the log, or restores an earlier version of the file.
    pub fn run_file_command(
        &mut self,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            FileCommand::ShowHistory { repo, path } => {
                self.open_file_history(repo, path, window, cx)
            }
            FileCommand::Annotate {
                repo,
                path,
                revision,
                line,
            } => self.open_annotate(repo, path, revision, line, window, cx),
            FileCommand::ShowInLog { repo, commit } => {
                self.log
                    .update(cx, |log, cx| log.go_to(CommitKey { repo, id: commit }, cx));
                self.activate(Tab::Log, window, cx);
            }
            FileCommand::ShowRepository { repo, commit } => {
                self.open_revision(repo, commit, window, cx)
            }
            FileCommand::Restore {
                repo,
                commit,
                path_then,
                path,
            } => {
                let title = FileCommand::Restore {
                    repo,
                    commit,
                    path_then: path_then.clone(),
                    path: path.clone(),
                }
                .title();
                self.project.update(cx, |project, cx| {
                    project.run_operation(
                        title,
                        move |context| {
                            crate::file_history::restore(context, repo, commit, &path_then, &path)
                        },
                        cx,
                    );
                });
            }
        }
    }

    /// Shows the files of repository `repo` as commit `commit` has them in a tab, reusing the
    /// tab that shows them already.
    pub fn open_revision(
        &mut self,
        repo: usize,
        commit: vcs::ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.pages.iter().position(|page| match &page.view {
            PageView::Revision(view) => {
                let view = view.read(cx);
                view.repo() == repo && view.commit() == commit
            }
            _ => false,
        });
        if let Some(position) = existing {
            self.activate(Tab::Page(position), window, cx);
            return;
        }
        let project = self.project.clone();
        let view = cx.new(|cx| RevisionView::new(project, repo, commit, cx));
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &RevisionEvent, window, cx| match event {
                RevisionEvent::OpenDiff { requests, index } => {
                    this.open_diff(requests.clone(), *index, window, cx)
                }
                RevisionEvent::Command(command) => this.run_command(command.clone(), window, cx),
                RevisionEvent::Failed { title, error } => {
                    this.report(title, &Err(error.clone()), window, cx)
                }
            },
        );
        let hash = crate::format::short_hash(&commit, 8);
        self.open_page(
            PageView::Revision(view),
            fill(t().repository_tab, &[("hash", &hash)]).into(),
            IconName::FolderTree,
            subscription,
            window,
            cx,
        );
    }

    /// The files of a commit shown in the active tab.
    pub fn active_revision(&self) -> Option<&Entity<RevisionView>> {
        match self.active_page()? {
            PageView::Revision(view) => Some(view),
            _ => None,
        }
    }

    /// Shows the commits that changed file `path` of repository `repo` in a tab, reusing the
    /// tab that shows them already.
    pub fn open_file_history(
        &mut self,
        repo: usize,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.pages.iter().position(|page| match &page.view {
            PageView::FileHistory(view) => {
                let view = view.read(cx);
                view.repo() == repo && view.path() == path
            }
            _ => false,
        });
        if let Some(position) = existing {
            self.activate(Tab::Page(position), window, cx);
            return;
        }
        let project = self.project.clone();
        let name = file_name(&path);
        let log = self.log.downgrade();
        let view = cx.new(|cx| FileHistoryView::new(project, log, repo, path, cx));
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &FileHistoryEvent, window, cx| match event {
                FileHistoryEvent::OpenDiff { requests, index } => {
                    this.open_diff(requests.clone(), *index, window, cx)
                }
                FileHistoryEvent::Command(command) => this.run_command(command.clone(), window, cx),
                FileHistoryEvent::Failed { title, error } => {
                    this.report(title, &Err(error.clone()), window, cx)
                }
            },
        );
        self.open_page(
            PageView::FileHistory(view),
            fill(t().history_tab, &[("name", &name)]).into(),
            IconName::History,
            subscription,
            window,
            cx,
        );
    }

    /// Shows who last changed each line of file `path` of repository `repo`, as commit
    /// `revision` or the working tree has it, in a tab, reusing the tab that shows it already.
    pub fn open_annotate(
        &mut self,
        repo: usize,
        path: String,
        revision: Option<vcs::ObjectId>,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.pages.iter().position(|page| match &page.view {
            PageView::Annotate(view) => {
                let view = view.read(cx);
                view.repo() == repo && view.path() == path && view.revision() == revision
            }
            _ => false,
        });
        if let Some(position) = existing {
            if let (Some(line), PageView::Annotate(view)) = (line, &self.pages[position].view) {
                view.update(cx, |view, cx| view.reveal_line(line, cx));
            }
            self.activate(Tab::Page(position), window, cx);
            return;
        }
        let project = self.project.clone();
        let name = file_name(&path);
        let title = match revision {
            Some(revision) => fill(
                t().annotate_revision_tab,
                &[
                    ("name", &name),
                    ("hash", &crate::format::short_hash(&revision, 8)),
                ],
            ),
            None => fill(t().annotate_tab, &[("name", &name)]),
        };
        let view = cx.new(|cx| AnnotateView::new(project, repo, path, revision, line, window, cx));
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &AnnotateEvent, window, cx| match event {
                AnnotateEvent::OpenDiff { requests, index } => {
                    this.open_diff(requests.clone(), *index, window, cx)
                }
                AnnotateEvent::Command(command) => this.run_command(command.clone(), window, cx),
            },
        );
        self.open_page(
            PageView::Annotate(view),
            title.into(),
            IconName::TextSearch,
            subscription,
            window,
            cx,
        );
    }

    /// Opens conflicted file `path` of repository `repo` in a merge tab, or shows the one
    /// already open.
    pub fn open_merge(
        &mut self,
        repo: usize,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self.pages.iter().position(|page| match &page.view {
            PageView::Merge(view) => {
                let view = view.read(cx);
                view.repo() == repo && view.path() == path
            }
            _ => false,
        });
        if let Some(position) = existing {
            self.activate(Tab::Page(position), window, cx);
            return;
        }
        let project = self.project.clone();
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        let view = cx.new(|cx| MergeView::new(project, repo, path, window, cx));
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &MergeViewEvent, window, cx| match event {
                MergeViewEvent::Save { text, unresolved } => {
                    this.save_merge(view.clone(), text.clone(), *unresolved, window, cx)
                }
                MergeViewEvent::Cancel => this.close_merge(view, window, cx),
            },
        );
        self.open_page(
            PageView::Merge(view),
            fill(t().merge_tab, &[("name", &name)]).into(),
            IconName::GitMerge,
            subscription,
            window,
            cx,
        );
    }

    fn close_merge(
        &mut self,
        view: &Entity<MergeView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = self
            .pages
            .iter()
            .position(|page| matches!(&page.view, PageView::Merge(shown) if shown == view));
        if let Some(position) = position {
            self.close_page(position, window, cx);
        }
    }

    /// Keeps `text` as the merged file of `view` and closes it, asking first when conflicts
    /// are left.
    fn save_merge(
        &mut self,
        view: Entity<MergeView>,
        text: String,
        unresolved: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (repo, path) = {
            let view = view.read(cx);
            (view.repo(), view.path().to_owned())
        };
        let command = HistoryCommand::SaveMerge { repo, path, text };
        if unresolved == 0 {
            run_history_operation(&self.project, command, cx);
            self.close_merge(&view, window, cx);
            return;
        }
        let project = self.project.clone();
        let workspace = cx.entity().downgrade();
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(
                fill(t().unresolved_title, &[("count", &unresolved)]),
                t().unresolved_detail,
                t().save_anyway,
                move |window, cx| {
                    run_history_operation(&project, command, cx);
                    workspace
                        .update(cx, |this, cx| this.close_merge(&view, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.open_modal(dialog, window, cx);
    }

    /// Opens `view` in a tab of its own and shows it.
    pub fn open_page(
        &mut self,
        view: PageView,
        title: SharedString,
        icon: impl Into<PageIcon>,
        subscription: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pages.push(Page {
            view,
            title,
            icon: icon.into(),
            _subscription: subscription,
        });
        let index = self.pages.len() - 1;
        self.activate(Tab::Page(index), window, cx);
    }

    /// Tells the user how an operation ended: a notice for what it reports and for every
    /// failure, with a way to the console where the commands and their output are. A report
    /// that asks for more, such as how to deal with local changes, gets it asked.
    fn report(
        &mut self,
        title: &SharedString,
        result: &Result<Report, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(report) => {
                if let Some(notice) = &report.notice {
                    let offers_auto_fetch = notice.actions.iter().any(|action| {
                        action.command == Command::Remote(RemoteCommand::EnableAutoFetch)
                    });
                    if offers_auto_fetch {
                        settings::update(cx, |settings| settings.remote.auto_fetch_offers += 1);
                    }
                    let workspace = cx.entity().downgrade();
                    let actions = notice
                        .actions
                        .iter()
                        .map(|action| {
                            let workspace = workspace.clone();
                            let command = action.command.clone();
                            // The command runs after the notices are done with the click,
                            // since it may show a notice of its own.
                            ToastAction::new(action.label.clone(), move |window, cx| {
                                let workspace = workspace.clone();
                                let command = command.clone();
                                window.defer(cx, move |window, cx| {
                                    workspace
                                        .update(cx, |this, cx| {
                                            this.run_command(command, window, cx)
                                        })
                                        .ok();
                                });
                            })
                        })
                        .collect();
                    let kind = notice.kind;
                    let title = notice.title.clone();
                    let detail = notice.detail.clone().map(SharedString::from);
                    self.toasts.update(cx, |toasts, cx| {
                        toasts.show(kind, title, detail, actions, cx)
                    });
                }
                if let Some(next) = report.next.clone() {
                    self.run_command(next, window, cx);
                }
            }
            Err(error) => {
                let workspace = cx.entity().downgrade();
                let show_console = ToastAction::new(t().show_details, move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.activate(Tab::Console, window, cx))
                        .ok();
                });
                let title = fill(t().operation_failed, &[("title", title)]);
                let detail = SharedString::from(error.clone());
                self.toasts.update(cx, |toasts, cx| {
                    toasts.show(
                        ToastKind::Error,
                        title,
                        Some(detail),
                        vec![show_console],
                        cx,
                    )
                });
            }
        }
    }

    pub fn show_notice(&mut self, notice: Notice, window: &mut Window, cx: &mut Context<Self>) {
        self.report(&SharedString::default(), &Ok(notice.into()), window, cx);
    }

    pub fn show_error(
        &mut self,
        title: impl Into<SharedString>,
        error: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.report(&title.into(), &Err(error), window, cx);
    }

    /// Shows file `index` of `requests` in a comparison tab, reusing the tab that shows the
    /// same file.
    pub fn open_diff(
        &mut self,
        requests: Vec<DiffRequest>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = requests.get(index).cloned() else {
            return;
        };
        let existing = self.pages.iter().position(|page| match &page.view {
            PageView::Diff(view) => view
                .read(cx)
                .request()
                .is_some_and(|shown| *shown == request),
            _ => false,
        });
        if let Some(position) = existing {
            self.activate(Tab::Page(position), window, cx);
            return;
        }
        let view = crate::diff::view::open(&self.project, requests, index, cx);
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &DiffViewEvent, window, cx| match event {
                DiffViewEvent::FileChanged(_) => {
                    let request = view.read(cx).request().cloned();
                    if let Some(request) = request
                        && let Some(page) = this.pages.iter_mut().find(
                            |page| matches!(&page.view, PageView::Diff(shown) if shown == view),
                        )
                    {
                        page.title = title_of(&request);
                        page.icon = PageIcon::File(kind_of(&request.path));
                        cx.notify();
                    }
                }
                DiffViewEvent::Failed { title, error } => {
                    this.report(title, &Err(error.clone()), window, cx)
                }
            },
        );
        self.open_page(
            PageView::Diff(view),
            title_of(&request),
            PageIcon::File(kind_of(&request.path)),
            subscription,
            window,
            cx,
        );
    }

    /// Where the keyboard goes when `tab` shows.
    fn focus_of(&self, tab: Tab, cx: &App) -> FocusHandle {
        match tab {
            Tab::Changes => self.commit_panel.read(cx).tree_focus_handle(),
            Tab::Stash => self.stash_panel.focus_handle(cx),
            Tab::Log => self.log.focus_handle(cx),
            Tab::Console => self.console.focus_handle(cx),
            Tab::Worktrees => self.worktrees.focus_handle(cx),
            Tab::Page(index) => match self.pages.get(index) {
                Some(page) => page.view.focus_handle(cx),
                None => self.log.focus_handle(cx),
            },
        }
    }

    /// Shows `tab`, keeping it for the next time the project opens unless it is a page.
    pub fn activate(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = tab;
        if let Some(saved) = tab.saved() {
            self.fixed_tab = tab;
            let root = self.project.read(cx).root().to_path_buf();
            settings::update_project(cx, &root, move |state| state.layout.tab = saved);
        }
        window.focus(&self.focus_of(tab, cx), cx);
        cx.notify();
    }

    fn close_page(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.pages.len() {
            return;
        }
        self.pages.remove(index);
        let next = match self.active_tab {
            Tab::Page(active) if active == index => {
                if self.pages.is_empty() {
                    self.fixed_tab
                } else {
                    Tab::Page(index.min(self.pages.len() - 1))
                }
            }
            Tab::Page(active) if active > index => Tab::Page(active - 1),
            other => other,
        };
        self.activate(next, window, cx);
    }

    /// How the current branches stand against their upstreams.
    fn current_tracking(&self, cx: &App) -> Tracking {
        let project = self.project.read(cx);
        let data = self.log.read(cx).data();
        let mut tracking = Tracking::default();
        for (repo, state) in project.repos().iter().enumerate() {
            let Some(name) = state.refs.head.branch() else {
                continue;
            };
            let has_upstream = state
                .refs
                .branch(name)
                .is_some_and(|branch| branch.upstream.is_some());
            if !has_upstream {
                continue;
            }
            if let Some((ahead, behind)) =
                data.and_then(|data| data.tracking.get(&(repo, name.to_owned())))
            {
                tracking.outgoing += ahead;
                tracking.incoming += behind;
            }
            tracking.not_fetched |= project.not_fetched(repo, name);
            tracking.last_fetch = tracking
                .last_fetch
                .max(crate::remote::incoming::last_fetch(&state.repo));
        }
        tracking
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tracking = self.current_tracking(cx);
        let theme = cx.theme();
        let project = self.project.read(cx);
        let repos = project.repos();
        let branch: SharedString = match repos {
            [single] => single
                .refs
                .head
                .branch()
                .or(single.refs.rebasing.as_deref())
                .unwrap_or("HEAD")
                .to_owned()
                .into(),
            many => fill(t().repository_count, &[("count", &many.len())]).into(),
        };
        let stopped = repos.iter().find_map(|state| state.refs.operation);
        let loading = project.loading();
        let running = project.running().cloned();
        let waiting = project.waiting();
        let project_for_refresh = self.project.clone();
        div()
            .id("title-bar")
            .flex()
            .flex_none()
            .items_center()
            .h(TITLE_BAR_HEIGHT)
            .pr(px(10.))
            .gap(px(10.))
            .child(ui::title_bar_space().flex_none().w(px(70.)).h_full())
            .child(
                ui::title_bar_space()
                    .flex()
                    .items_center()
                    .h_full()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(project.name().to_owned()),
            )
            .child(
                div()
                    .id("branch-widget")
                    .debug_selector(|| "branch-widget".to_owned())
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(26.))
                    .px(px(7.))
                    .rounded(theme.radius)
                    .cursor_pointer()
                    .text_color(theme.text_secondary)
                    .hover(|style| style.bg(theme.hover))
                    .child(Icon::new(IconName::GitBranch).size(px(14.)))
                    .child(branch)
                    .when(tracking.incoming > 0 || tracking.not_fetched, |this| {
                        this.child(
                            div()
                                .id("branch-incoming")
                                .debug_selector(|| "branch-incoming".to_owned())
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(theme.accent_text)
                                .child(Icon::new(IconName::ArrowDown).size(px(11.)))
                                .when(tracking.incoming > 0, |this| {
                                    this.child(arrow_count(tracking.incoming))
                                })
                                .tooltip(ui::Tooltip::text(incoming_tooltip(
                                    tracking.incoming,
                                    tracking.not_fetched,
                                    tracking.last_fetch,
                                ))),
                        )
                    })
                    .when(tracking.outgoing > 0, |this| {
                        this.child(
                            div()
                                .id("branch-outgoing")
                                .debug_selector(|| "branch-outgoing".to_owned())
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(theme.git_added)
                                .child(Icon::new(IconName::ArrowUp).size(px(11.)))
                                .child(arrow_count(tracking.outgoing))
                                .tooltip(ui::Tooltip::text(fill(
                                    t().ahead_tooltip,
                                    &[("count", &tracking.outgoing)],
                                ))),
                        )
                    })
                    .when_some(stopped, |this, operation| {
                        this.child(
                            div()
                                .debug_selector(|| "operation-badge".to_owned())
                                .px(px(5.))
                                .rounded(px(4.))
                                .bg(theme.warning_soft)
                                .text_size(px(11.))
                                .text_color(theme.warning_text)
                                .child(fill(
                                    t().operation_in_progress,
                                    &[("operation", &operation_name(operation))],
                                )),
                        )
                    })
                    .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                    .tooltip(ui::Tooltip::text_with_shortcut(
                        t().branch_popup_tooltip,
                        "⌃⇧`",
                    ))
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                        let position = event.position();
                        this.show_branches(point(position.x - px(12.), px(36.)), window, cx)
                    })),
            )
            .child(
                Button::new("update-project")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowDownToLine)
                    .tooltip(t().update_project_tooltip)
                    .shortcut("⌘T")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let repos = this.all_repos(cx);
                        this.run_remote_command(
                            RemoteCommand::UpdateProject {
                                repos,
                                rebase: None,
                            },
                            window,
                            cx,
                        )
                    })),
            )
            .child(
                Button::new("push")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowUpFromLine)
                    .tooltip(t().push_tooltip)
                    .shortcut("⇧⌘K")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let repos = this.all_repos(cx);
                        this.run_remote_command(
                            RemoteCommand::Push {
                                repos,
                                branch: None,
                                up_to: None,
                            },
                            window,
                            cx,
                        )
                    })),
            )
            .child(ui::title_bar_space().flex_1().h_full())
            .when_some(running, |this, title| {
                this.child(
                    div()
                        .id("running-operation")
                        .debug_selector(|| "running-operation".to_owned())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(theme.text_secondary)
                        .child(
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(theme.brand)
                                .with_animation(
                                    "running-pulse",
                                    Animation::new(Duration::from_millis(1400))
                                        .repeat()
                                        .with_easing(pulsating_between(0.3, 1.)),
                                    |dot, delta| dot.opacity(delta),
                                ),
                        )
                        .child(fill(t().operation_running, &[("title", &title)]))
                        .when(waiting > 0, |this| {
                            this.child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(fill(t().operations_waiting, &[("count", &waiting)])),
                            )
                        }),
                )
            })
            .when_some(loading, |this, count| {
                this.child(div().text_size(px(12.)).text_color(theme.text_muted).child(
                    if count > 0 {
                        fill(t().loading_history, &[("count", &count)])
                    } else {
                        t().loading.to_owned()
                    },
                ))
            })
            .child(
                Button::new("refresh")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .tooltip(t().refresh)
                    .shortcut("⌘R")
                    .on_click(move |_, _, cx| {
                        project_for_refresh.update(cx, |project, cx| {
                            project.reload(cx);
                            project.refresh_changes(cx);
                        })
                    }),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let stashes: usize = self
            .project
            .read(cx)
            .repos()
            .iter()
            .map(|state| state.refs.stashes.len())
            .sum();
        let stash_label = if stashes > 0 {
            format!("{} {stashes}", t().stash)
        } else {
            t().stash.to_owned()
        };
        let mut tabs: Vec<AnyElement> = vec![
            Button::new("tab-changes")
                .ghost()
                .small()
                .label(t().tab_changes)
                .selected(self.active_tab == Tab::Changes)
                .on_click(
                    cx.listener(|this, _, window, cx| this.activate(Tab::Changes, window, cx)),
                )
                .into_any_element(),
            Button::new("tab-stash")
                .ghost()
                .small()
                .label(stash_label)
                .selected(self.active_tab == Tab::Stash)
                .on_click(cx.listener(|this, _, window, cx| this.activate(Tab::Stash, window, cx)))
                .into_any_element(),
            Button::new("tab-log")
                .ghost()
                .small()
                .label(t().tab_log)
                .selected(self.active_tab == Tab::Log)
                .on_click(cx.listener(|this, _, window, cx| this.activate(Tab::Log, window, cx)))
                .into_any_element(),
            Button::new("tab-console")
                .ghost()
                .small()
                .label(t().tab_console)
                .selected(self.active_tab == Tab::Console)
                .on_click(
                    cx.listener(|this, _, window, cx| this.activate(Tab::Console, window, cx)),
                )
                .into_any_element(),
            Button::new("tab-worktrees")
                .ghost()
                .small()
                .label(t().worktrees_tab)
                .selected(self.active_tab == Tab::Worktrees)
                .on_click(
                    cx.listener(|this, _, window, cx| this.activate(Tab::Worktrees, window, cx)),
                )
                .into_any_element(),
        ];
        for (index, tab) in self.pages.iter().enumerate() {
            let active = self.active_tab == Tab::Page(index);
            tabs.push(
                div()
                    .id(("tab-page", index))
                    .debug_selector(move || format!("tab-page-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(22.))
                    .pl(px(8.))
                    .pr(px(3.))
                    .rounded(theme.radius)
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(active, |this| {
                        this.bg(theme.selected).text_color(theme.text)
                    })
                    .when(!active, |this| {
                        this.text_color(theme.text_secondary)
                            .hover(|style| style.bg(theme.hover))
                    })
                    .child(match tab.icon {
                        PageIcon::Plain(icon) => Icon::new(icon).size(px(13.)).into_any_element(),
                        PageIcon::File(kind) => img(kind.image(theme.appearance))
                            .flex_none()
                            .size(px(13.))
                            .into_any_element(),
                    })
                    .child(div().max_w(px(220.)).truncate().child(tab.title.clone()))
                    .child(
                        div()
                            .id(("tab-close", index))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .rounded(px(4.))
                            .hover(|style| style.bg(theme.control))
                            .child(Icon::new(IconName::X).size(px(11.)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_page(index, window, cx)
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate(Tab::Page(index), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(38.))
            .px(px(8.))
            .gap(px(2.))
            .border_b_1()
            .border_color(theme.border)
            .children(tabs)
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let title_bar = self.render_title_bar(cx);
        let tabs = self.render_tabs(cx);
        let content: AnyElement = match self.active_tab {
            Tab::Changes => self.commit_panel.clone().into_any_element(),
            Tab::Stash => self.stash_panel.clone().into_any_element(),
            Tab::Log => self.log.clone().into_any_element(),
            Tab::Console => self.console.clone().into_any_element(),
            Tab::Worktrees => self.worktrees.clone().into_any_element(),
            Tab::Page(index) => match self.pages.get(index) {
                Some(page) => page.view.element(),
                None => self.log.clone().into_any_element(),
            },
        };
        let mut context = KeyContext::default();
        context.add("Workspace");
        div()
            .id("workspace")
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ShowLocalChanges, window, cx| {
                this.activate(Tab::Changes, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusCommitMessage, window, cx| {
                this.focus_commit_message(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                this.project.update(cx, |project, cx| {
                    project.reload(cx);
                    project.refresh_changes(cx);
                })
            }))
            .on_action(cx.listener(|this, _: &ShowBranches, window, cx| {
                this.show_branches(point(px(200.), px(36.)), window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewBranch, window, cx| {
                let repos = this.all_repos(cx);
                this.run_branch_command(BranchCommand::NewBranch { repos, start: None }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &UpdateProject, window, cx| {
                let repos = this.all_repos(cx);
                this.run_remote_command(
                    RemoteCommand::UpdateProject {
                        repos,
                        rebase: None,
                    },
                    window,
                    cx,
                )
            }))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Push, window, cx| {
                let repos = this.all_repos(cx);
                this.run_remote_command(
                    RemoteCommand::Push {
                        repos,
                        branch: None,
                        up_to: None,
                    },
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &Pull, window, cx| {
                let repos = this.all_repos(cx);
                this.run_remote_command(RemoteCommand::Pull { repos }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Fetch, window, cx| {
                let repos = this.all_repos(cx);
                this.run_remote_command(RemoteCommand::Fetch { repos }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTag, window, cx| {
                let repos = this.all_repos(cx);
                this.run_branch_command(
                    BranchCommand::NewTag {
                        repos,
                        target: None,
                    },
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &CheckoutRevision, window, cx| {
                let repos = this.all_repos(cx);
                this.run_branch_command(
                    BranchCommand::CheckoutRevision {
                        repos,
                        revision: None,
                        mode: Mode::Plain,
                    },
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &StashChanges, window, cx| {
                let repos = this.all_repos(cx);
                this.run_stash_command(StashCommand::Save { repos, spec: None }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ManageRemotes, window, cx| {
                this.run_remote_command(
                    RemoteCommand::ManageRemotes {
                        repo: None,
                        adding: false,
                    },
                    window,
                    cx,
                )
            }))
            .on_action(cx.listener(|this, _: &ShowStashes, window, cx| {
                this.activate(Tab::Stash, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ShowLog, window, cx| this.activate(Tab::Log, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowConsole, window, cx| {
                this.activate(Tab::Console, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowWorktrees, window, cx| {
                this.activate(Tab::Worktrees, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.find(window, cx)))
            .when_some(self.active_page_index(), |this, index| {
                this.on_action(cx.listener(move |this, _: &CloseTab, window, cx| {
                    this.close_page(index, window, cx)
                }))
            })
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.page)
            .text_color(theme.text)
            .font_family(theme.font.clone())
            .text_size(px(13.))
            .child(title_bar)
            .child(
                div().flex_1().min_h_0().px(px(8.)).pb(px(8.)).child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .rounded(theme.radius_large)
                        .bg(theme.panel)
                        .border_1()
                        .border_color(theme.border)
                        .overflow_hidden()
                        .child(tabs)
                        .child(div().flex_1().min_h_0().child(content)),
                ),
            )
            .child(self.toasts.clone())
            .children(self.popup.as_ref().map(|popup| popup.render()))
            .children(self.modal.as_ref().map(|modal| modal.render(cx)))
    }
}

fn run_history_operation(project: &Entity<Project>, command: HistoryCommand, cx: &mut App) {
    project.update(cx, |project, cx| {
        project.run_operation(
            command.title(),
            move |context| crate::history::operations::run(context, command),
            cx,
        );
    });
}

/// The last part of a path from the root of the working tree.
fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

/// A file name for a patch from a commit subject: its words joined by dashes.
fn patch_file_stem(subject: &str) -> String {
    let stem: String = subject
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(60)
        .collect();
    if stem.is_empty() {
        "patch".to_owned()
    } else {
        stem
    }
}
