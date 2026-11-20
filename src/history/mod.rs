pub mod dialogs;
pub mod menu;
pub mod operations;
pub mod rebase;
pub mod rebase_dialog;

use std::path::PathBuf;

use vcs::ObjectId;

use crate::format::short_hash;
use crate::i18n::{fill, t};

/// How a reset moves the branch and what it does to staged and working tree changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    /// Keeps everything; the commits left behind become staged changes.
    Soft,
    /// Keeps the working tree; the commits left behind become unstaged changes.
    Mixed,
    /// Throws away staged and working tree changes.
    Hard,
    /// Keeps the working tree and stops if a change there would be overwritten.
    Keep,
}

impl ResetMode {
    pub const ALL: [ResetMode; 4] = [Self::Soft, Self::Mixed, Self::Hard, Self::Keep];

    pub fn flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
            Self::Keep => "--keep",
        }
    }
}

/// What an interactive rebase does with one commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebaseAction {
    Pick,
    /// Keeps the commit with a new message.
    Reword,
    /// Stops after the commit so it can be changed.
    Edit,
    /// Joins the commit into the one before it, combining the messages.
    Squash,
    /// Joins the commit into the one before it, keeping that one's message.
    Fixup,
    Drop,
}

impl RebaseAction {
    /// The word git's list of steps uses.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Pick | Self::Reword => "pick",
            Self::Edit => "edit",
            Self::Squash | Self::Fixup => "fixup",
            Self::Drop => "drop",
        }
    }

    /// Whether the commit joins the one before it.
    pub fn joins(self) -> bool {
        matches!(self, Self::Squash | Self::Fixup)
    }
}

/// One commit of an interactive rebase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebaseStep {
    pub commit: ObjectId,
    pub action: RebaseAction,
    /// The message the commit ends with, when it changes: a reword, or a commit others are
    /// squashed into.
    pub message: Option<String>,
}

impl RebaseStep {
    pub fn pick(commit: ObjectId) -> Self {
        Self {
            commit,
            action: RebaseAction::Pick,
            message: None,
        }
    }
}

/// Something to do with commits picked in the log, or with an operation that stopped
/// halfway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryCommand {
    /// Applies `commits`, oldest first, on top of the current branch; with `note_source`, each
    /// new commit's message names the commit it came from.
    CherryPick {
        repo: usize,
        commits: Vec<ObjectId>,
        note_source: bool,
    },
    /// Adds commits that undo `commits`, newest first.
    Revert { repo: usize, commits: Vec<ObjectId> },
    /// Moves the current branch to `commit`; asks how when `mode` is absent.
    Reset {
        repo: usize,
        commit: ObjectId,
        mode: Option<ResetMode>,
    },
    /// Takes the last commit back into the changes and its message into the commit panel.
    Undo { repo: usize, commit: ObjectId },
    /// Gives `commit` a new message; asks for it when absent.
    Reword {
        repo: usize,
        commit: ObjectId,
        message: Option<String>,
    },
    /// Joins `commits`, oldest first, into one commit; asks for the message when absent.
    Squash {
        repo: usize,
        commits: Vec<ObjectId>,
        message: Option<String>,
    },
    /// Removes `commits`, oldest first, from the current branch.
    Drop { repo: usize, commits: Vec<ObjectId> },
    /// Moves the current branch from `from` back to `to`, where it was before an operation,
    /// keeping the local changes; the branch must still be at `from`.
    RestoreHead {
        repo: usize,
        from: ObjectId,
        to: ObjectId,
    },
    /// A commit was undone: puts its message into the commit panel and, when the settings
    /// say so, offers a changelist for `files`, its changes.
    Undone {
        repo: usize,
        message: String,
        files: Vec<String>,
    },
    /// Rebases the current branch from `base` on, step by step; opens the editor of the
    /// steps when they are absent.
    Rebase {
        repo: usize,
        base: ObjectId,
        steps: Option<Vec<RebaseStep>>,
    },
    /// Writes `commits`, oldest first, as a patch file; asks where when `path` is absent.
    CreatePatch {
        repo: usize,
        commits: Vec<ObjectId>,
        path: Option<PathBuf>,
    },
    /// A patch was written to `path`: shows it in its folder, or asks whether to, as the
    /// settings say.
    PatchCreated { path: PathBuf },
    /// Starts a commit that `git rebase --autosquash` joins into `commit`.
    PrepareFixup {
        repo: usize,
        commit: ObjectId,
        squash: bool,
    },
    /// Puts `message` into the commit panel.
    FillMessage(String),
    /// Lists the files of `repo` in conflict, to take a side of or to merge.
    ResolveConflicts { repo: usize },
    /// Opens the merge window for conflicted file `path`.
    MergeFile { repo: usize, path: String },
    /// Takes our (or their) whole version of each of `paths`.
    AcceptSide {
        repo: usize,
        paths: Vec<String>,
        ours: bool,
    },
    /// Keeps `text` as the merged `path` and marks it resolved.
    SaveMerge {
        repo: usize,
        path: String,
        text: String,
    },
    /// Goes on with the rebase, cherry-pick, revert or merge that stopped.
    Continue { repo: usize },
    /// Leaves out the commit the operation stopped at and goes on.
    Skip { repo: usize },
    /// Gives up the operation that stopped and goes back to where it started.
    Abort { repo: usize },
}

impl HistoryCommand {
    /// For a cherry-pick or a revert, its repository and the first commit it applies.
    pub fn applied_commit(&self) -> Option<(usize, ObjectId)> {
        match self {
            Self::CherryPick { repo, commits, .. } | Self::Revert { repo, commits } => {
                commits.first().map(|commit| (*repo, *commit))
            }
            _ => None,
        }
    }

    /// What the command is called while it runs and in the notice when it fails.
    pub fn title(&self) -> String {
        let count =
            |pattern: &str, commits: &[ObjectId]| fill(pattern, &[("count", &commits.len())]);
        match self {
            Self::CherryPick { commits, .. } => count(t().cherry_picking, commits),
            Self::Revert { commits, .. } => count(t().reverting, commits),
            Self::Reset { commit, .. } => {
                fill(t().resetting_to, &[("name", &short_hash(commit, 8))])
            }
            Self::Undo { .. } | Self::Undone { .. } => t().undo_commit.to_owned(),
            Self::RestoreHead { .. } => t().undo_drop.to_owned(),
            Self::PatchCreated { .. } => t().create_patch.to_owned(),
            Self::Reword { .. } => t().reword.to_owned(),
            Self::Squash { commits, .. } => count(t().squashing, commits),
            Self::Drop { commits, .. } => count(t().dropping, commits),
            Self::Rebase { .. } => t().interactive_rebase.to_owned(),
            Self::CreatePatch { .. } => t().create_patch.to_owned(),
            Self::PrepareFixup { .. } | Self::FillMessage(_) => t().commit.to_owned(),
            Self::ResolveConflicts { .. } | Self::AcceptSide { .. } => {
                t().resolve_conflicts.to_owned()
            }
            Self::MergeFile { path, .. } | Self::SaveMerge { path, .. } => {
                fill(t().merge_tab, &[("name", &path)])
            }
            Self::Continue { .. } => t().continue_operation.to_owned(),
            Self::Skip { .. } => t().skip_commit.to_owned(),
            Self::Abort { .. } => t().abort_operation.to_owned(),
        }
    }
}
