use anyhow::{Context as _, Result};
use gix::ObjectId;

use crate::changes::{self, FileChange};

/// What a stash holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashContents {
    /// The commit the stash was made on.
    pub base: ObjectId,
    /// Changes to tracked files since `base`, staged or not.
    pub tracked: Vec<FileChange>,
    /// The commit with the untracked files the stash took, if it took any.
    pub untracked_commit: Option<ObjectId>,
    /// Files Git did not track that the stash took.
    pub untracked: Vec<FileChange>,
}

/// The files stash `stash` holds, from the commits Git makes for it: the commit it was made
/// on, the index, and the untracked files when asked to take them.
pub fn contents(repo: &gix::Repository, stash: ObjectId) -> Result<StashContents> {
    let commit = repo
        .find_commit(stash)
        .with_context(|| format!("stash {stash} can be read"))?;
    let parents: Vec<ObjectId> = commit.parent_ids().map(|id| id.detach()).collect();
    let base = *parents
        .first()
        .with_context(|| format!("stash {stash} names the commit it was made on"))?;
    let untracked_commit = parents.get(2).copied();
    Ok(StashContents {
        base,
        tracked: changes::between_commits(repo, Some(base), stash)?,
        untracked_commit,
        untracked: match untracked_commit {
            Some(untracked) => changes::between_commits(repo, None, untracked)?,
            None => Vec::new(),
        },
    })
}

/// The name Git gives stash `stash` now, such as `stash@{1}`; it changes as stashes come and
/// go, so it is looked up right before use.
pub fn reference(repo: &gix::Repository, stash: ObjectId) -> Result<String> {
    let stashes = crate::refs::read_stashes(repo)?;
    let entry = stashes
        .iter()
        .find(|entry| entry.commit == stash)
        .with_context(|| format!("{stash} is no longer a stash"))?;
    Ok(format!("stash@{{{}}}", entry.index))
}

/// Where a stash's message says it was made, and what it says after that: Git writes
/// `WIP on <branch>: <commit>` or `On <branch>: <message>`.
pub fn describe(message: &str) -> (Option<&str>, &str) {
    for prefix in ["WIP on ", "On "] {
        if let Some(rest) = message.strip_prefix(prefix)
            && let Some((branch, text)) = rest.split_once(": ")
        {
            return (Some(branch), text);
        }
    }
    (None, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_branch_out_of_stash_messages() {
        assert_eq!(
            describe("WIP on main: 1a2b3c4 feat: start"),
            (Some("main"), "1a2b3c4 feat: start")
        );
        assert_eq!(
            describe("On feat/pay: halfway through refunds"),
            (Some("feat/pay"), "halfway through refunds")
        );
        assert_eq!(describe("autostash"), (None, "autostash"));
    }
}
