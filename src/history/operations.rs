use std::path::Path;

use anyhow::{Context as _, Result, bail};
use vcs::ObjectId;
use vcs::command::GitCommand;
use vcs::refs::Operation;

use super::rebase::{self, linear_range};
use super::{HistoryCommand, RebaseAction, RebaseStep, ResetMode};
use crate::format::short_hash;
use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};
use crate::remote::operations::autostash_conflicts;

/// What the operation is called in sentences.
pub fn operation_name(operation: Operation) -> &'static str {
    match operation {
        Operation::Merge => t().operation_merge,
        Operation::Rebase => t().operation_rebase,
        Operation::CherryPick => t().operation_cherry_pick,
        Operation::Revert => t().operation_revert,
        Operation::Bisect => t().operation_bisect,
        Operation::ApplyMailbox => t().operation_apply_mailbox,
    }
}

/// The operation stopped halfway in `repo`, as the git folder shows it now.
fn stopped(context: &OperationContext, repo: usize) -> Option<Operation> {
    vcs::refs::operation(&context.repos[repo].repo.gix())
}

/// The notice for an operation that stopped halfway in `repo`, with buttons to go on or give
/// up; `None` when nothing stopped.
fn stopped_notice(context: &OperationContext, repo: usize) -> Result<Option<Notice>> {
    let Some(operation) = stopped(context, repo) else {
        return Ok(None);
    };
    let name = operation_name(operation);
    let conflicts = vcs::status::has_conflicts(&context.repos[repo].repo)?;
    let mut notice = if conflicts {
        Notice::error(fill(t().operation_conflicts, &[("operation", &name)]))
            .detail(t().resolve_then_go_on)
            .action(
                t().resolve_conflicts,
                HistoryCommand::ResolveConflicts { repo },
            )
    } else {
        Notice::info(fill(t().operation_stopped, &[("operation", &name)]))
            .detail(t().change_then_go_on)
    };
    if operation != Operation::Merge {
        notice = notice.action(t().continue_operation, HistoryCommand::Continue { repo });
    }
    if matches!(
        operation,
        Operation::Rebase | Operation::CherryPick | Operation::Revert
    ) {
        notice = notice.action(t().skip_commit, HistoryCommand::Skip { repo });
    }
    Ok(Some(notice.action(
        t().abort_operation,
        HistoryCommand::Abort { repo },
    )))
}

/// Runs `command`; when git stops halfway, says so instead of failing.
fn run_stoppable(
    context: &OperationContext,
    repo: usize,
    command: GitCommand,
) -> Result<Option<Notice>> {
    let command = command.env("GIT_EDITOR", "true");
    let output = context.run(repo, &command)?;
    if let Some(notice) = stopped_notice(context, repo)? {
        return Ok(Some(notice));
    }
    if !output.success() {
        return Err(output.check(&command).expect_err("git failed"));
    }
    autostash_conflicts(context, repo)
}

fn current_branch(context: &OperationContext, repo: usize) -> Result<String> {
    context.repos[repo]
        .refs
        .head
        .branch()
        .map(str::to_owned)
        .context("HEAD is on a branch")
}

fn head(context: &OperationContext, repo: usize) -> Result<ObjectId> {
    let gix = context.repos[repo].repo.gix();
    let id = gix.head_id().context("HEAD points at a commit")?;
    Ok(id.detach())
}

fn details(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
) -> Result<vcs::history::CommitDetails> {
    vcs::history::details(&context.repos[repo].repo.gix(), commit)
}

pub fn cherry_pick(
    context: &OperationContext,
    repo: usize,
    commits: &[ObjectId],
    note_source: bool,
) -> Result<Report> {
    let mut args = vec!["cherry-pick".to_owned()];
    if note_source {
        args.push("-x".to_owned());
    }
    args.extend(commits.iter().map(ToString::to_string));
    if let Some(notice) = run_stoppable(context, repo, context.command(repo, &args))? {
        return Ok(notice.into());
    }
    Ok(Notice::new(fill(t().cherry_picked, &[("count", &commits.len())])).into())
}

pub fn revert(context: &OperationContext, repo: usize, commits: &[ObjectId]) -> Result<Report> {
    let mut args = vec!["revert".to_owned(), "--no-edit".to_owned()];
    args.extend(commits.iter().map(ToString::to_string));
    if let Some(notice) = run_stoppable(context, repo, context.command(repo, &args))? {
        return Ok(notice.into());
    }
    Ok(Notice::new(fill(t().reverted, &[("count", &commits.len())])).into())
}

pub fn reset(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
    mode: ResetMode,
) -> Result<Report> {
    let branch = context.repos[repo]
        .refs
        .head
        .branch()
        .unwrap_or("HEAD")
        .to_owned();
    let target = commit.to_string();
    context.git(repo, |git| {
        git.args(["reset", mode.flag(), target.as_str()])
    })?;
    Ok(Notice::new(fill(
        t().reset_done,
        &[("branch", &branch), ("name", &short_hash(&commit, 8))],
    ))
    .into())
}

/// Takes `commit`, the last one, back into the changes and puts its message in the panel.
pub fn undo(context: &OperationContext, repo: usize, commit: ObjectId) -> Result<Report> {
    if head(context, repo)? != commit {
        bail!("{commit} is no longer the last commit");
    }
    let details = details(context, repo, commit)?;
    let parent = *details
        .parents
        .first()
        .context("the first commit can't be undone")?;
    let files =
        vcs::changes::between_commits(&context.repos[repo].repo.gix(), Some(parent), commit)?
            .into_iter()
            .map(|change| change.path)
            .collect();
    let target = parent.to_string();
    context.git(repo, |git| git.args(["reset", "--soft", target.as_str()]))?;
    Ok(Report {
        notice: Some(Notice::new(t().undone)),
        next: Some(
            HistoryCommand::Undone {
                repo,
                message: details.message,
                files,
            }
            .into(),
        ),
    })
}

/// Commits from `base` up to `HEAD`, oldest first, which must form a line without merges.
fn range_from(context: &OperationContext, repo: usize, base: ObjectId) -> Result<Vec<ObjectId>> {
    let gix = context.repos[repo].repo.gix();
    let parent_of = |commit: ObjectId| -> Result<Option<ObjectId>> {
        let details = vcs::history::details(&gix, commit)?;
        if details.parents.len() > 1 {
            bail!("{commit} is a merge, and history with merges can't be rewritten here");
        }
        Ok(details.parents.first().copied())
    };
    linear_range(head(context, repo)?, base, parent_of)?
        .with_context(|| format!("{base} is not on the current branch"))
}

/// Runs an interactive rebase of the current branch from `base` on, doing `steps`.
pub fn rebase(
    context: &OperationContext,
    repo: usize,
    base: ObjectId,
    steps: &[RebaseStep],
) -> Result<Report> {
    let branch = current_branch(context, repo)?;
    if let Some(notice) = run_rebase(context, repo, base, steps)? {
        return Ok(notice.into());
    }
    Ok(Notice::new(fill(t().rebase_finished, &[("name", &branch)])).into())
}

/// Runs the rebase of `steps` from `base` on and returns the notice for what stopped it or
/// went wrong at the end, if anything did.
fn run_rebase(
    context: &OperationContext,
    repo: usize,
    base: ObjectId,
    steps: &[RebaseStep],
) -> Result<Option<Notice>> {
    let state = &context.repos[repo];
    let dir = rebase::work_dir(state.repo.git_dir());
    let todo_path = rebase::write(&rebase::todo(steps, &dir), &dir)?;
    let parent = details(context, repo, base)?.parents.first().copied();
    let mut args = vec![
        "rebase".to_owned(),
        "--interactive".to_owned(),
        "--autostash".to_owned(),
    ];
    match parent {
        Some(parent) => args.push(parent.to_string()),
        None => args.push("--root".to_owned()),
    }
    let command = context.command(repo, &args).env(
        "GIT_SEQUENCE_EDITOR",
        format!("cp {}", rebase::shell_quote(&todo_path.to_string_lossy())),
    );
    let notice = run_stoppable(context, repo, command)?;
    if stopped(context, repo).is_none() {
        clean_up(state.repo.git_dir())?;
    }
    Ok(notice)
}

/// Removes what the app's rebase left in the git folder once no rebase runs.
fn clean_up(git_dir: &Path) -> Result<()> {
    let dir = rebase::work_dir(git_dir);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("{} can be removed", dir.display()))?;
    }
    Ok(())
}

pub fn reword(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
    message: &str,
) -> Result<Report> {
    if head(context, repo)? == commit {
        context.git(repo, |git| {
            git.args([
                "commit",
                "--amend",
                "--only",
                "--no-verify",
                "--allow-empty",
                "-F",
                "-",
            ])
            .stdin(message)
        })?;
        return Ok(Notice::new(t().reworded).into());
    }
    let steps: Vec<RebaseStep> = range_from(context, repo, commit)?
        .into_iter()
        .map(|id| RebaseStep {
            commit: id,
            action: if id == commit {
                RebaseAction::Reword
            } else {
                RebaseAction::Pick
            },
            message: (id == commit).then(|| message.to_owned()),
        })
        .collect();
    if let Some(notice) = run_rebase(context, repo, commit, &steps)? {
        return Ok(notice.into());
    }
    Ok(Notice::new(t().reworded).into())
}

/// Joins `commits`, oldest first, into the oldest of them with `message`; the others move
/// right after it.
pub fn squash(
    context: &OperationContext,
    repo: usize,
    commits: &[ObjectId],
    message: &str,
) -> Result<Report> {
    let oldest = commits[0];
    let range = range_from(context, repo, oldest)?;
    let mut steps = vec![RebaseStep {
        commit: oldest,
        action: RebaseAction::Pick,
        message: Some(message.to_owned()),
    }];
    for id in &range[1..] {
        if commits.contains(id) {
            steps.push(RebaseStep {
                commit: *id,
                action: RebaseAction::Squash,
                message: None,
            });
        }
    }
    steps.extend(
        range[1..]
            .iter()
            .filter(|id| !commits.contains(id))
            .map(|id| RebaseStep::pick(*id)),
    );
    if let Some(notice) = run_rebase(context, repo, oldest, &steps)? {
        return Ok(notice.into());
    }
    Ok(Notice::new(fill(t().squashed, &[("count", &commits.len())])).into())
}

/// Removes `commits`, oldest first, from the current branch.
pub fn drop(context: &OperationContext, repo: usize, commits: &[ObjectId]) -> Result<Report> {
    let oldest = commits[0];
    let range = range_from(context, repo, oldest)?;
    if let Some(missing) = commits.iter().find(|id| !range.contains(id)) {
        bail!("{missing} is not on the current branch");
    }
    let steps: Vec<RebaseStep> = range
        .into_iter()
        .map(|id| RebaseStep {
            commit: id,
            action: if commits.contains(&id) {
                RebaseAction::Drop
            } else {
                RebaseAction::Pick
            },
            message: None,
        })
        .collect();
    let before = head(context, repo)?;
    if let Some(notice) = run_rebase(context, repo, oldest, &steps)? {
        return Ok(notice.into());
    }
    let after = head(context, repo)?;
    let subjects = commits
        .iter()
        .map(|commit| Ok(details(context, repo, *commit)?.subject().to_owned()))
        .collect::<Result<Vec<_>>>()?;
    Ok(Notice::new(fill(t().dropped, &[("count", &commits.len())]))
        .detail(listed_subjects(&subjects))
        .action(
            t().undo_action,
            HistoryCommand::RestoreHead {
                repo,
                from: after,
                to: before,
            },
        )
        .into())
}

/// How many subjects a list of commits names before it counts the rest.
const LISTED_SUBJECTS: usize = 10;

/// The subjects of some commits, one a line, the ones past the first ten counted.
pub fn listed_subjects(subjects: &[String]) -> String {
    let mut lines: Vec<String> = subjects.iter().take(LISTED_SUBJECTS).cloned().collect();
    if subjects.len() > LISTED_SUBJECTS {
        lines.push(fill(
            t().more_commits,
            &[("count", &(subjects.len() - LISTED_SUBJECTS))],
        ));
    }
    lines.join("\n")
}

/// Moves the current branch from `from` back to `to`, keeping the local changes, unless it
/// moved on from `from` since.
pub fn restore_head(
    context: &OperationContext,
    repo: usize,
    from: ObjectId,
    to: ObjectId,
) -> Result<Report> {
    if head(context, repo)? != from {
        return Ok(Notice::error(t().branch_moved_since).into());
    }
    let target = to.to_string();
    context.git(repo, |git| git.args(["reset", "--keep", target.as_str()]))?;
    Ok(Notice::new(t().drop_undone).into())
}

pub fn create_patch(
    context: &OperationContext,
    repo: usize,
    commits: &[ObjectId],
    path: &Path,
) -> Result<Report> {
    let mut patch = String::new();
    for commit in commits {
        let id = commit.to_string();
        let output = context.git(repo, |git| {
            git.args(["format-patch", "--stdout", "-1", id.as_str()])
        })?;
        patch.push_str(&output.stdout);
    }
    std::fs::write(path, patch).with_context(|| format!("{} can be written", path.display()))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Report {
        notice: Some(Notice::new(fill(t().patch_created, &[("name", &name)]))),
        next: Some(
            HistoryCommand::PatchCreated {
                path: path.to_path_buf(),
            }
            .into(),
        ),
    })
}

/// Goes on with, skips a commit of, or gives up the operation stopped in `repo`.
fn resume(context: &OperationContext, repo: usize, how: &str) -> Result<Report> {
    let operation = stopped(context, repo).context("no operation waits to go on")?;
    let state = &context.repos[repo];
    if how == "--continue" && vcs::status::has_conflicts(&state.repo)? {
        return Ok(Notice::error(t().conflicts_left).into());
    }
    let command = match (operation, how) {
        (Operation::Merge, "--continue") => context.command(repo, ["commit", "--no-edit"]),
        (Operation::Merge, "--abort") => context.command(repo, ["merge", "--abort"]),
        (Operation::Rebase, _) => context.command(repo, ["rebase", how]),
        (Operation::CherryPick, _) => context.command(repo, ["cherry-pick", how]),
        (Operation::Revert, _) => context.command(repo, ["revert", how]),
        (other, _) => bail!("{other:?} can't be resumed here"),
    };
    if let Some(notice) = run_stoppable(context, repo, command)? {
        return Ok(notice.into());
    }
    clean_up(state.repo.git_dir())?;
    let name = operation_name(operation);
    let pattern = if how == "--abort" {
        t().operation_aborted
    } else {
        t().operation_finished
    };
    Ok(Notice::new(fill(pattern, &[("operation", &name)])).into())
}

/// Runs a command that needs no more input. Runs off the main thread.
pub fn run(context: &OperationContext, command: HistoryCommand) -> Result<Report> {
    match &command {
        HistoryCommand::CherryPick {
            repo,
            commits,
            note_source,
        } => cherry_pick(context, *repo, commits, *note_source),
        HistoryCommand::Revert { repo, commits } => revert(context, *repo, commits),
        HistoryCommand::Reset {
            repo,
            commit,
            mode: Some(mode),
        } => reset(context, *repo, *commit, *mode),
        HistoryCommand::Undo { repo, commit } => undo(context, *repo, *commit),
        HistoryCommand::Reword {
            repo,
            commit,
            message: Some(message),
        } => reword(context, *repo, *commit, message),
        HistoryCommand::Squash {
            repo,
            commits,
            message: Some(message),
        } => squash(context, *repo, commits, message),
        HistoryCommand::Drop { repo, commits } => drop(context, *repo, commits),
        HistoryCommand::RestoreHead { repo, from, to } => restore_head(context, *repo, *from, *to),
        HistoryCommand::Rebase {
            repo,
            base,
            steps: Some(steps),
        } => rebase(context, *repo, *base, steps),
        HistoryCommand::CreatePatch {
            repo,
            commits,
            path: Some(path),
        } => create_patch(context, *repo, commits, path),
        HistoryCommand::AcceptSide { repo, paths, ours } => {
            crate::merge::accept_side(context, *repo, paths, *ours)
        }
        HistoryCommand::SaveMerge { repo, path, text } => {
            crate::merge::save(context, *repo, path, text)
        }
        HistoryCommand::Continue { repo } => resume(context, *repo, "--continue"),
        HistoryCommand::Skip { repo } => resume(context, *repo, "--skip"),
        HistoryCommand::Abort { repo } => resume(context, *repo, "--abort"),
        other => bail!("{other:?} needs the user's input first"),
    }
}
