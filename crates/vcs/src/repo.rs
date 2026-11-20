use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

/// A Git repository with a working tree.
pub struct Repo {
    shared: gix::ThreadSafeRepository,
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    name: String,
}

impl Repo {
    /// Opens the repository whose working tree contains `path`.
    pub fn discover(path: &Path) -> Result<Self> {
        let shared = gix::ThreadSafeRepository::discover(path)
            .with_context(|| format!("{} is not inside a Git repository", path.display()))?;
        Self::from_shared(shared)
    }

    /// Opens the repository whose working tree is exactly `root`.
    pub fn open(root: &Path) -> Result<Self> {
        let shared = gix::ThreadSafeRepository::open(root)
            .with_context(|| format!("{} is not a Git repository", root.display()))?;
        Self::from_shared(shared)
    }

    fn from_shared(shared: gix::ThreadSafeRepository) -> Result<Self> {
        let Some(root) = shared.work_dir().map(Path::to_path_buf) else {
            bail!(
                "{} is a bare repository without a working tree",
                shared.git_dir().display()
            );
        };
        let root = root.canonicalize().unwrap_or(root);
        let local = shared.to_thread_local();
        let git_dir = local.git_dir().to_path_buf();
        let common_dir = local.common_dir().to_path_buf();
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        Ok(Self {
            shared,
            root,
            git_dir,
            common_dir,
            name,
        })
    }

    /// A handle for the calling thread, with its own object caches.
    pub fn gix(&self) -> gix::Repository {
        let mut repo = self.shared.to_thread_local();
        repo.object_cache_size_if_unset(32 * 1024 * 1024);
        repo
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The directory shared by every worktree of the repository.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The email commits are made with, from the Git configuration.
    pub fn user_email(&self) -> Option<String> {
        self.gix()
            .config_snapshot()
            .string("user.email")
            .map(|email| email.to_string())
    }

    /// The name commits are made with, from the Git configuration.
    pub fn user_name(&self) -> Option<String> {
        self.gix()
            .config_snapshot()
            .string("user.name")
            .map(|name| name.to_string())
    }

    /// Opens the repository again under the same name, to see what changed in its
    /// configuration since it was opened, such as its remotes.
    pub fn reopen(&self) -> Result<Self> {
        let mut repo = Self::open(&self.root)?;
        repo.name = self.name.clone();
        Ok(repo)
    }

    /// Names the repository after its place inside `workspace`, which reads better than the
    /// folder name when several repositories are open together.
    pub fn set_name_relative_to(&mut self, workspace: &Path) {
        let workspace = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_path_buf());
        if let Ok(relative) = self.root.strip_prefix(&workspace)
            && !relative.as_os_str().is_empty()
        {
            self.name = relative.to_string_lossy().into_owned();
        }
    }
}

const SKIPPED_DIRECTORIES: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".turbo",
    ".venv",
    "venv",
    "__pycache__",
    "Pods",
    "DerivedData",
    ".gradle",
    ".idea",
    ".vscode",
    "vendor",
];

/// Working tree roots of the repositories at or below `folder`: the repository containing
/// `folder` itself, and every repository nested up to `max_depth` folders deep.
pub fn find_repositories(folder: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Ok(repo) = gix::ThreadSafeRepository::discover(folder)
        && let Some(root) = repo.work_dir()
    {
        found.push(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()));
    }
    let mut stack = vec![(folder.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == ".git" {
                if depth > 0 || found.is_empty() {
                    found.push(
                        directory
                            .canonicalize()
                            .unwrap_or_else(|_| directory.clone()),
                    );
                }
                continue;
            }
            if !kind.is_dir()
                || name.starts_with('.')
                || SKIPPED_DIRECTORIES.contains(&name.as_ref())
            {
                continue;
            }
            if depth < max_depth {
                children.push(entry.path());
            }
        }
        children.sort();
        stack.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
    }
    found.sort();
    found.dedup();
    found
}
