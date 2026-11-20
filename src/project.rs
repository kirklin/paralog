use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Subscription, Task};
use notify::Watcher as _;
use rustc_hash::FxHashSet;
use ui::ToastKind;
use vcs::command::{Console, ConsoleLine, GitCommand, Output, Stream};
use vcs::history::CommitStore;
use vcs::refs::{self, Refs};

use crate::changes::model::LocalChanges;
use crate::commands::Command;
use crate::i18n::t;
use crate::log::model::RefKind;
use crate::remote::incoming::{self, RemoteTips};
use crate::settings::{FetchTags, IncomingCheck, SettingsStore};

/// One repository of the project and what was last read from it.
#[derive(Clone)]
pub struct RepoState {
    pub repo: Arc<vcs::Repo>,
    pub refs: Arc<Refs>,
    pub store: Arc<CommitStore>,
}

/// A link under a notice that runs a command, such as restoring a deleted branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeAction {
    pub label: String,
    pub command: Command,
}

/// What an operation tells the user when it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: ToastKind,
    pub title: String,
    pub detail: Option<String>,
    pub actions: Vec<NoticeAction>,
}

impl Notice {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Success,
            title: title.into(),
            detail: None,
            actions: Vec::new(),
        }
    }

    /// A notice about something that went wrong in a way the operation expected.
    pub fn error(title: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Error,
            ..Self::new(title)
        }
    }

    pub fn info(title: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Info,
            ..Self::new(title)
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn action(mut self, label: impl Into<String>, command: impl Into<Command>) -> Self {
        self.actions.push(NoticeAction {
            label: label.into(),
            command: command.into(),
        });
        self
    }
}

/// How an operation ended: what to tell the user and what to do next, such as asking how
/// to deal with local changes in the way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub notice: Option<Notice>,
    pub next: Option<Command>,
}

impl Report {
    pub fn next(command: impl Into<Command>) -> Self {
        Self {
            notice: None,
            next: Some(command.into()),
        }
    }
}

impl From<Notice> for Report {
    fn from(notice: Notice) -> Self {
        Self {
            notice: Some(notice),
            next: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectEvent {
    /// New refs and history were read.
    HistoryChanged,
    LoadStarted,
    LoadFailed(String),
    /// A git command printed something.
    ConsoleChanged,
    /// Operation `id` ended.
    OperationFinished {
        id: u64,
        title: SharedString,
        result: Result<Report, String>,
    },
    /// The favorite branches changed.
    FavoritesChanged,
    /// A check of the remotes learned where their branches are.
    RemotesChecked,
}

/// What an operation can do while it runs off the main thread.
pub struct OperationContext {
    pub repos: Vec<RepoState>,
    pub console: Console,
    /// Which tags fetching brings, as the settings said when the operation started.
    pub fetch_tags: FetchTags,
}

impl OperationContext {
    /// Runs `git fetch` with `args` in repository `repo`, bringing the tags the settings ask
    /// for, and fails when git does.
    pub fn fetch(&self, repo: usize, args: &[&str]) -> Result<Output> {
        self.git(repo, |git| {
            git.arg("fetch").args(args).args(self.fetch_tags.flag())
        })
    }

    /// Runs git in repository `repo` and fails when git does.
    pub fn git(
        &self,
        repo: usize,
        command: impl FnOnce(GitCommand) -> GitCommand,
    ) -> Result<Output> {
        let state = &self.repos[repo];
        let command = command(GitCommand::new(state.repo.root()));
        vcs::command::run_checked(&command, state.repo.name(), &self.console)
    }

    /// Runs git in repository `repo` and returns whatever it did.
    pub fn git_unchecked(
        &self,
        repo: usize,
        command: impl FnOnce(GitCommand) -> GitCommand,
    ) -> Result<Output> {
        let state = &self.repos[repo];
        let command = command(GitCommand::new(state.repo.root()));
        vcs::command::run(&command, state.repo.name(), &self.console)
    }

    /// `git` with `args` in repository `repo`, ready to run.
    pub fn command<I, S>(&self, repo: usize, args: I) -> GitCommand
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        GitCommand::new(self.repos[repo].repo.root()).args(args)
    }

    /// Runs `command` in repository `repo` and returns whatever it did.
    pub fn run(&self, repo: usize, command: &GitCommand) -> Result<Output> {
        vcs::command::run(command, self.repos[repo].repo.name(), &self.console)
    }
}

type OperationFn = Box<dyn FnOnce(&OperationContext) -> Result<Report> + Send>;

struct PendingOperation {
    id: u64,
    title: SharedString,
    run: OperationFn,
}

/// What a changed path on disk means for one of the repositories.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Touched {
    Nothing,
    /// Refs, `HEAD` or the state of a merge or rebase.
    Refs(usize),
    /// The index or the ignore rules.
    Index(usize),
    /// A path in the working tree.
    Worktree(usize, String),
}

/// The folders of each repository: its working tree, its own Git folder and the one its
/// worktrees share.
#[derive(Clone)]
struct Locations {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

fn classify(path: &Path, locations: &[Locations]) -> Touched {
    let inside_git = |relative: &Path, repo: usize| {
        let text = relative.to_string_lossy().replace('\\', "/");
        let first = text.split('/').next().unwrap_or("");
        if matches!(first, "objects" | "logs" | "hooks" | "lfs")
            || first.starts_with("paralog-commit-")
            || text.ends_with(".lock")
            || text.is_empty()
        {
            Touched::Nothing
        } else if text == "index" || text == "info/exclude" {
            Touched::Index(repo)
        } else {
            Touched::Refs(repo)
        }
    };
    for (repo, location) in locations.iter().enumerate() {
        if let Ok(relative) = path.strip_prefix(&location.git_dir) {
            return inside_git(relative, repo);
        }
    }
    for (repo, location) in locations.iter().enumerate() {
        if let Ok(relative) = path.strip_prefix(&location.common_dir) {
            return inside_git(relative, repo);
        }
    }
    let owner = locations
        .iter()
        .enumerate()
        .filter(|(_, location)| path.starts_with(&location.root))
        .max_by_key(|(_, location)| location.root.components().count());
    match owner {
        Some((repo, location)) => {
            let relative = path
                .strip_prefix(&location.root)
                .expect("the path is inside the root");
            let text = relative.to_string_lossy().replace('\\', "/");
            if text.is_empty() || text == ".git" {
                Touched::Nothing
            } else {
                Touched::Worktree(repo, text)
            }
        }
        None => Touched::Nothing,
    }
}

/// The folder opened holds no Git repository, nor is it inside one.
#[derive(Debug)]
pub struct NoRepository(pub PathBuf);

impl std::fmt::Display for NoRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} has no Git repository", self.0.display())
    }
}

impl std::error::Error for NoRepository {}

/// A folder opened in a window, with every Git repository inside it.
pub struct Project {
    root: PathBuf,
    name: String,
    repos: Vec<RepoState>,
    changes: Entity<LocalChanges>,
    loading: Option<Arc<AtomicUsize>>,
    load_error: Option<String>,
    cancel: Arc<AtomicBool>,
    console: Console,
    /// Set when the console gets lines the views have not been told about.
    console_dirty: Arc<AtomicBool>,
    running: Option<SharedString>,
    queue: VecDeque<PendingOperation>,
    next_operation: u64,
    favorites: FxHashSet<(RefKind, String)>,
    /// Where the remotes' branches are, as the last check of the remotes found.
    remote_tips: RemoteTips,
    /// How the remotes are checked now and then, as the settings said when the checks were
    /// set up.
    remote_check: IncomingCheck,
    /// The fetch in the background that waits or runs, by its operation id.
    background_fetch: Option<u64>,
    _load: Option<Task<()>>,
    _progress: Option<Task<()>>,
    _operation: Option<Task<()>>,
    _console: Task<()>,
    _watcher: Option<notify::RecommendedWatcher>,
    _watch: Option<Task<()>>,
    _ignore_check: Option<Task<()>>,
    _remote_checks: Option<Task<()>>,
    _remote_listing: Option<Task<()>>,
    _settings: Option<Subscription>,
}

impl EventEmitter<ProjectEvent> for Project {}

impl Project {
    /// Opens `root`, starts reading the history and the working trees of its repositories,
    /// and watches them for changes.
    pub fn open(root: &Path, cx: &mut App) -> Result<Entity<Self>> {
        let root = root
            .canonicalize()
            .with_context(|| format!("{} can be found", root.display()))?;
        let paths = vcs::find_repositories(&root, 4);
        if paths.is_empty() {
            return Err(NoRepository(root).into());
        }
        let mut repos = Vec::new();
        for path in paths {
            let mut repo = vcs::Repo::open(&path)?;
            if !repos.is_empty() || path != root {
                repo.set_name_relative_to(&root);
            }
            repos.push(RepoState {
                refs: Arc::new(refs::read(&repo.gix())?),
                repo: Arc::new(repo),
                store: Arc::new(CommitStore::default()),
            });
        }
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let saved = crate::settings::project(cx, &root);
        vcs::command::set_project_program(&root, saved.git.clone());
        let favorites = match saved.favorites {
            Some(saved) => saved
                .into_iter()
                .map(|favorite| (favorite.kind, favorite.name))
                .collect(),
            None => main_line(&repos),
        };
        let project = cx.new(|cx| {
            // Commands print from threads of their own, so the views learn about new lines
            // on the next tick of the main thread, and at once when an operation ends.
            let console = Console::default();
            let console_dirty = Arc::new(AtomicBool::new(false));
            console.subscribe({
                let dirty = console_dirty.clone();
                move || dirty.store(true, Ordering::Relaxed)
            });
            let console_task = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let flushed =
                        this.update(cx, |project: &mut Project, cx| project.flush_console(cx));
                    if flushed.is_err() {
                        break;
                    }
                }
            });
            let mut project = Self {
                root,
                name,
                repos,
                changes: cx.new(|_| LocalChanges::new()),
                loading: None,
                load_error: None,
                cancel: Arc::new(AtomicBool::new(false)),
                console,
                console_dirty,
                running: None,
                queue: VecDeque::new(),
                next_operation: 0,
                favorites,
                remote_tips: RemoteTips::default(),
                remote_check: IncomingCheck::None,
                background_fetch: None,
                _load: None,
                _progress: None,
                _operation: None,
                _console: console_task,
                _watcher: None,
                _watch: None,
                _ignore_check: None,
                _remote_checks: None,
                _remote_listing: None,
                _settings: None,
            };
            project.reload(cx);
            project.refresh_changes(cx);
            project.schedule_remote_checks(cx);
            project._settings = Some(cx.observe_global::<SettingsStore>(|this, cx| {
                if crate::settings::get(cx).remote.incoming != this.remote_check {
                    this.schedule_remote_checks(cx);
                }
            }));
            project
        });
        project.update(cx, |project, cx| project.watch(cx))?;
        Ok(project)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn repos(&self) -> &[RepoState] {
        &self.repos
    }

    pub fn changes(&self) -> &Entity<LocalChanges> {
        &self.changes
    }

    pub fn console(&self) -> &Console {
        &self.console
    }

    pub fn favorites(&self) -> &FxHashSet<(RefKind, String)> {
        &self.favorites
    }

    pub fn is_favorite(&self, kind: RefKind, name: &str) -> bool {
        self.favorites.contains(&(kind, name.to_owned()))
    }

    /// Marks a branch or tag as a favorite or takes the mark off, keeping the favorites for
    /// the next time the project opens.
    pub fn toggle_favorite(&mut self, kind: RefKind, name: &str, cx: &mut Context<Self>) {
        let key = (kind, name.to_owned());
        if !self.favorites.remove(&key) {
            self.favorites.insert(key);
        }
        let mut favorites: Vec<crate::settings::Favorite> = self
            .favorites
            .iter()
            .map(|(kind, name)| crate::settings::Favorite {
                kind: *kind,
                name: name.clone(),
            })
            .collect();
        favorites.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
        crate::settings::update_project(cx, &self.root, |state| state.favorites = Some(favorites));
        cx.emit(ProjectEvent::FavoritesChanged);
        cx.notify();
    }

    fn flush_console(&mut self, cx: &mut Context<Self>) {
        if self.console_dirty.swap(false, Ordering::Relaxed) {
            cx.emit(ProjectEvent::ConsoleChanged);
        }
    }

    /// The operation running now.
    pub fn running(&self) -> Option<&SharedString> {
        self.running.as_ref()
    }

    /// How many operations wait for the running one to end.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }

    /// How many commits the running load has read, while one runs.
    pub fn loading(&self) -> Option<usize> {
        self.loading
            .as_ref()
            .map(|count| count.load(Ordering::Relaxed))
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// Runs `run` off the main thread after the operations already waiting, then reads the
    /// repositories again. `title` names it while it runs and in the notice it leaves. The
    /// returned id comes back with [`ProjectEvent::OperationFinished`].
    pub fn run_operation(
        &mut self,
        title: impl Into<SharedString>,
        run: impl FnOnce(&OperationContext) -> Result<Report> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_operation;
        self.next_operation += 1;
        self.queue.push_back(PendingOperation {
            id,
            title: title.into(),
            run: Box::new(run),
        });
        self.start_next_operation(cx);
        id
    }

    fn start_next_operation(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(operation) = self.queue.pop_front() else {
            return;
        };
        let context = self.operation_context(cx);
        self.running = Some(operation.title.clone());
        cx.notify();
        let id = operation.id;
        let title = operation.title;
        let run = operation.run;
        let task = cx.background_spawn(async move { run(&context) });
        self._operation = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.running = None;
                if this.background_fetch == Some(id) {
                    this.background_fetch = None;
                }
                this.changes
                    .update(cx, |changes, _| changes.operation_finished(id));
                this.flush_console(cx);
                cx.emit(ProjectEvent::OperationFinished {
                    id,
                    title,
                    result: result.map_err(|error| format!("{error:#}")),
                });
                this.reload(cx);
                this.refresh_changes(cx);
                this.start_next_operation(cx);
            })
            .ok();
        }));
    }

    fn operation_context(&self, cx: &App) -> OperationContext {
        OperationContext {
            repos: self.repos.clone(),
            console: self.console.clone(),
            fetch_tags: crate::settings::get(cx).remote.fetch_tags,
        }
    }

    /// Where the remotes' branches are, as the last check of the remotes found.
    pub fn remote_tips(&self) -> &RemoteTips {
        &self.remote_tips
    }

    /// Whether the branch local branch `name` of repository `repo` tracks moved, at its
    /// remote, to a commit that isn't fetched yet.
    pub fn not_fetched(&self, repo: usize, name: &str) -> bool {
        incoming::not_fetched(&self.remote_tips, repo, &self.repos[repo].refs, name)
    }

    /// Checks the remotes now and then the way the settings say, the first time soon.
    fn schedule_remote_checks(&mut self, cx: &mut Context<Self>) {
        let check = crate::settings::get(cx).remote.incoming;
        self.remote_check = check;
        self._remote_checks = (check != IncomingCheck::None).then(|| {
            cx.spawn(async move |this, cx| {
                let mut delay = incoming::FIRST_CHECK;
                loop {
                    cx.background_executor().timer(delay).await;
                    delay = incoming::CHECK_INTERVAL;
                    if this
                        .update(cx, |this, cx| this.check_remotes(check, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
    }

    /// Fetches from the remotes, or asks them where their branches are, without asking the
    /// user anything.
    fn check_remotes(&mut self, check: IncomingCheck, cx: &mut Context<Self>) {
        match check {
            IncomingCheck::None => {}
            // A fetch waits for the user's operations, and they wait for it, since both
            // write the same refs.
            IncomingCheck::Fetch => {
                if self.background_fetch.is_none() {
                    let id = self.run_operation(
                        t().fetching_in_background,
                        |context| {
                            incoming::fetch_quietly(context)?;
                            Ok(Report::default())
                        },
                        cx,
                    );
                    self.background_fetch = Some(id);
                }
            }
            IncomingCheck::LsRemote => {
                let context = self.operation_context(cx);
                let listed =
                    cx.background_spawn(async move { incoming::list_remote_tips(&context) });
                self._remote_listing = Some(cx.spawn(async move |this, cx| {
                    let listed = listed.await;
                    this.update(cx, |this, cx| {
                        match listed {
                            Ok(tips) => {
                                this.remote_tips = tips;
                                cx.emit(ProjectEvent::RemotesChecked);
                            }
                            // Git didn't start; what went wrong goes where its output goes.
                            Err(error) => {
                                this.console.push(ConsoleLine::Output {
                                    stream: Stream::Stderr,
                                    text: format!("{error:#}"),
                                });
                                this.flush_console(cx);
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                }));
            }
        }
    }

    /// Reads the working trees again.
    pub fn refresh_changes(&mut self, cx: &mut Context<Self>) {
        let repos = self.repos.clone();
        self.changes
            .update(cx, |changes, cx| changes.refresh(repos, cx));
    }

    /// Reads refs again and the commits that are new since the last read.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let counter = Arc::new(AtomicUsize::new(0));
        self.loading = Some(counter.clone());
        self.load_error = None;
        cx.emit(ProjectEvent::LoadStarted);
        cx.notify();

        let previous: Vec<RepoState> = self.repos.clone();
        let load = cx.background_spawn(async move { load_all(previous, &cancel, &counter) });
        self._load = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |this, cx| {
                this.loading = None;
                this._progress = None;
                match result {
                    Ok(Some(repos)) => {
                        let operations_changed = repos
                            .iter()
                            .zip(&this.repos)
                            .any(|(new, old)| new.refs.operation != old.refs.operation);
                        this.repos = repos;
                        cx.emit(ProjectEvent::HistoryChanged);
                        if operations_changed {
                            this.refresh_changes(cx);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let message = format!("{error:#}");
                        this.load_error = Some(message.clone());
                        cx.emit(ProjectEvent::LoadFailed(message));
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        self._progress = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    fn locations(&self) -> Vec<Locations> {
        self.repos
            .iter()
            .map(|state| Locations {
                root: state.repo.root().to_path_buf(),
                git_dir: state
                    .repo
                    .git_dir()
                    .canonicalize()
                    .unwrap_or_else(|_| state.repo.git_dir().to_path_buf()),
                common_dir: state
                    .repo
                    .common_dir()
                    .canonicalize()
                    .unwrap_or_else(|_| state.repo.common_dir().to_path_buf()),
            })
            .collect()
    }

    /// Watches the working trees and Git folders. The watcher's thread only collects the
    /// changed paths; the main thread takes them a few times a second and reads again what
    /// they affect.
    fn watch(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let pending: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let mut watcher = notify::recommended_watcher({
            let pending = pending.clone();
            move |event: notify::Result<notify::Event>| {
                if let Ok(event) = event
                    && !event.kind.is_access()
                {
                    pending
                        .lock()
                        .expect("the list of changed paths is intact")
                        .extend(event.paths);
                }
            }
        })
        .context("the file system can be watched")?;
        let locations = self.locations();
        let mut watched: Vec<PathBuf> = Vec::new();
        for location in &locations {
            for folder in [&location.root, &location.common_dir, &location.git_dir] {
                if watched.iter().any(|done| folder.starts_with(done)) {
                    continue;
                }
                watcher
                    .watch(folder, notify::RecursiveMode::Recursive)
                    .with_context(|| format!("{} can be watched", folder.display()))?;
                watched.push(folder.clone());
            }
        }
        self._watcher = Some(watcher);
        self._watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let paths = std::mem::take(
                    &mut *pending.lock().expect("the list of changed paths is intact"),
                );
                let checked = this.update(cx, |this, cx| {
                    if !paths.is_empty() {
                        this.files_changed(paths, &locations, cx);
                    }
                });
                if checked.is_err() {
                    break;
                }
            }
        }));
        Ok(())
    }

    fn files_changed(
        &mut self,
        paths: Vec<PathBuf>,
        locations: &[Locations],
        cx: &mut Context<Self>,
    ) {
        let mut refs = false;
        let mut index = false;
        let mut worktree: Vec<(usize, String)> = Vec::new();
        for path in &paths {
            match classify(path, locations) {
                Touched::Nothing => {}
                Touched::Refs(_) => refs = true,
                Touched::Index(_) => index = true,
                Touched::Worktree(repo, path) => worktree.push((repo, path)),
            }
        }
        if refs {
            self.reload(cx);
        }
        if refs || index {
            self.refresh_changes(cx);
            return;
        }
        if worktree.is_empty() {
            return;
        }
        let repos = self.repos.clone();
        let check = cx.background_spawn(async move {
            for (repo, state) in repos.iter().enumerate() {
                let paths: Vec<String> = worktree
                    .iter()
                    .filter(|(owner, _)| *owner == repo)
                    .map(|(_, path)| path.clone())
                    .collect();
                if !paths.is_empty() && vcs::status::any_relevant(&state.repo, &paths)? {
                    return anyhow::Ok(true);
                }
            }
            Ok(false)
        });
        self._ignore_check = Some(cx.spawn(async move |this, cx| {
            let relevant = check.await;
            this.update(cx, |this, cx| {
                if relevant.unwrap_or(true) {
                    this.refresh_changes(cx);
                }
            })
            .ok();
        }));
    }
}

/// The favorites of a project whose favorites were never changed: `main` or `master`, and
/// the default branch of `origin`.
fn main_line(repos: &[RepoState]) -> FxHashSet<(RefKind, String)> {
    let mut favorites = FxHashSet::default();
    for state in repos {
        for name in ["main", "master"] {
            if state.refs.branch(name).is_some() {
                favorites.insert((RefKind::Local, name.to_owned()));
            }
        }
        if let Some(default) = state.refs.default_branch() {
            let kind = if state.refs.remote_branch(&default).is_some() {
                RefKind::Remote
            } else {
                RefKind::Local
            };
            favorites.insert((kind, default));
        }
    }
    favorites
}

fn load_all(
    previous: Vec<RepoState>,
    cancel: &AtomicBool,
    counter: &AtomicUsize,
) -> Result<Option<Vec<RepoState>>> {
    let mut repos = Vec::with_capacity(previous.len());
    let mut done = 0usize;
    for state in previous {
        // Opened again, the repository shows changes to its configuration, such as remotes.
        let repo = Arc::new(state.repo.reopen()?);
        let refs = refs::read(&repo.gix())?;
        let mut store = Arc::unwrap_or_clone(state.store);
        let read = store.load(&repo, &refs.tips(), cancel, |read| {
            counter.store(done + read, Ordering::Relaxed);
        })?;
        let Some(read) = read else {
            return Ok(None);
        };
        done += read;
        repos.push(RepoState {
            repo,
            refs: Arc::new(refs),
            store: Arc::new(store),
        });
    }
    Ok(Some(repos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_changed_paths_into_what_they_affect() {
        let locations = [
            Locations {
                root: PathBuf::from("/work/app"),
                git_dir: PathBuf::from("/work/app/.git"),
                common_dir: PathBuf::from("/work/app/.git"),
            },
            Locations {
                root: PathBuf::from("/work/app/vendor/lib"),
                git_dir: PathBuf::from("/work/app/vendor/lib/.git"),
                common_dir: PathBuf::from("/work/app/vendor/lib/.git"),
            },
        ];
        let touched = |path: &str| classify(Path::new(path), &locations);
        assert_eq!(
            touched("/work/app/src/main.rs"),
            Touched::Worktree(0, "src/main.rs".into())
        );
        assert_eq!(
            touched("/work/app/vendor/lib/a.c"),
            Touched::Worktree(1, "a.c".into())
        );
        assert_eq!(touched("/work/app/.git/index"), Touched::Index(0));
        assert_eq!(touched("/work/app/.git/refs/heads/main"), Touched::Refs(0));
        assert_eq!(touched("/work/app/.git/HEAD"), Touched::Refs(0));
        assert_eq!(
            touched("/work/app/vendor/lib/.git/packed-refs"),
            Touched::Refs(1)
        );
        assert_eq!(touched("/work/app/.git/objects/ab/cdef"), Touched::Nothing);
        assert_eq!(touched("/work/app/.git/index.lock"), Touched::Nothing);
        assert_eq!(
            touched("/work/app/.git/paralog-commit-x1/index"),
            Touched::Nothing
        );
        assert_eq!(touched("/elsewhere/file"), Touched::Nothing);
    }
}
