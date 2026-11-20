use anyhow::Result;
use vcs::changes::{FileMode, Version};
use vcs::commit::{CommitFile, CommitOptions};
use vcs::partial::{HunkKey, PartialText};
use vcs::status::StatusKind;

use super::model::{FileKey, Inclusion, LocalChanges};
use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};

/// A file the commit takes, before the parts of partly chosen files are worked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Planned {
    Whole(CommitFile),
    /// The file's change without the blocks in `left_out`.
    Partial {
        path: String,
        old_path: Option<String>,
        head: Version,
        left_out: Vec<HunkKey>,
    },
}

/// What a commit takes from each repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitPlan {
    pub repos: Vec<(usize, Vec<Planned>)>,
}

impl CommitPlan {
    pub fn file_count(&self) -> usize {
        self.repos.iter().map(|(_, files)| files.len()).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// Nothing is chosen.
    Nothing,
    /// A chosen file still has merge conflicts.
    Conflicted(String),
}

/// What the next commit takes, from what `changes` has chosen.
pub fn plan(changes: &LocalChanges) -> Result<CommitPlan, PlanError> {
    let mut plan = CommitPlan::default();
    for (repo, status) in changes.statuses().iter().enumerate() {
        let mut files = Vec::new();
        for change in &status.changes {
            let key = FileKey::new(repo, change.path.clone());
            let inclusion = changes.inclusion(&key);
            if inclusion == Inclusion::Excluded {
                continue;
            }
            if change.kind == StatusKind::Conflicted {
                return Err(PlanError::Conflicted(change.path.clone()));
            }
            let planned = match (inclusion, change.head) {
                (Inclusion::Partial, Some(head)) => Planned::Partial {
                    path: change.path.clone(),
                    old_path: change.old_path.clone(),
                    head,
                    left_out: changes.left_out_hunks(&key).to_vec(),
                },
                _ => Planned::Whole(match change.kind {
                    StatusKind::Deleted => CommitFile::Removal {
                        path: change.path.clone(),
                    },
                    _ => CommitFile::Worktree {
                        path: change.path.clone(),
                        old_path: change.old_path.clone(),
                    },
                }),
            };
            files.push(planned);
        }
        for path in &status.untracked {
            if changes.is_added(&FileKey::new(repo, path.clone())) {
                files.push(Planned::Whole(CommitFile::Worktree {
                    path: path.clone(),
                    old_path: None,
                }));
            }
        }
        if !files.is_empty() {
            plan.repos.push((repo, files));
        }
    }
    if plan.repos.is_empty() {
        return Err(PlanError::Nothing);
    }
    Ok(plan)
}

/// Commits what the index of each of `repos` holds, staging every tracked change first when
/// `all_tracked`; `count` files go in. Runs off the main thread.
pub fn run_staged(
    context: &OperationContext,
    repos: Vec<usize>,
    all_tracked: bool,
    count: usize,
    options: CommitOptions,
) -> Result<Report> {
    for repo in repos {
        let state = &context.repos[repo];
        vcs::commit::commit_index(&state.repo, all_tracked, &options, &context.console)?;
    }
    let subject = options.message.lines().next().unwrap_or("").to_owned();
    let title = if options.amend && count == 0 {
        t().amended.to_owned()
    } else {
        fill(t().committed, &[("count", &count)])
    };
    Ok(Notice::new(title).detail(subject).into())
}

/// Makes the commit `plan` describes in each of its repositories. Runs off the main thread.
pub fn run(context: &OperationContext, plan: CommitPlan, options: CommitOptions) -> Result<Report> {
    let count = plan.file_count();
    let repos = if plan.repos.is_empty() {
        // Amending with nothing chosen only rewrites the message of the first repository.
        vec![(0, Vec::new())]
    } else {
        plan.repos
    };
    for (repo, planned) in repos {
        let state = &context.repos[repo];
        let gix = state.repo.gix();
        let mut files = Vec::with_capacity(planned.len());
        for file in planned {
            files.push(match file {
                Planned::Whole(file) => file,
                Planned::Partial {
                    path,
                    old_path,
                    head,
                    left_out,
                } => {
                    let old = vcs::content::blob(&gix, head.id)?;
                    let new =
                        vcs::content::worktree_file(state.repo.root(), &path)?.unwrap_or_default();
                    match PartialText::new(&old, &new) {
                        Some(partial) => CommitFile::Content {
                            content: partial.apply_except(&left_out),
                            executable: vcs::commit::worktree_executable(
                                &state.repo,
                                &path,
                                head.mode == FileMode::Executable,
                            )?,
                            path,
                            old_path,
                        },
                        None => CommitFile::Worktree { path, old_path },
                    }
                }
            });
        }
        vcs::commit::commit(&state.repo, &files, &options, &context.console)?;
    }
    let subject = options.message.lines().next().unwrap_or("").to_owned();
    let title = if options.amend && count == 0 {
        t().amended.to_owned()
    } else {
        fill(t().committed, &[("count", &count)])
    };
    Ok(Notice::new(title).detail(subject).into())
}
