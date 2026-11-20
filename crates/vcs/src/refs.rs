use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;
use gix::remote::Direction;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// HEAD points at a local branch.
    Branch {
        name: String,
        target: ObjectId,
    },
    /// HEAD points at a branch that has no commit yet.
    Unborn {
        name: String,
    },
    Detached {
        target: ObjectId,
    },
}

impl Head {
    pub fn target(&self) -> Option<ObjectId> {
        match self {
            Head::Branch { target, .. } | Head::Detached { target } => Some(*target),
            Head::Unborn { .. } => None,
        }
    }

    pub fn branch(&self) -> Option<&str> {
        match self {
            Head::Branch { name, .. } | Head::Unborn { name } => Some(name),
            Head::Detached { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalBranch {
    /// Short name, such as `feat/login`.
    pub name: String,
    pub target: ObjectId,
    /// Short name of the remote branch it tracks, such as `origin/feat/login`.
    pub upstream: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranch {
    pub remote: String,
    /// Name on the remote, such as `main`.
    pub name: String,
    pub target: ObjectId,
}

impl RemoteBranch {
    /// The name as Git prints it, such as `origin/main`.
    pub fn short(&self) -> String {
        format!("{}/{}", self.remote, self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// The commit the tag points at, after following annotated tags.
    pub target: ObjectId,
    pub annotated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub fetch_url: Option<String>,
    pub push_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashEntry {
    pub index: usize,
    pub commit: ObjectId,
    pub message: String,
    pub time: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    Bisect,
    ApplyMailbox,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refs {
    pub head: Head,
    pub branches: Vec<LocalBranch>,
    pub remote_branches: Vec<RemoteBranch>,
    /// For each remote with a `refs/remotes/<remote>/HEAD`, the branch it names.
    pub remote_heads: Vec<(String, String)>,
    pub tags: Vec<Tag>,
    pub remotes: Vec<Remote>,
    pub stashes: Vec<StashEntry>,
    pub operation: Option<Operation>,
    /// The branch a rebase that stopped halfway is rewriting.
    pub rebasing: Option<String>,
}

impl Refs {
    pub fn branch(&self, name: &str) -> Option<&LocalBranch> {
        self.branches.iter().find(|branch| branch.name == name)
    }

    pub fn remote_branch(&self, short: &str) -> Option<&RemoteBranch> {
        self.remote_branches.iter().find(|branch| {
            branch.remote.len() < short.len()
                && short.starts_with(&branch.remote)
                && short[branch.remote.len() + 1..] == branch.name
        })
    }

    /// The commits every ref points at, the tips the history is read from.
    pub fn tips(&self) -> Vec<ObjectId> {
        let mut tips: Vec<ObjectId> = self
            .head
            .target()
            .into_iter()
            .chain(self.branches.iter().map(|branch| branch.target))
            .chain(self.remote_branches.iter().map(|branch| branch.target))
            .chain(self.tags.iter().map(|tag| tag.target))
            .collect();
        tips.sort_unstable();
        tips.dedup();
        tips
    }

    /// The branch that history is measured against: the upstream of the current branch, the
    /// default branch of `origin`, or `main`/`master`.
    pub fn default_branch(&self) -> Option<String> {
        for (remote, branch) in &self.remote_heads {
            if remote == "origin" {
                return Some(format!("{remote}/{branch}"));
            }
        }
        ["main", "master"]
            .into_iter()
            .find(|name| self.branch(name).is_some())
            .map(str::to_owned)
    }
}

/// Whether `name` can name a branch, as `git check-ref-format --branch` decides.
pub fn is_valid_branch_name(name: &str) -> bool {
    !name.is_empty()
        && name != "HEAD"
        && !name.starts_with('-')
        && gix::validate::reference::name_partial(name.as_bytes().as_bstr()).is_ok()
}

/// The local branches `HEAD` moved to or from most recently, newest first, read from the
/// log of `HEAD`; branches that no longer exist are left out.
pub fn recent_branches(repo: &gix::Repository, limit: usize) -> Result<Vec<String>> {
    let head = repo.head().context("HEAD can be read")?;
    let mut platform = head.log_iter();
    let Some(lines) = platform.rev().context("the log of HEAD can be read")? else {
        return Ok(Vec::new());
    };
    let mut names: Vec<String> = Vec::new();
    for line in lines {
        let line = line.context("the log of HEAD can be read")?;
        let message = line.message.to_str_lossy();
        let Some((from, to)) = message
            .strip_prefix("checkout: moving from ")
            .and_then(|rest| rest.split_once(" to "))
        else {
            continue;
        };
        for name in [to, from] {
            let exists = repo
                .try_find_reference(format!("refs/heads/{name}").as_str())
                .ok()
                .flatten()
                .is_some();
            if exists && !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        if names.len() >= limit {
            break;
        }
    }
    names.truncate(limit);
    Ok(names)
}

pub fn read(repo: &gix::Repository) -> Result<Refs> {
    let head = read_head(repo)?;
    let remotes = read_remotes(repo)?;
    let mut branches = Vec::new();
    let mut remote_branches = Vec::new();
    let mut remote_heads = Vec::new();
    let mut tags = Vec::new();

    let platform = repo.references().context("the references can be listed")?;
    for reference in platform
        .local_branches()
        .context("the branches can be listed")?
    {
        let mut reference = reference?;
        let Ok(target) = reference.peel_to_id() else {
            continue;
        };
        let full_name = reference.name().to_owned();
        let name = full_name.shorten().to_str_lossy().into_owned();
        let upstream = repo
            .branch_remote_tracking_ref_name(full_name.as_ref(), Direction::Fetch)
            .and_then(Result::ok)
            .map(|tracking| tracking.shorten().to_str_lossy().into_owned());
        branches.push(LocalBranch {
            name,
            target: target.detach(),
            upstream,
        });
    }

    for reference in platform
        .remote_branches()
        .context("the remote branches can be listed")?
    {
        let mut reference = reference?;
        let short = reference.name().shorten().to_str_lossy().into_owned();
        let Some(remote) = remotes
            .iter()
            .filter(|remote| {
                short.len() > remote.name.len()
                    && short.starts_with(&remote.name)
                    && short.as_bytes()[remote.name.len()] == b'/'
            })
            .max_by_key(|remote| remote.name.len())
        else {
            continue;
        };
        let name = short[remote.name.len() + 1..].to_owned();
        if name == "HEAD" {
            if let gix::refs::TargetRef::Symbolic(target) = reference.target() {
                let target = target.shorten().to_str_lossy();
                if let Some(branch) = target.strip_prefix(&format!("{}/", remote.name)) {
                    remote_heads.push((remote.name.clone(), branch.to_owned()));
                }
            }
            continue;
        }
        let Ok(target) = reference.peel_to_id() else {
            continue;
        };
        remote_branches.push(RemoteBranch {
            remote: remote.name.clone(),
            name,
            target: target.detach(),
        });
    }

    for reference in platform.tags().context("the tags can be listed")? {
        let mut reference = reference?;
        let name = reference.name().shorten().to_str_lossy().into_owned();
        let direct = reference.try_id().map(|id| id.detach());
        let Ok(commit) = reference.peel_to_commit() else {
            continue;
        };
        let target = commit.id;
        tags.push(Tag {
            name,
            annotated: direct != Some(target),
            target,
        });
    }

    branches.sort_by(|a, b| a.name.cmp(&b.name));
    remote_branches.sort_by(|a, b| (&a.remote, &a.name).cmp(&(&b.remote, &b.name)));
    tags.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(Refs {
        head,
        branches,
        remote_branches,
        remote_heads,
        tags,
        remotes,
        stashes: read_stashes(repo)?,
        operation: operation(repo),
        rebasing: rebasing_branch(repo)?,
    })
}

/// The branch a rebase that stopped halfway is rewriting, which git notes in the rebase's
/// folder; `None` without a rebase or when it rebases a detached `HEAD`.
fn rebasing_branch(repo: &gix::Repository) -> Result<Option<String>> {
    for folder in ["rebase-merge", "rebase-apply"] {
        let path = repo.git_dir().join(folder).join("head-name");
        if !path.is_file() {
            continue;
        }
        let name = std::fs::read_to_string(&path)
            .with_context(|| format!("{} can be read", path.display()))?;
        return Ok(name.trim().strip_prefix("refs/heads/").map(str::to_owned));
    }
    Ok(None)
}

/// The operation stopped halfway in `repo`, such as a rebase waiting for conflicts to be
/// resolved.
pub fn operation(repo: &gix::Repository) -> Option<Operation> {
    use gix::state::InProgress;
    repo.state().map(|state| match state {
        InProgress::Merge => Operation::Merge,
        InProgress::Rebase | InProgress::RebaseInteractive | InProgress::ApplyMailboxRebase => {
            Operation::Rebase
        }
        InProgress::CherryPick | InProgress::CherryPickSequence => Operation::CherryPick,
        InProgress::Revert | InProgress::RevertSequence => Operation::Revert,
        InProgress::Bisect => Operation::Bisect,
        InProgress::ApplyMailbox => Operation::ApplyMailbox,
    })
}

/// Whether the rebase in progress, if any, stops to let commits be edited, as `git rebase -i`
/// does.
pub fn is_interactive_rebase(repo: &gix::Repository) -> bool {
    matches!(
        repo.state(),
        Some(gix::state::InProgress::RebaseInteractive)
    )
}

/// What the repository containing `folder` has checked out, or `None` when `folder` is not
/// inside a repository, as a folder holding several repositories is not.
pub fn head_of(folder: &std::path::Path) -> Result<Option<Head>> {
    let Ok(repo) = gix::ThreadSafeRepository::discover(folder) else {
        return Ok(None);
    };
    read_head(&repo.to_thread_local()).map(Some)
}

pub(crate) fn read_head(repo: &gix::Repository) -> Result<Head> {
    let head = repo.head().context("HEAD can be read")?;
    let branch = head
        .referent_name()
        .map(|name| name.shorten().to_str_lossy().into_owned());
    let target = head.id().map(|id| id.detach());
    Ok(match (branch, target) {
        (Some(name), Some(target)) => Head::Branch { name, target },
        (Some(name), None) => Head::Unborn { name },
        (None, Some(target)) => Head::Detached { target },
        (None, None) => anyhow::bail!("HEAD neither names a branch nor a commit"),
    })
}

fn read_remotes(repo: &gix::Repository) -> Result<Vec<Remote>> {
    let mut remotes = Vec::new();
    for name in repo.remote_names() {
        let remote = repo
            .find_remote(name.as_bstr())
            .with_context(|| format!("the remote {name} can be read"))?;
        let url = |direction| {
            remote
                .url(direction)
                .map(|url| url.to_bstring().to_str_lossy().into_owned())
        };
        remotes.push(Remote {
            name: name.to_string(),
            fetch_url: url(Direction::Fetch),
            push_url: url(Direction::Push),
        });
    }
    Ok(remotes)
}

pub(crate) fn read_stashes(repo: &gix::Repository) -> Result<Vec<StashEntry>> {
    let Some(reference) = repo
        .try_find_reference("refs/stash")
        .context("the stash can be read")?
    else {
        return Ok(Vec::new());
    };
    let mut platform = reference.log_iter();
    let Some(entries) = platform.rev().context("the stash log can be read")? else {
        return Ok(Vec::new());
    };
    let mut stashes = Vec::new();
    for (index, entry) in entries.enumerate() {
        let entry = entry.context("a stash log entry can be parsed")?;
        stashes.push(StashEntry {
            index,
            commit: entry.new_oid,
            message: entry.message.to_str_lossy().into_owned(),
            time: entry.signature.time.seconds,
        });
    }
    Ok(stashes)
}
