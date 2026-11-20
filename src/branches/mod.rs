pub mod compare;
pub mod dialogs;
pub mod menu;
pub mod operations;
pub mod popup;

use vcs::ObjectId;
use vcs::refs::Refs;

use crate::log::model::RefKind;

/// A branch or tag the commands act on, in the repositories that have it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RefTarget {
    pub kind: RefKind,
    /// As Git names it: `feat/login`, `origin/main` or `v1.0`.
    pub name: String,
    pub repos: Vec<usize>,
}

impl RefTarget {
    pub fn new(kind: RefKind, name: impl Into<String>, repos: Vec<usize>) -> Self {
        Self {
            kind,
            name: name.into(),
            repos,
        }
    }

    /// The local branch a remote branch is checked out as: its name without the remote.
    pub fn local_name(&self, refs: &Refs) -> String {
        match self.kind {
            RefKind::Remote => refs
                .remote_branch(&self.name)
                .map(|branch| branch.name.clone())
                .unwrap_or_else(|| {
                    self.name
                        .split_once('/')
                        .map_or(self.name.clone(), |(_, name)| name.to_owned())
                }),
            _ => self.name.clone(),
        }
    }

    /// The name to show: a commit named by its full hash shows the short hash.
    pub fn label(&self) -> String {
        match ObjectId::from_hex(self.name.as_bytes()) {
            Ok(id) if self.kind == RefKind::Head => crate::format::short_hash(&id, 8),
            _ => self.name.clone(),
        }
    }
}

/// How an operation deals with local changes in its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Stops and asks when local changes are in the way.
    Plain,
    /// Puts the local changes aside, runs the operation and brings them back.
    Smart,
    /// Throws away the local changes in the way; only for checking out.
    Force,
}

/// Something to do with branches and tags, from a menu, a dialog or a notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchCommand {
    Checkout {
        target: RefTarget,
        mode: Mode,
    },
    /// Checks out a commit, leaving `HEAD` detached; without a revision it asks for one.
    CheckoutRevision {
        repos: Vec<usize>,
        revision: Option<String>,
        mode: Mode,
    },
    /// Asks for the name of a new branch starting at `start`, `HEAD` when absent.
    NewBranch {
        repos: Vec<usize>,
        start: Option<String>,
    },
    /// Asks for the name of a new tag on `target`, `HEAD` when absent.
    NewTag {
        repos: Vec<usize>,
        target: Option<String>,
    },
    /// Checks the branch out and rebases it onto the current branch.
    CheckoutAndRebase {
        target: RefTarget,
        mode: Mode,
    },
    /// Rebases the current branch onto the target.
    Rebase {
        target: RefTarget,
        mode: Mode,
    },
    /// Merges the target into the current branch.
    Merge {
        target: RefTarget,
        mode: Mode,
    },
    /// Brings a branch up to its upstream without merging.
    Update(RefTarget),
    /// Asks for a new name.
    Rename(RefTarget),
    Delete(RefTarget),
    /// Deletes a local branch that is not merged anywhere.
    ForceDelete(RefTarget),
    /// Puts deleted refs back where they pointed.
    Restore {
        name: String,
        refs: Vec<(usize, String, ObjectId)>,
    },
    /// Lists the commits the target and the current branch have that the other lacks.
    Compare(RefTarget),
    /// Lists the files the target differs in from the working tree.
    DiffWithWorktree(RefTarget),
    ToggleFavorite(RefTarget),
    /// Asks what to do about the local changes that stopped `blocked`.
    ResolveBlocked {
        blocked: Box<BranchCommand>,
        files: Vec<String>,
    },
}

impl BranchCommand {
    /// What the command is called while it runs and in the notice when it fails.
    pub fn title(&self) -> String {
        use crate::i18n::{fill, t};
        let named = |pattern: &str, name: &str| fill(pattern, &[("name", &name)]);
        match self {
            BranchCommand::Checkout { target, .. } => named(t().checking_out, &target.name),
            BranchCommand::CheckoutRevision { revision, .. } => {
                named(t().checking_out, revision.as_deref().unwrap_or("HEAD"))
            }
            BranchCommand::CheckoutAndRebase { target, .. }
            | BranchCommand::Rebase { target, .. } => named(t().rebasing, &target.name),
            BranchCommand::Merge { target, .. } => named(t().merging, &target.name),
            BranchCommand::Update(target) => named(t().updating, &target.name),
            BranchCommand::Delete(target) | BranchCommand::ForceDelete(target) => {
                named(t().deleting, &target.name)
            }
            BranchCommand::Restore { name, .. } => named(t().restoring, name),
            BranchCommand::Rename(target) => named(t().renaming_branch, &target.name),
            BranchCommand::NewBranch { .. } => t().new_branch_title.to_owned(),
            BranchCommand::NewTag { .. } => t().new_tag_title.to_owned(),
            BranchCommand::Compare(target) | BranchCommand::DiffWithWorktree(target) => {
                target.label()
            }
            BranchCommand::ToggleFavorite(target) => target.name.clone(),
            BranchCommand::ResolveBlocked { blocked, .. } => blocked.title(),
        }
    }

    /// The same command dealing with local changes as `mode` says.
    pub fn with_mode(&self, mode: Mode) -> BranchCommand {
        let mut command = self.clone();
        match &mut command {
            BranchCommand::Checkout { mode: slot, .. }
            | BranchCommand::CheckoutRevision { mode: slot, .. }
            | BranchCommand::CheckoutAndRebase { mode: slot, .. }
            | BranchCommand::Rebase { mode: slot, .. }
            | BranchCommand::Merge { mode: slot, .. } => *slot = mode,
            _ => {}
        }
        command
    }
}
