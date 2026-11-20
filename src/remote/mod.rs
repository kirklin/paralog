pub mod askpass;
pub mod dialogs;
pub mod incoming;
pub mod operations;
pub mod push;
pub mod remotes;

use vcs::ObjectId;

/// Which tags go along with a push.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PushTags {
    None,
    /// Annotated tags on the commits pushed.
    Following,
    All,
}

/// One branch to push from a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushSpec {
    pub repo: usize,
    pub remote: String,
    /// The local branch.
    pub source: String,
    /// The commit of `source` to push up to, when not its tip.
    pub up_to: Option<ObjectId>,
    /// The branch on the remote.
    pub target: String,
    pub set_upstream: bool,
    pub force: bool,
    pub tags: PushTags,
    /// How many commits the push sends, for the notice.
    pub commits: usize,
}

/// A pull of one remote branch into the current branches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullSpec {
    pub repos: Vec<usize>,
    pub remote: String,
    /// The branch on the remote.
    pub branch: String,
    pub rebase: bool,
    pub ff_only: bool,
    pub no_ff: bool,
    pub squash: bool,
    pub no_commit: bool,
}

/// Something to do with remotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteCommand {
    /// Opens the push dialog for `branch`, the current branch when absent, with its commits
    /// up to `up_to` when given.
    Push {
        repos: Vec<usize>,
        branch: Option<String>,
        up_to: Option<ObjectId>,
    },
    PushNow(Vec<PushSpec>),
    /// After "commit and push": pushes the current branches of `repos` where they go by
    /// default, or opens the push dialog when the settings ask for it or a push can't go as
    /// it is.
    PushAfterCommit {
        repos: Vec<usize>,
    },
    /// Pushes `pushes` unless a remote branch has commits the local one lacks while the
    /// local one has commits it lacks; the push dialog for `repos` opens then.
    PushUnlessDiverged {
        pushes: Vec<PushSpec>,
        repos: Vec<usize>,
        check_remote: bool,
    },
    /// Asks what to do about pushes the remote turned down, or brings in the remote's
    /// commits without asking when the settings say so; `attempts` counts the updates made
    /// for these pushes so far.
    ResolveRejected {
        pushes: Vec<PushSpec>,
        attempts: u8,
    },
    /// Brings each branch up to its remote with a merge or a rebase, then pushes again;
    /// `attempts` counts the updates before this one.
    UpdateAndPush {
        pushes: Vec<PushSpec>,
        rebase: bool,
        attempts: u8,
    },
    /// Opens the pull dialog.
    Pull {
        repos: Vec<usize>,
    },
    PullNow(PullSpec),
    Fetch {
        repos: Vec<usize>,
    },
    /// Brings each current branch up to its upstream; asks how when `rebase` is absent.
    UpdateProject {
        repos: Vec<usize>,
        rebase: Option<bool>,
    },
    /// Opens the list of remotes of repository `repo`, the first one when absent, adding one
    /// right away when `adding`.
    ManageRemotes {
        repo: Option<usize>,
        adding: bool,
    },
    AddRemote {
        repo: usize,
        name: String,
        url: String,
    },
    /// Renames remote `old_name` to `name` and points it at `url`.
    EditRemote {
        repo: usize,
        old_name: String,
        name: String,
        url: String,
    },
    RemoveRemote {
        repo: usize,
        name: String,
    },
    /// Fetches from the remotes now and then from now on.
    EnableAutoFetch,
}

impl RemoteCommand {
    /// What the command is called while it runs and in the notice when it fails.
    pub fn title(&self) -> String {
        use crate::i18n::{fill, t};
        match self {
            RemoteCommand::Push { .. }
            | RemoteCommand::ResolveRejected { .. }
            | RemoteCommand::PushAfterCommit { .. } => t().push_title.to_owned(),
            RemoteCommand::PushNow(pushes)
            | RemoteCommand::UpdateAndPush { pushes, .. }
            | RemoteCommand::PushUnlessDiverged { pushes, .. } => {
                let branch = pushes.first().map_or("HEAD", |push| push.source.as_str());
                fill(t().pushing, &[("name", &branch)])
            }
            RemoteCommand::Pull { .. } => t().pull_title.to_owned(),
            RemoteCommand::PullNow(pull) => fill(t().pulling, &[("name", &pull.remote)]),
            RemoteCommand::Fetch { .. } => t().fetching.to_owned(),
            RemoteCommand::UpdateProject { .. } => t().updating_project.to_owned(),
            RemoteCommand::ManageRemotes { .. } => t().manage_remotes.to_owned(),
            RemoteCommand::AddRemote { name, .. } => fill(t().adding_remote, &[("name", name)]),
            RemoteCommand::EditRemote { name, .. } => fill(t().saving_remote, &[("name", name)]),
            RemoteCommand::RemoveRemote { name, .. } => {
                fill(t().removing_remote, &[("name", name)])
            }
            RemoteCommand::EnableAutoFetch => t().enable_auto_fetch.to_owned(),
        }
    }
}
