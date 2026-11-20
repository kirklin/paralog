use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Result;
use futures::StreamExt as _;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Task};
use vcs::command::{Console, GitCommand, Output};
use vcs::history::CommitStore;
use vcs::refs::{self, Refs};

/// One repository of the project and what was last read from it.
#[derive(Clone)]
pub struct RepoState {
    pub repo: Arc<vcs::Repo>,
    pub refs: Arc<Refs>,
    pub store: Arc<CommitStore>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectEvent {
    /// New refs and history were read.
    HistoryChanged,
    LoadStarted,
    LoadFailed(String),
    /// A git command printed something.
    ConsoleChanged,
    /// An operation ended; `Ok` holds what to tell the user, if anything.
    OperationFinished {
        title: SharedString,
        result: Result<Option<String>, String>,
    },
}

/// What an operation can do while it runs off the main thread.
pub struct OperationContext {
    pub repos: Vec<RepoState>,
    pub console: Console,
}

impl OperationContext {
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
}

type OperationFn = Box<dyn FnOnce(&OperationContext) -> Result<Option<String>> + Send>;

struct PendingOperation {
    title: SharedString,
    run: OperationFn,
}

/// A folder opened in a window, with every Git repository inside it.
pub struct Project {
    root: PathBuf,
    name: String,
    repos: Vec<RepoState>,
    loading: Option<Arc<AtomicUsize>>,
    load_error: Option<String>,
    cancel: Arc<AtomicBool>,
    console: Console,
    running: Option<SharedString>,
    queue: VecDeque<PendingOperation>,
    _load: Option<Task<()>>,
    _progress: Option<Task<()>>,
    _operation: Option<Task<()>>,
    _console: Task<()>,
}

impl EventEmitter<ProjectEvent> for Project {}

impl Project {
    /// Opens `root` and starts reading the history of its repositories.
    pub fn open(root: &Path, cx: &mut App) -> Result<Entity<Self>> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let paths = vcs::find_repositories(&root, 4);
        anyhow::ensure!(
            !paths.is_empty(),
            "{} has no Git repository",
            root.display()
        );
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
        Ok(cx.new(|cx| {
            let console = Console::default();
            let (sender, mut receiver) = futures::channel::mpsc::unbounded::<()>();
            console.subscribe(move || {
                sender.unbounded_send(()).ok();
            });
            let console_task = cx.spawn(async move |this, cx| {
                while receiver.next().await.is_some() {
                    while receiver.try_recv().is_ok() {}
                    if this
                        .update(cx, |_, cx| cx.emit(ProjectEvent::ConsoleChanged))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let mut project = Self {
                root,
                name,
                repos,
                loading: None,
                load_error: None,
                cancel: Arc::new(AtomicBool::new(false)),
                console,
                running: None,
                queue: VecDeque::new(),
                _load: None,
                _progress: None,
                _operation: None,
                _console: console_task,
            };
            project.reload(cx);
            project
        }))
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

    pub fn console(&self) -> &Console {
        &self.console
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
    /// repositories again. `title` names it while it runs and in the notice it leaves.
    pub fn run_operation(
        &mut self,
        title: impl Into<SharedString>,
        run: impl FnOnce(&OperationContext) -> Result<Option<String>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.queue.push_back(PendingOperation {
            title: title.into(),
            run: Box::new(run),
        });
        self.start_next_operation(cx);
    }

    fn start_next_operation(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(operation) = self.queue.pop_front() else {
            return;
        };
        let context = OperationContext {
            repos: self.repos.clone(),
            console: self.console.clone(),
        };
        self.running = Some(operation.title.clone());
        cx.notify();
        let title = operation.title;
        let run = operation.run;
        let task = cx.background_spawn(async move { run(&context) });
        self._operation = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.running = None;
                cx.emit(ProjectEvent::OperationFinished {
                    title,
                    result: result.map_err(|error| format!("{error:#}")),
                });
                this.reload(cx);
                this.start_next_operation(cx);
            })
            .ok();
        }));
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
                        this.repos = repos;
                        cx.emit(ProjectEvent::HistoryChanged);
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
}

fn load_all(
    previous: Vec<RepoState>,
    cancel: &AtomicBool,
    counter: &AtomicUsize,
) -> Result<Option<Vec<RepoState>>> {
    let mut repos = Vec::with_capacity(previous.len());
    let mut done = 0usize;
    for state in previous {
        let refs = refs::read(&state.repo.gix())?;
        let mut store = Arc::unwrap_or_clone(state.store);
        let read = store.load(&state.repo, &refs.tips(), cancel, |read| {
            counter.store(done + read, Ordering::Relaxed);
        })?;
        let Some(read) = read else {
            return Ok(None);
        };
        done += read;
        repos.push(RepoState {
            repo: state.repo,
            refs: Arc::new(refs),
            store: Arc::new(store),
        });
    }
    Ok(Some(repos))
}
