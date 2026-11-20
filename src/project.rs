use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Result;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Task};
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
}

/// A folder opened in a window, with every Git repository inside it.
pub struct Project {
    root: PathBuf,
    name: String,
    repos: Vec<RepoState>,
    loading: Option<Arc<AtomicUsize>>,
    load_error: Option<String>,
    cancel: Arc<AtomicBool>,
    _load: Option<Task<()>>,
    _progress: Option<Task<()>>,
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
            let mut project = Self {
                root,
                name,
                repos,
                loading: None,
                load_error: None,
                cancel: Arc::new(AtomicBool::new(false)),
                _load: None,
                _progress: None,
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

    /// How many commits the running load has read, while one runs.
    pub fn loading(&self) -> Option<usize> {
        self.loading
            .as_ref()
            .map(|count| count.load(Ordering::Relaxed))
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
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
