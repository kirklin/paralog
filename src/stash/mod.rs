pub mod dialogs;
pub mod panel;

use anyhow::{Context as _, Result};
use vcs::ObjectId;

use crate::history::HistoryCommand;
use crate::i18n::{fill, t};
use crate::project::{Notice, OperationContext, Report};

/// How to put local changes aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashSpec {
    pub message: String,
    /// Leaves staged changes in place as well as putting them aside.
    pub keep_index: bool,
    /// Takes the files Git does not track too.
    pub untracked: bool,
}

/// Something to do with stashes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StashCommand {
    /// Puts the local changes of `repos` aside; asks how when `spec` is absent.
    Save {
        repos: Vec<usize>,
        spec: Option<StashSpec>,
    },
    /// Brings stash `commit` back into the working tree, dropping it when `pop`.
    Apply {
        repo: usize,
        commit: ObjectId,
        pop: bool,
    },
    /// Deletes stash `commit`; asks first unless `confirmed`.
    Drop {
        repo: usize,
        commit: ObjectId,
        confirmed: bool,
    },
    /// Deletes every stash of `repo`; asks first unless `confirmed`.
    Clear { repo: usize, confirmed: bool },
    /// Makes branch `name` where stash `commit` was made and brings the stash back on it;
    /// asks for the name when absent.
    Branch {
        repo: usize,
        commit: ObjectId,
        name: Option<String>,
    },
}

impl StashCommand {
    /// What the command is called while it runs and in the notice when it fails.
    pub fn title(&self) -> String {
        match self {
            Self::Save { .. } => t().stash_changes.to_owned(),
            Self::Apply { pop: false, .. } => t().apply_stash.to_owned(),
            Self::Apply { pop: true, .. } => t().pop_stash.to_owned(),
            Self::Drop { .. } => t().drop_stash.to_owned(),
            Self::Clear { .. } => t().clear_stashes.to_owned(),
            Self::Branch { name, .. } => fill(
                t().new_branch_from_stash,
                &[("name", &name.as_deref().unwrap_or_default())],
            ),
        }
    }
}

/// Git cleans and restores the untracked files of a stash through pathspecs of its own, which
/// literal pathspecs break: the files stay behind, and bringing the stash back then fails.
const PATTERN_PATHSPECS: (&str, &str) = ("GIT_LITERAL_PATHSPECS", "0");

/// The stash ref of `repo`, to tell whether a push made a stash.
fn stash_tip(context: &OperationContext, repo: usize) -> Result<Option<ObjectId>> {
    let gix = context.repos[repo].repo.gix();
    let reference = gix
        .try_find_reference("refs/stash")
        .context("the stash can be read")?;
    Ok(reference.and_then(|reference| reference.target().try_id().map(|id| id.to_owned())))
}

pub fn save(context: &OperationContext, repos: &[usize], spec: &StashSpec) -> Result<Report> {
    let mut saved = 0;
    for &repo in repos {
        let before = stash_tip(context, repo)?;
        let mut args = vec!["stash".to_owned(), "push".to_owned()];
        if spec.keep_index {
            args.push("--keep-index".into());
        }
        if spec.untracked {
            args.push("--include-untracked".into());
        }
        let message = spec.message.trim();
        if !message.is_empty() {
            args.push("--message".into());
            args.push(message.to_owned());
        }
        context.git(repo, |git| {
            git.args(&args)
                .env(PATTERN_PATHSPECS.0, PATTERN_PATHSPECS.1)
        })?;
        if stash_tip(context, repo)? != before {
            saved += 1;
        }
    }
    if saved == 0 {
        return Ok(Notice::info(t().nothing_to_stash).into());
    }
    Ok(Notice::new(t().stashed).into())
}

/// Runs `git stash <verb>` on stash `commit` under the name it has now, returning the
/// command with what it did.
fn on_stash(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
    verb: &str,
    extra: &[&str],
) -> Result<(vcs::command::GitCommand, vcs::command::Output)> {
    let reference = vcs::stash::reference(&context.repos[repo].repo.gix(), commit)?;
    let mut args = vec!["stash", verb];
    args.extend(extra);
    args.push(&reference);
    let command = context
        .command(repo, &args)
        .env(PATTERN_PATHSPECS.0, PATTERN_PATHSPECS.1);
    let output = context.run(repo, &command)?;
    Ok((command, output))
}

pub fn apply(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
    pop: bool,
) -> Result<Report> {
    let (command, output) = on_stash(
        context,
        repo,
        commit,
        if pop { "pop" } else { "apply" },
        &[],
    )?;
    if vcs::status::has_conflicts(&context.repos[repo].repo)? {
        return Ok(Notice::error(t().stash_conflicts)
            .detail(t().stash_kept)
            .action(
                t().resolve_conflicts,
                HistoryCommand::ResolveConflicts { repo },
            )
            .into());
    }
    output.check(&command)?;
    Ok(Notice::new(if pop {
        t().stash_popped
    } else {
        t().stash_applied
    })
    .into())
}

pub fn drop(context: &OperationContext, repo: usize, commit: ObjectId) -> Result<Report> {
    let (command, output) = on_stash(context, repo, commit, "drop", &[])?;
    output.check(&command)?;
    Ok(Notice::new(t().stash_dropped).into())
}

pub fn clear(context: &OperationContext, repo: usize) -> Result<Report> {
    context.git(repo, |git| git.args(["stash", "clear"]))?;
    Ok(Notice::new(t().stashes_cleared).into())
}

pub fn branch(
    context: &OperationContext,
    repo: usize,
    commit: ObjectId,
    name: &str,
) -> Result<Report> {
    let (command, output) = on_stash(context, repo, commit, "branch", &[name])?;
    output.check(&command)?;
    Ok(Notice::new(fill(t().branch_from_stash_made, &[("name", &name)])).into())
}

/// Runs a command that needs no more input. Runs off the main thread.
pub fn run(context: &OperationContext, command: StashCommand) -> Result<Report> {
    match &command {
        StashCommand::Save {
            repos,
            spec: Some(spec),
        } => save(context, repos, spec),
        StashCommand::Apply { repo, commit, pop } => apply(context, *repo, *commit, *pop),
        StashCommand::Drop {
            repo,
            commit,
            confirmed: true,
        } => drop(context, *repo, *commit),
        StashCommand::Clear {
            repo,
            confirmed: true,
        } => clear(context, *repo),
        StashCommand::Branch {
            repo,
            commit,
            name: Some(name),
        } => branch(context, *repo, *commit, name),
        other => anyhow::bail!("{other:?} needs the user's input first"),
    }
}
