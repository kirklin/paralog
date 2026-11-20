pub mod dialog;
pub mod view;

use std::path::{Path, PathBuf};

use anyhow::Result;
use gpui::SharedString;

use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};

/// Something to do with the working trees of a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeCommand {
    /// Asks where to add a working tree to repository `repo` and what it checks out,
    /// suggesting branch `branch`.
    New {
        repo: usize,
        branch: Option<String>,
    },
    /// Adds a working tree at `path` checking out branch `branch`: a new one made from
    /// `start` when `new_branch`, an existing one otherwise. Opens it after when `open`.
    Add {
        repo: usize,
        path: PathBuf,
        branch: String,
        new_branch: bool,
        start: Option<String>,
        open: bool,
    },
    /// Removes the working tree at `path`, asking first unless `confirmed`. With `force` its
    /// uncommitted changes go too.
    Remove {
        repo: usize,
        path: PathBuf,
        force: bool,
        confirmed: bool,
    },
    /// Forgets the working trees whose folders are gone.
    Prune {
        repo: usize,
    },
    Lock {
        repo: usize,
        path: PathBuf,
    },
    Unlock {
        repo: usize,
        path: PathBuf,
    },
    /// Opens the working tree at `path` in a window of its own.
    Open {
        path: PathBuf,
    },
}

impl WorktreeCommand {
    pub fn title(&self) -> SharedString {
        match self {
            WorktreeCommand::New { .. } | WorktreeCommand::Add { .. } => t().new_worktree.into(),
            WorktreeCommand::Remove { path, .. } => {
                fill(t().removing_worktree, &[("name", &folder_name(path))]).into()
            }
            WorktreeCommand::Prune { .. } => t().prune_worktrees.into(),
            WorktreeCommand::Lock { .. } => t().lock_worktree.into(),
            WorktreeCommand::Unlock { .. } => t().unlock_worktree.into(),
            WorktreeCommand::Open { .. } => t().open_in_new_window.into(),
        }
    }
}

/// The last part of a working tree's path.
pub fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Does what a working tree command asks with git, once nothing is left to ask.
pub fn run(context: &OperationContext, command: WorktreeCommand) -> Result<Report> {
    match command {
        WorktreeCommand::Add {
            repo,
            path,
            branch,
            new_branch,
            start,
            open,
        } => {
            context.git(repo, |git| {
                let git = git.args(["worktree", "add"]);
                if new_branch {
                    git.args(["-b", &branch]).arg(&path).args(start.as_deref())
                } else {
                    git.arg(&path).arg(&branch)
                }
            })?;
            let notice = Notice::new(fill(
                t().worktree_added,
                &[("name", &folder_name(&path)), ("branch", &branch)],
            ));
            Ok(Report {
                notice: Some(notice),
                next: open.then(|| WorktreeCommand::Open { path }.into()),
            })
        }
        WorktreeCommand::Remove {
            repo, path, force, ..
        } => {
            let command = context.command(repo, ["worktree", "remove"]);
            let command = if force {
                command.arg("--force")
            } else {
                command
            };
            let command = command.arg(&path);
            let output = context.run(repo, &command)?;
            if output.success() {
                return Ok(Notice::new(fill(
                    t().worktree_removed,
                    &[("name", &folder_name(&path))],
                ))
                .into());
            }
            if force {
                return Err(output
                    .check(&command)
                    .expect_err("a command that failed fails its check"));
            }
            Ok(Notice::error(fill(
                t().worktree_not_removed,
                &[("name", &folder_name(&path))],
            ))
            .detail(output.stderr.trim().to_owned())
            .action(
                t().remove_anyway,
                WorktreeCommand::Remove {
                    repo,
                    path,
                    force: true,
                    confirmed: false,
                },
            )
            .into())
        }
        WorktreeCommand::Prune { repo } => {
            context.git(repo, |git| git.args(["worktree", "prune"]))?;
            Ok(Notice::new(t().worktrees_pruned).into())
        }
        WorktreeCommand::Lock { repo, path } => {
            context.git(repo, |git| git.args(["worktree", "lock"]).arg(&path))?;
            Ok(Notice::new(fill(t().worktree_locked, &[("name", &folder_name(&path))])).into())
        }
        WorktreeCommand::Unlock { repo, path } => {
            context.git(repo, |git| git.args(["worktree", "unlock"]).arg(&path))?;
            Ok(Notice::new(fill(
                t().worktree_unlocked,
                &[("name", &folder_name(&path))],
            ))
            .into())
        }
        WorktreeCommand::New { .. } | WorktreeCommand::Open { .. } => {
            anyhow::bail!("{command:?} is not done with git")
        }
    }
}
