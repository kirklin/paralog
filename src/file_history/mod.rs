pub mod view;

use anyhow::{Context as _, Result};
use gpui::SharedString;
use vcs::ObjectId;

use crate::format::short_hash;
use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};

/// Something to do with one file and its past.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileCommand {
    /// Lists the commits of the current branch that changed file `path` of repository `repo`.
    ShowHistory { repo: usize, path: String },
    /// Shows who last changed each line of file `path`: as commit `revision` has it, or as
    /// the working tree has it, scrolled to line `line`.
    Annotate {
        repo: usize,
        path: String,
        revision: Option<ObjectId>,
        line: Option<u32>,
    },
    /// Selects commit `commit` of repository `repo` in the log.
    ShowInLog { repo: usize, commit: ObjectId },
    /// Shows the files of repository `repo` as commit `commit` has them.
    ShowRepository { repo: usize, commit: ObjectId },
    /// Puts the file commit `commit` has at `path_then` into the working tree at `path`.
    Restore {
        repo: usize,
        commit: ObjectId,
        path_then: String,
        path: String,
    },
}

impl FileCommand {
    pub fn title(&self) -> SharedString {
        match self {
            FileCommand::ShowHistory { .. } => t().show_history.into(),
            FileCommand::Annotate { .. } => t().annotate.into(),
            FileCommand::ShowInLog { .. } => t().show_in_log.into(),
            FileCommand::ShowRepository { .. } => t().show_repository_action.into(),
            FileCommand::Restore { .. } => t().restore_revision.into(),
        }
    }
}

/// Puts the file of a commit into the working tree the way Git writes files there, keeping
/// the index as it is.
pub fn restore(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
    path_then: &str,
    path: &str,
) -> Result<Report> {
    if path_then == path {
        context.git(repo, |git| {
            git.args(["restore", "--worktree"])
                .arg(format!("--source={commit}"))
                .args(["--", path])
        })?;
    } else {
        let state = &context.repos[repo];
        let gix = state.repo.gix();
        let blob = vcs::content::blob_in_commit(&gix, commit, path_then)?
            .with_context(|| format!("{commit} has {path_then}"))?;
        let stored = vcs::content::blob(&gix, blob)?;
        let written = vcs::content::worktree_form(&gix, path, &stored)?;
        let full = state.repo.root().join(path);
        if let Some(folder) = full.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("{} can be created", folder.display()))?;
        }
        std::fs::write(&full, written).with_context(|| format!("{path} can be written"))?;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    Ok(Notice::new(fill(
        t().restored_revision,
        &[("name", &name), ("hash", &short_hash(&commit, 8))],
    ))
    .into())
}
