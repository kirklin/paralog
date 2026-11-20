use crate::branches::BranchCommand;
use crate::file_history::FileCommand;
use crate::history::HistoryCommand;
use crate::remote::RemoteCommand;
use crate::stash::StashCommand;
use crate::worktrees::WorktreeCommand;

/// Something the user can ask for from a menu, a dialog or a notice, or that an operation
/// asks for when it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Branch(BranchCommand),
    Remote(RemoteCommand),
    History(HistoryCommand),
    Stash(StashCommand),
    File(FileCommand),
    Worktree(WorktreeCommand),
}

impl From<FileCommand> for Command {
    fn from(command: FileCommand) -> Self {
        Command::File(command)
    }
}

impl From<WorktreeCommand> for Command {
    fn from(command: WorktreeCommand) -> Self {
        Command::Worktree(command)
    }
}

impl From<BranchCommand> for Command {
    fn from(command: BranchCommand) -> Self {
        Command::Branch(command)
    }
}

impl From<RemoteCommand> for Command {
    fn from(command: RemoteCommand) -> Self {
        Command::Remote(command)
    }
}

impl From<HistoryCommand> for Command {
    fn from(command: HistoryCommand) -> Self {
        Command::History(command)
    }
}

impl From<StashCommand> for Command {
    fn from(command: StashCommand) -> Self {
        Command::Stash(command)
    }
}
