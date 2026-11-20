use crate::branches::BranchCommand;
use crate::history::HistoryCommand;
use crate::remote::RemoteCommand;
use crate::stash::StashCommand;

/// Something the user can ask for from a menu, a dialog or a notice, or that an operation
/// asks for when it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Branch(BranchCommand),
    Remote(RemoteCommand),
    History(HistoryCommand),
    Stash(StashCommand),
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
