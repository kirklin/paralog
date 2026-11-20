use std::path::PathBuf;

use anyhow::{Context as _, Result};
use bstr::ByteSlice;

use crate::refs::{Head, read_head};

/// A working tree of a repository: the main one, or one added with `git worktree add`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    /// Where its files are checked out.
    pub path: PathBuf,
    /// What it has checked out; `None` when its folder is gone.
    pub head: Option<Head>,
    /// Whether this is the working tree the repository was cloned or created in.
    pub main: bool,
    /// Why the working tree is locked against being removed, when it is.
    pub locked: Option<String>,
    /// Whether its folder is gone, so Git can forget it.
    pub prunable: bool,
}

/// The working trees of the repository `repo` belongs to: the main one first, then the ones
/// added later. A bare repository has no main one.
pub fn worktrees(repo: &gix::Repository) -> Result<Vec<Worktree>> {
    let mut found = Vec::new();
    let main = repo
        .main_repo()
        .context("the main working tree can be opened")?;
    if let Some(path) = main.workdir() {
        found.push(Worktree {
            path: path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            head: Some(read_head(&main)?),
            main: true,
            locked: None,
            prunable: false,
        });
    }
    for proxy in repo
        .worktrees()
        .context("the working trees can be listed")?
    {
        let locked = proxy.is_locked().then(|| {
            proxy
                .lock_reason()
                .map(|reason| reason.to_str_lossy().into_owned())
                .unwrap_or_default()
        });
        let prunable = proxy.is_prunable();
        let path = proxy
            .base()
            .context("the folder of a working tree can be read")?;
        let path = path.canonicalize().unwrap_or(path);
        let head = if prunable {
            None
        } else {
            let opened = proxy
                .into_repo_with_possibly_inaccessible_worktree()
                .with_context(|| format!("the working tree {} can be opened", path.display()))?;
            Some(read_head(&opened)?)
        };
        found.push(Worktree {
            path,
            head,
            main: false,
            locked,
            prunable,
        });
    }
    Ok(found)
}
