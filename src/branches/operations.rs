use anyhow::{Context as _, Result, bail};
use vcs::ObjectId;
use vcs::command::{GitCommand, Output};

use super::{BranchCommand, Mode, RefTarget};
use crate::commands::Command;
use crate::history::HistoryCommand;
use crate::i18n::{fill, t};
use crate::log::model::RefKind;
use crate::project::{Notice, OperationContext, Report};

/// The files git named when it refused to run because local changes were in the way, or
/// `None` when it failed for another reason. Messages that name no files give an empty list.
fn blocked_files(output: &Output) -> Option<Vec<String>> {
    let message = &output.stderr;
    let blocked = message.contains("would be overwritten by")
        || message.contains("You have unstaged changes")
        || message.contains("Your index contains uncommitted changes")
        || message.contains("Please commit or stash them");
    if !blocked {
        return None;
    }
    Some(
        message
            .lines()
            .filter_map(|line| line.strip_prefix('\t'))
            .map(|path| path.trim().to_owned())
            .collect(),
    )
}

/// Runs `command` in `repo`; when local changes stop it and `mode` is plain, the report asks
/// what to do about them, by repeating `retry` another way.
fn run_guarded(
    context: &OperationContext,
    repo: usize,
    command: &GitCommand,
    mode: Mode,
    retry: &BranchCommand,
) -> Result<Option<Report>> {
    let output = context.run(repo, command)?;
    if output.success() {
        return Ok(None);
    }
    if mode == Mode::Plain
        && let Some(files) = blocked_files(&output)
    {
        return Ok(Some(Report::next(BranchCommand::ResolveBlocked {
            blocked: Box::new(retry.clone()),
            files,
        })));
    }
    Err(output.check(command).expect_err("the command failed"))
}

fn head_id(context: &OperationContext, repo: usize) -> Result<Option<ObjectId>> {
    let gix = context.repos[repo].repo.gix();
    let head = gix.head().context("HEAD can be read")?;
    Ok(head.id().map(|id| id.detach()))
}

fn stash_top(context: &OperationContext, repo: usize) -> Result<Option<String>> {
    let output = context.git_unchecked(repo, |git| {
        git.args(["rev-parse", "-q", "--verify", "refs/stash"])
    })?;
    Ok(output.success().then(|| output.stdout.trim().to_owned()))
}

/// Puts the local changes of `repo` in a stash, runs `operation` and pops them back. When
/// they don't come back cleanly they stay in the stash and the notice says so.
fn smart(
    context: &OperationContext,
    repo: usize,
    message: &str,
    operation: impl FnOnce() -> Result<()>,
) -> Result<Option<Notice>> {
    let before = stash_top(context, repo)?;
    context.git(repo, |git| {
        git.args(["stash", "push", "--include-untracked", "-m", message])
    })?;
    let stashed = stash_top(context, repo)?.is_some_and(|top| Some(&top) != before.as_ref());
    let result = operation();
    if stashed {
        let pop = context.git_unchecked(repo, |git| git.args(["stash", "pop"]))?;
        if !pop.success() {
            result?;
            return Ok(Some(
                Notice::error(t().stash_pop_conflicts).detail(t().stash_kept),
            ));
        }
    }
    result.map(|()| None)
}

fn checkout_args(
    target: &RefTarget,
    context: &OperationContext,
    repo: usize,
) -> (Vec<String>, bool) {
    let refs = &context.repos[repo].refs;
    match target.kind {
        RefKind::Local => (vec!["checkout".into(), target.name.clone()], false),
        RefKind::Remote => {
            let local = target.local_name(refs);
            if refs.branch(&local).is_some() {
                (vec!["checkout".into(), local], true)
            } else {
                (
                    vec![
                        "checkout".into(),
                        "-b".into(),
                        local,
                        "--track".into(),
                        target.name.clone(),
                    ],
                    false,
                )
            }
        }
        RefKind::Tag | RefKind::Head => (
            vec!["checkout".into(), "--detach".into(), target.name.clone()],
            false,
        ),
    }
}

fn checkout(context: &OperationContext, target: &RefTarget, mode: Mode) -> Result<Report> {
    let retry = BranchCommand::Checkout {
        target: target.clone(),
        mode,
    };
    let mut existing = false;
    let mut follow_up = None;
    for &repo in &target.repos {
        let (mut args, reused) = checkout_args(target, context, repo);
        existing |= reused;
        if mode == Mode::Force {
            args.insert(1, "-f".into());
        }
        let command = context.command(repo, &args);
        if mode == Mode::Smart {
            let message = fill(t().smart_stash_message, &[("name", &target.name)]);
            follow_up = smart(context, repo, &message, || {
                context.run(repo, &command)?.check(&command).map(|_| ())
            })?
            .or(follow_up);
        } else if let Some(report) = run_guarded(context, repo, &command, mode, &retry)? {
            return Ok(report);
        }
    }
    if let Some(notice) = follow_up {
        return Ok(notice.into());
    }
    let shown = match target.kind {
        RefKind::Remote => target.local_name(&context.repos[target.repos[0]].refs),
        _ => target.name.clone(),
    };
    let pattern = if existing {
        t().checked_out_existing
    } else {
        t().checked_out
    };
    Ok(Notice::new(fill(pattern, &[("name", &shown)])).into())
}

fn checkout_revision(
    context: &OperationContext,
    repos: &[usize],
    revision: &str,
    mode: Mode,
) -> Result<Report> {
    checkout(
        context,
        &RefTarget::new(RefKind::Head, revision, repos.to_vec()),
        mode,
    )
    .map(|report| match report.next {
        Some(Command::Branch(BranchCommand::ResolveBlocked { files, .. })) => {
            Report::next(BranchCommand::ResolveBlocked {
                blocked: Box::new(BranchCommand::CheckoutRevision {
                    repos: repos.to_vec(),
                    revision: Some(revision.to_owned()),
                    mode,
                }),
                files,
            })
        }
        _ => report,
    })
}

fn current_branch(context: &OperationContext, repo: usize) -> String {
    context.repos[repo]
        .refs
        .head
        .branch()
        .map(str::to_owned)
        .unwrap_or_else(|| "HEAD".to_owned())
}

fn in_progress(context: &OperationContext, repo: usize, markers: &[&str]) -> bool {
    let git_dir = context.repos[repo].repo.git_dir();
    markers.iter().any(|marker| git_dir.join(marker).exists())
}

fn merge(context: &OperationContext, target: &RefTarget, mode: Mode) -> Result<Report> {
    let retry = BranchCommand::Merge {
        target: target.clone(),
        mode,
    };
    let mut changed = false;
    let current = current_branch(context, target.repos[0]);
    for &repo in &target.repos {
        let before = head_id(context, repo)?;
        let mut args = vec!["merge"];
        if mode == Mode::Smart {
            args.push("--autostash");
        }
        args.push(&target.name);
        let command = context.command(repo, &args);
        let output = context.run(repo, &command)?;
        if !output.success() {
            if in_progress(context, repo, &["MERGE_HEAD"]) {
                return Ok(
                    Notice::error(fill(t().merge_conflicts, &[("name", &target.name)]))
                        .detail(t().resolve_then_commit)
                        .action(
                            t().resolve_conflicts,
                            HistoryCommand::ResolveConflicts { repo },
                        )
                        .action(t().abort_operation, HistoryCommand::Abort { repo })
                        .into(),
                );
            }
            if mode == Mode::Plain
                && let Some(files) = blocked_files(&output)
            {
                return Ok(Report::next(BranchCommand::ResolveBlocked {
                    blocked: Box::new(retry),
                    files,
                }));
            }
            return Err(output.check(&command).expect_err("the merge failed"));
        }
        changed |= head_id(context, repo)? != before;
    }
    Ok(if changed {
        Notice::new(fill(
            t().merged,
            &[("name", &target.name), ("current", &current)],
        ))
    } else {
        Notice::info(t().up_to_date)
    }
    .into())
}

/// Runs a rebase in each repository of `target`; `args` builds the arguments for one.
fn rebase_with(
    context: &OperationContext,
    target: &RefTarget,
    mode: Mode,
    retry: BranchCommand,
    args: impl Fn(usize) -> Vec<String>,
) -> Result<Option<Report>> {
    for &repo in &target.repos {
        let mut arguments = vec!["rebase".to_owned()];
        if mode == Mode::Smart {
            arguments.push("--autostash".into());
        }
        arguments.extend(args(repo));
        let command = context.command(repo, &arguments);
        let output = context.run(repo, &command)?;
        if output.success() {
            continue;
        }
        if in_progress(context, repo, &["rebase-merge", "rebase-apply"]) {
            return Ok(Some(
                Notice::error(fill(t().rebase_conflicts, &[("name", &target.name)]))
                    .detail(t().resolve_then_continue)
                    .action(
                        t().resolve_conflicts,
                        HistoryCommand::ResolveConflicts { repo },
                    )
                    .action(t().continue_operation, HistoryCommand::Continue { repo })
                    .action(t().abort_operation, HistoryCommand::Abort { repo })
                    .into(),
            ));
        }
        if mode == Mode::Plain
            && let Some(files) = blocked_files(&output)
        {
            return Ok(Some(Report::next(BranchCommand::ResolveBlocked {
                blocked: Box::new(retry),
                files,
            })));
        }
        return Err(output.check(&command).expect_err("the rebase failed"));
    }
    Ok(None)
}

fn rebase(context: &OperationContext, target: &RefTarget, mode: Mode) -> Result<Report> {
    let current = current_branch(context, target.repos[0]);
    let retry = BranchCommand::Rebase {
        target: target.clone(),
        mode,
    };
    if let Some(report) = rebase_with(context, target, mode, retry, |_| vec![target.name.clone()])?
    {
        return Ok(report);
    }
    Ok(Notice::new(fill(
        t().rebased,
        &[("current", &current), ("name", &target.name)],
    ))
    .into())
}

fn checkout_and_rebase(
    context: &OperationContext,
    target: &RefTarget,
    mode: Mode,
) -> Result<Report> {
    let current = current_branch(context, target.repos[0]);
    let retry = BranchCommand::CheckoutAndRebase {
        target: target.clone(),
        mode,
    };
    let mut locals = Vec::new();
    for &repo in &target.repos {
        let refs = &context.repos[repo].refs;
        let local = target.local_name(refs);
        if target.kind == RefKind::Remote && refs.branch(&local).is_none() {
            context.git(repo, |git| {
                git.args(["branch", "--track", &local, &target.name])
            })?;
        }
        locals.push(local);
    }
    let base: Vec<String> = target
        .repos
        .iter()
        .map(|repo| current_branch(context, *repo))
        .collect();
    let positions: Vec<usize> = target.repos.clone();
    let report = rebase_with(context, target, mode, retry, |repo| {
        let index = positions
            .iter()
            .position(|candidate| *candidate == repo)
            .expect("the repository is one of the target's");
        vec![base[index].clone(), locals[index].clone()]
    })?;
    if let Some(report) = report {
        return Ok(report);
    }
    Ok(Notice::new(fill(
        t().rebased,
        &[("current", &locals[0]), ("name", &current)],
    ))
    .into())
}

fn update(context: &OperationContext, target: &RefTarget) -> Result<Report> {
    for &repo in &target.repos {
        let refs = &context.repos[repo].refs;
        let Some(branch) = refs.branch(&target.name) else {
            bail!("{} is not a local branch", target.name);
        };
        let Some(upstream) = branch
            .upstream
            .as_deref()
            .and_then(|upstream| refs.remote_branch(upstream))
        else {
            bail!("{} has no upstream branch", target.name);
        };
        if refs.head.branch() == Some(target.name.as_str()) {
            context.fetch(repo, &[&upstream.remote, "--prune", "--progress"])?;
            context.git(repo, |git| {
                git.args(["merge", "--ff-only", &upstream.short()])
            })?;
        } else {
            let refspec = format!("refs/heads/{}:refs/heads/{}", upstream.name, branch.name);
            context.fetch(repo, &[&upstream.remote, &refspec])?;
        }
    }
    crate::remote::incoming::remote_reached();
    Ok(Notice::new(fill(t().updated_branch, &[("name", &target.name)])).into())
}

fn delete(context: &OperationContext, target: &RefTarget, force: bool) -> Result<Report> {
    let mut restore = Vec::new();
    for &repo in &target.repos {
        let refs = &context.repos[repo].refs;
        match target.kind {
            RefKind::Local => {
                let tip = refs
                    .branch(&target.name)
                    .with_context(|| format!("{} is not a local branch", target.name))?
                    .target;
                let command = context.command(
                    repo,
                    ["branch", if force { "-D" } else { "-d" }, &target.name],
                );
                let output = context.run(repo, &command)?;
                if !output.success() {
                    if !force && output.stderr.contains("not fully merged") {
                        return Ok(Notice::error(fill(
                            t().not_fully_merged,
                            &[("name", &target.name)],
                        ))
                        .action(t().force_delete, BranchCommand::ForceDelete(target.clone()))
                        .into());
                    }
                    return Err(output.check(&command).expect_err("the deletion failed"));
                }
                restore.push((repo, format!("refs/heads/{}", target.name), tip));
            }
            RefKind::Remote => {
                let branch = refs
                    .remote_branch(&target.name)
                    .with_context(|| format!("{} is not a remote branch", target.name))?;
                context.git(repo, |git| {
                    git.args(["push", &branch.remote, "--delete", &branch.name])
                })?;
            }
            RefKind::Tag => {
                let reference = format!("refs/tags/{}", target.name);
                let gix = context.repos[repo].repo.gix();
                let tip = gix
                    .find_reference(reference.as_str())
                    .with_context(|| format!("{reference} can be read"))?
                    .id()
                    .detach();
                context.git(repo, |git| git.args(["tag", "-d", &target.name]))?;
                restore.push((repo, reference, tip));
            }
            RefKind::Head => bail!("HEAD can't be deleted"),
        }
    }
    let pattern = match target.kind {
        RefKind::Remote => t().deleted_remote_branch,
        RefKind::Tag => t().deleted_tag,
        _ => t().deleted_branch,
    };
    let mut notice = Notice::new(fill(pattern, &[("name", &target.name)]));
    if !restore.is_empty() {
        notice = notice.action(
            t().restore,
            BranchCommand::Restore {
                name: target.name.clone(),
                refs: restore,
            },
        );
    }
    Ok(notice.into())
}

fn restore(
    context: &OperationContext,
    name: &str,
    refs: &[(usize, String, ObjectId)],
) -> Result<Report> {
    for (repo, reference, target) in refs {
        let target = target.to_string();
        context.git(*repo, |git| git.args(["update-ref", reference, &target]))?;
    }
    Ok(Notice::new(fill(t().restored, &[("name", &name)])).into())
}

/// Runs a command that needs no more input. Runs off the main thread.
pub fn run(context: &OperationContext, command: BranchCommand) -> Result<Report> {
    match &command {
        BranchCommand::Checkout { target, mode } => checkout(context, target, *mode),
        BranchCommand::CheckoutRevision {
            repos,
            revision: Some(revision),
            mode,
        } => checkout_revision(context, repos, revision, *mode),
        BranchCommand::CheckoutAndRebase { target, mode } => {
            checkout_and_rebase(context, target, *mode)
        }
        BranchCommand::Rebase { target, mode } => rebase(context, target, *mode),
        BranchCommand::Merge { target, mode } => merge(context, target, *mode),
        BranchCommand::Update(target) => update(context, target),
        BranchCommand::Delete(target) => delete(context, target, false),
        BranchCommand::ForceDelete(target) => delete(context, target, true),
        BranchCommand::Restore { name, refs } => restore(context, name, refs),
        other => bail!("{other:?} needs the user's input first"),
    }
}

/// Creates branch `name` at `start` (`HEAD` when absent) in each of `repos`, checking it out
/// when asked to; `overwrite` moves a branch that already has the name.
pub fn create_branch(
    context: &OperationContext,
    repos: &[usize],
    name: &str,
    start: Option<&str>,
    checkout: bool,
    overwrite: bool,
) -> Result<Report> {
    for &repo in repos {
        if checkout {
            let mut args = vec!["checkout", if overwrite { "-B" } else { "-b" }, name];
            args.extend(start);
            let command = context.command(repo, &args);
            let output = context.run(repo, &command)?;
            if output.success() {
                continue;
            }
            if let Some(files) = blocked_files(&output) {
                // The branch is made without leaving the current one; checking it out is
                // the question of what to do about the local changes.
                let mut args = vec!["branch"];
                if overwrite {
                    args.push("-f");
                }
                args.push(name);
                args.extend(start);
                context.git(repo, |git| git.args(&args))?;
                return Ok(Report::next(BranchCommand::ResolveBlocked {
                    blocked: Box::new(BranchCommand::Checkout {
                        target: RefTarget::new(RefKind::Local, name, repos.to_vec()),
                        mode: Mode::Plain,
                    }),
                    files,
                }));
            }
            return Err(output.check(&command).expect_err("the checkout failed"));
        }
        let mut args = vec!["branch"];
        if overwrite {
            args.push("-f");
        }
        args.push(name);
        args.extend(start);
        context.git(repo, |git| git.args(&args))?;
    }
    let pattern = if checkout {
        t().created_and_checked_out
    } else {
        t().created_branch
    };
    Ok(Notice::new(fill(pattern, &[("name", &name)])).into())
}

pub fn rename_branch(
    context: &OperationContext,
    repos: &[usize],
    old: &str,
    new: &str,
) -> Result<Report> {
    for &repo in repos {
        context.git(repo, |git| git.args(["branch", "-m", old, new]))?;
    }
    Ok(Notice::new(fill(t().renamed_branch, &[("old", &old), ("new", &new)])).into())
}

/// Tags `target` (`HEAD` when absent) as `name`; a message makes it an annotated tag.
pub fn create_tag(
    context: &OperationContext,
    repos: &[usize],
    name: &str,
    target: Option<&str>,
    message: Option<&str>,
) -> Result<Report> {
    for &repo in repos {
        let mut args = vec!["tag"];
        if let Some(message) = message {
            args.extend(["-a", "-m", message]);
        }
        args.push(name);
        args.extend(target);
        context.git(repo, |git| git.args(&args))?;
    }
    Ok(Notice::new(fill(t().created_tag, &[("name", &name)])).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(stderr: &str) -> Output {
        Output {
            code: 1,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }

    #[test]
    fn reads_the_files_local_changes_put_in_the_way() {
        let output = failed(
            "error: Your local changes to the following files would be overwritten by checkout:\n\tsrc/main.rs\n\tdocs/中文 文件.md\nPlease commit your changes or stash them before you switch branches.\nAborting\n",
        );
        assert_eq!(
            blocked_files(&output),
            Some(vec![
                "src/main.rs".to_owned(),
                "docs/中文 文件.md".to_owned()
            ])
        );
        let rebase = failed(
            "error: cannot rebase: You have unstaged changes.\nerror: Please commit or stash them.\n",
        );
        assert_eq!(blocked_files(&rebase), Some(Vec::new()));
        assert_eq!(
            blocked_files(&failed("fatal: invalid reference: nope\n")),
            None
        );
    }
}
