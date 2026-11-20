use anyhow::{Context as _, Result, bail};
use vcs::ObjectId;
use vcs::command::Output;
use vcs::refs::Refs;

use super::incoming::remote_reached;
use super::{PullSpec, PushSpec, PushTags, RemoteCommand};
use crate::history::HistoryCommand;
use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, RepoState, Report};

/// Whether the remote turned a push down because it has commits the local branch lacks.
fn rejected_by_remote(output: &Output) -> bool {
    let message = &output.stderr;
    message.contains("[rejected]")
        && (message.contains("non-fast-forward")
            || message.contains("fetch first")
            || message.contains("stale info"))
}

fn head_id(context: &OperationContext, repo: usize) -> Result<Option<ObjectId>> {
    let gix = context.repos[repo].repo.gix();
    let head = gix.head().context("HEAD can be read")?;
    Ok(head.id().map(|id| id.detach()))
}

fn in_progress(context: &OperationContext, repo: usize) -> Option<&'static str> {
    let git_dir = context.repos[repo].repo.git_dir();
    if git_dir.join("MERGE_HEAD").exists() {
        Some(t().resolve_then_commit)
    } else if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some(t().resolve_then_continue)
    } else {
        None
    }
}

/// How many commits and files `HEAD` moved by in `repo`, from `before`.
fn progress(
    context: &OperationContext,
    repo: usize,
    before: Option<ObjectId>,
) -> Result<Option<(usize, usize)>> {
    let after = head_id(context, repo)?;
    if after == before {
        return Ok(None);
    }
    let Some(after) = after else {
        return Ok(None);
    };
    let range = match before {
        Some(before) => format!("{before}..{after}"),
        None => after.to_string(),
    };
    let count = context.git(repo, |git| git.args(["rev-list", "--count", &range]))?;
    let commits: usize = count
        .stdout
        .trim()
        .parse()
        .context("git counts the commits")?;
    let gix = context.repos[repo].repo.gix();
    let files = vcs::changes::between_commits(&gix, before, after)?.len();
    Ok(Some((commits, files)))
}

fn updated_notice(totals: (usize, usize)) -> Notice {
    let (commits, files) = totals;
    if commits == 0 {
        Notice::info(t().up_to_date)
    } else {
        Notice::new(fill(t().files_updated, &[("count", &files)]))
            .detail(fill(t().commit_count, &[("count", &commits)]))
    }
}

/// Adds the buttons that resolve the conflicts of `repo`, then go on with or give up the
/// rebase or merge that stopped.
fn with_next_steps(notice: Notice, repo: usize, rebase: bool) -> Notice {
    let notice = notice.action(
        t().resolve_conflicts,
        HistoryCommand::ResolveConflicts { repo },
    );
    let notice = if rebase {
        notice.action(t().continue_operation, HistoryCommand::Continue { repo })
    } else {
        notice
    };
    notice.action(t().abort_operation, HistoryCommand::Abort { repo })
}

/// The notice for local changes that came back from the stash with conflicts, if they did.
pub(crate) fn autostash_conflicts(
    context: &OperationContext,
    repo: usize,
) -> Result<Option<Notice>> {
    if !vcs::status::has_conflicts(&context.repos[repo].repo)? {
        return Ok(None);
    }
    Ok(Some(
        Notice::error(t().stash_pop_conflicts).detail(t().stash_kept),
    ))
}

/// The notice for rejected pushes of branches that aren't checked out, which can't take the
/// remote's commits in place.
pub fn rejected_elsewhere(pushes: &[PushSpec], repos: &[RepoState]) -> Option<Notice> {
    let push = pushes
        .iter()
        .find(|push| repos[push.repo].refs.head.branch() != Some(push.source.as_str()))?;
    let target = format!("{}/{}", push.remote, push.target);
    Some(Notice::error(t().push_rejected_title).detail(fill(
        t().rejected_not_current,
        &[("target", &target), ("name", &push.source)],
    )))
}

/// How many times a push turned down while updating without asking is updated and tried
/// again.
pub const MAX_UPDATES: u8 = 10;

pub fn push(context: &OperationContext, pushes: &[PushSpec], attempts: u8) -> Result<Report> {
    let mut rejected = Vec::new();
    for spec in pushes {
        let mut args: Vec<String> = vec!["push".into(), "--progress".into()];
        if spec.set_upstream && spec.up_to.is_none() {
            args.push("--set-upstream".into());
        }
        if spec.force {
            args.push("--force-with-lease".into());
        }
        match spec.tags {
            PushTags::All => args.push("--tags".into()),
            PushTags::Following => args.push("--follow-tags".into()),
            PushTags::None => {}
        }
        args.push(spec.remote.clone());
        let source = match spec.up_to {
            Some(commit) => commit.to_string(),
            None => format!("refs/heads/{}", spec.source),
        };
        args.push(format!("{source}:refs/heads/{}", spec.target));
        let command = context.command(spec.repo, &args);
        let output = context.run(spec.repo, &command)?;
        if output.success() {
            continue;
        }
        if rejected_by_remote(&output) {
            rejected.push(spec.clone());
            continue;
        }
        return Err(output.check(&command).expect_err("the push failed"));
    }
    remote_reached();
    if !rejected.is_empty() {
        return Ok(Report::next(RemoteCommand::ResolveRejected {
            pushes: rejected,
            attempts,
        }));
    }
    let commits: usize = pushes.iter().map(|spec| spec.commits).sum();
    let first = &pushes[0];
    let target = format!("{}/{}", first.remote, first.target);
    let notice = if commits == 0 {
        Notice::new(fill(
            t().pushed_branch,
            &[("name", &first.source), ("target", &target)],
        ))
    } else {
        Notice::new(fill(
            t().pushed_commits,
            &[("count", &commits), ("target", &target)],
        ))
    };
    Ok(notice.into())
}

/// Whether the remote branch of `spec` has commits the local branch lacks while the local
/// branch has commits it lacks, which a push can't go over. The remote is asked for its tip
/// when `check_remote`, fetched when the tip is new; a check that fails counts as diverged.
fn diverged(context: &OperationContext, spec: &PushSpec, check_remote: bool) -> bool {
    let local = format!("refs/heads/{}", spec.source);
    let remote_tip = if check_remote {
        let listed = context.git(spec.repo, |git| {
            git.args(["ls-remote", "--heads", &spec.remote])
                .arg(format!("refs/heads/{}", spec.target))
        });
        let Ok(listed) = listed else {
            return true;
        };
        let Some(tip) = listed
            .stdout
            .lines()
            .find_map(|line| line.split_once('\t').map(|(hash, _)| hash.to_owned()))
        else {
            // The branch is new to the remote.
            return false;
        };
        let known = context
            .git_unchecked(spec.repo, |git| {
                git.args(["cat-file", "-e"])
                    .arg(format!("{tip}^{{commit}}"))
            })
            .is_ok_and(|output| output.success());
        if !known
            && context
                .fetch(spec.repo, &[&spec.remote, &spec.target])
                .is_err()
        {
            return true;
        }
        tip
    } else {
        let tracking = format!("refs/remotes/{}/{}", spec.remote, spec.target);
        match context.git_unchecked(spec.repo, |git| {
            git.args(["rev-parse", "--verify", "--quiet", &tracking])
        }) {
            Ok(output) if output.success() => output.stdout.trim().to_owned(),
            _ => return false,
        }
    };
    let Ok(counts) = context.git(spec.repo, |git| {
        git.args(["rev-list", "--left-right", "--count"])
            .arg(format!("{local}...{remote_tip}"))
    }) else {
        return true;
    };
    let mut numbers = counts
        .stdout
        .split_whitespace()
        .map(|number| number.parse::<u64>().unwrap_or(0));
    let (ahead, behind) = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    ahead > 0 && behind > 0
}

/// Pushes `pushes` unless one of them diverged from its remote branch; the push dialog for
/// `repos` opens then, to update first.
pub fn push_unless_diverged(
    context: &OperationContext,
    pushes: &[PushSpec],
    repos: &[usize],
    check_remote: bool,
) -> Result<Report> {
    if pushes
        .iter()
        .any(|spec| diverged(context, spec, check_remote))
    {
        return Ok(Report::next(RemoteCommand::Push {
            repos: repos.to_vec(),
            branch: None,
            up_to: None,
        }));
    }
    push(context, pushes, 0)
}

/// Merges or rebases each branch onto what its remote has, then pushes it again.
pub fn update_and_push(
    context: &OperationContext,
    pushes: &[PushSpec],
    rebase: bool,
    attempts: u8,
) -> Result<Report> {
    if let Some(notice) = rejected_elsewhere(pushes, &context.repos) {
        return Ok(notice.into());
    }
    for spec in pushes {
        context.fetch(spec.repo, &[&spec.remote, "--prune", "--progress"])?;
        let upstream = format!("{}/{}", spec.remote, spec.target);
        let args = if rebase {
            vec!["rebase", "--autostash", upstream.as_str()]
        } else {
            vec!["merge", "--autostash", upstream.as_str()]
        };
        let command = context.command(spec.repo, &args);
        let output = context.run(spec.repo, &command)?;
        if !output.success() {
            if let Some(next_step) = in_progress(context, spec.repo) {
                let pattern = if rebase {
                    t().rebase_conflicts
                } else {
                    t().merge_conflicts
                };
                let notice = Notice::error(fill(pattern, &[("name", &upstream)])).detail(next_step);
                return Ok(with_next_steps(notice, spec.repo, rebase).into());
            }
            return Err(output.check(&command).expect_err("the update failed"));
        }
        if let Some(notice) = autostash_conflicts(context, spec.repo)? {
            return Ok(notice.into());
        }
    }
    let again: Vec<PushSpec> = pushes
        .iter()
        .map(|spec| PushSpec {
            force: false,
            ..spec.clone()
        })
        .collect();
    push(context, &again, attempts + 1)
}

pub fn pull(context: &OperationContext, spec: &PullSpec) -> Result<Report> {
    let mut totals = (0, 0);
    let mut uncommitted = false;
    for &repo in &spec.repos {
        let before = head_id(context, repo)?;
        let mut args = vec!["pull", "--progress"];
        args.push(if spec.rebase {
            "--rebase"
        } else {
            "--no-rebase"
        });
        if spec.ff_only {
            args.push("--ff-only");
        }
        if spec.no_ff {
            args.push("--no-ff");
        }
        if spec.squash {
            args.push("--squash");
        }
        if spec.no_commit {
            args.push("--no-commit");
        }
        args.push(&spec.remote);
        args.push(&spec.branch);
        let command = context.command(repo, &args);
        let output = context.run(repo, &command)?;
        if !output.success() {
            if let Some(next_step) = in_progress(context, repo) {
                let notice = Notice::error(fill(
                    t().merge_conflicts,
                    &[("name", &format!("{}/{}", spec.remote, spec.branch))],
                ))
                .detail(next_step);
                return Ok(with_next_steps(notice, repo, spec.rebase).into());
            }
            return Err(output.check(&command).expect_err("the pull failed"));
        }
        if let Some((commits, files)) = progress(context, repo, before)? {
            totals.0 += commits;
            totals.1 += files;
        }
        // A squash or an uncommitted merge leaves the pulled changes waiting for a commit.
        let git_dir = context.repos[repo].repo.git_dir();
        if git_dir.join("MERGE_HEAD").exists() || git_dir.join("SQUASH_MSG").exists() {
            uncommitted = true;
        }
    }
    remote_reached();
    if uncommitted {
        let name = format!("{}/{}", spec.remote, spec.branch);
        return Ok(Notice::new(fill(t().pulled_uncommitted, &[("name", &name)])).into());
    }
    Ok(updated_notice(totals).into())
}

/// Fetches from every remote of `repos`; `offer_auto_fetch` adds a way to fetch
/// automatically from then on to the notice.
pub fn fetch(
    context: &OperationContext,
    repos: &[usize],
    offer_auto_fetch: bool,
) -> Result<Report> {
    for &repo in repos {
        if context.repos[repo].refs.remotes.is_empty() {
            continue;
        }
        context.fetch(repo, &["--all", "--prune", "--progress"])?;
    }
    remote_reached();
    let notice = Notice::new(t().fetched);
    let notice = if offer_auto_fetch {
        notice
            .detail(t().auto_fetch_offer)
            .action(t().enable_auto_fetch, RemoteCommand::EnableAutoFetch)
    } else {
        notice
    };
    Ok(notice.into())
}

/// The remote that remote branch `upstream`, such as `origin/main`, belongs to.
fn remote_of<'a>(refs: &'a Refs, upstream: &str) -> Option<&'a str> {
    refs.remotes
        .iter()
        .map(|remote| remote.name.as_str())
        .filter(|name| {
            upstream.len() > name.len()
                && upstream.starts_with(name)
                && upstream.as_bytes()[name.len()] == b'/'
        })
        .max_by_key(|name| name.len())
}

/// Fetches the remote of each current branch and merges or rebases the branch onto its
/// upstream, putting local changes aside meanwhile.
pub fn update_project(context: &OperationContext, repos: &[usize], rebase: bool) -> Result<Report> {
    let mut totals = (0, 0);
    let mut updated_any = false;
    for &repo in repos {
        let refs = &context.repos[repo].refs;
        let Some(branch) = refs.head.branch().and_then(|name| refs.branch(name)) else {
            continue;
        };
        let Some(upstream) = branch.upstream.as_deref() else {
            continue;
        };
        updated_any = true;
        let before = head_id(context, repo)?;
        if let Some(remote) = remote_of(refs, upstream) {
            context.fetch(repo, &[remote, "--prune", "--progress"])?;
            remote_reached();
        }
        let mode = if rebase { "rebase" } else { "merge" };
        let command = context.command(repo, [mode, "--autostash", upstream]);
        let output = context.run(repo, &command)?;
        if !output.success() {
            if let Some(next_step) = in_progress(context, repo) {
                let pattern = if rebase {
                    t().rebase_conflicts
                } else {
                    t().merge_conflicts
                };
                let notice = Notice::error(fill(pattern, &[("name", &upstream)])).detail(next_step);
                return Ok(with_next_steps(notice, repo, rebase).into());
            }
            return Err(output.check(&command).expect_err("the update failed"));
        }
        if let Some(notice) = autostash_conflicts(context, repo)? {
            return Ok(notice.into());
        }
        if let Some((commits, files)) = progress(context, repo, before)? {
            totals.0 += commits;
            totals.1 += files;
        }
    }
    if !updated_any {
        return Ok(Notice::error(t().no_upstream).into());
    }
    Ok(updated_notice(totals).into())
}

/// Runs a command that needs no more input. Runs off the main thread.
pub fn run(context: &OperationContext, command: RemoteCommand) -> Result<Report> {
    match &command {
        RemoteCommand::PushNow(pushes) => push(context, pushes, 0),
        RemoteCommand::PushUnlessDiverged {
            pushes,
            repos,
            check_remote,
        } => push_unless_diverged(context, pushes, repos, *check_remote),
        RemoteCommand::UpdateAndPush {
            pushes,
            rebase,
            attempts,
        } => update_and_push(context, pushes, *rebase, *attempts),
        RemoteCommand::PullNow(spec) => pull(context, spec),
        RemoteCommand::Fetch { repos } => fetch(context, repos, false),
        RemoteCommand::UpdateProject {
            repos,
            rebase: Some(rebase),
        } => update_project(context, repos, *rebase),
        RemoteCommand::AddRemote { repo, name, url } => {
            context.git(*repo, |git| git.args(["remote", "add", "--", name, url]))?;
            Ok(Notice::new(fill(t().remote_added, &[("name", name)]))
                .action(
                    t().fetch_action,
                    RemoteCommand::Fetch { repos: vec![*repo] },
                )
                .into())
        }
        RemoteCommand::EditRemote {
            repo,
            old_name,
            name,
            url,
        } => {
            if old_name != name {
                context.git(*repo, |git| git.args(["remote", "rename", old_name, name]))?;
            }
            context.git(*repo, |git| git.args(["remote", "set-url", name, url]))?;
            Ok(Notice::new(fill(t().remote_saved, &[("name", name)])).into())
        }
        RemoteCommand::RemoveRemote { repo, name } => {
            context.git(*repo, |git| git.args(["remote", "remove", name]))?;
            Ok(Notice::new(fill(t().remote_removed, &[("name", name)])).into())
        }
        other => bail!("{other:?} needs the user's input first"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_rejected_push_from_other_failures() {
        let output = |stderr: &str| Output {
            code: 1,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        };
        assert!(rejected_by_remote(&output(
            "To ../origin.git\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs\n"
        )));
        assert!(rejected_by_remote(&output(
            " ! [rejected]        main -> main (non-fast-forward)\n"
        )));
        assert!(!rejected_by_remote(&output(
            "fatal: '../nowhere' does not appear to be a git repository\n"
        )));
    }
}
