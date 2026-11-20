use std::rc::Rc;

use gpui::{App, SharedString, Window};
use ui::{IconName, MenuBuilder, MenuHandler};
use vcs::ObjectId;

use super::HistoryCommand;
use crate::branches::menu::CommandHandler;
use crate::branches::{BranchCommand, Mode, RefTarget};
use crate::commands::Command;
use crate::file_history::FileCommand;
use crate::i18n::{fill, t};
use crate::log::model::{LogData, RefKind};
use crate::log::view::CommitKey;
use crate::protected::ProtectedBranches;
use crate::remote::RemoteCommand;

/// Runs an entry of the menu of commits.
type EntryHandler = Box<dyn Fn(&mut Window, &mut App)>;

/// What the selected commits allow, worked out from the log's graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    /// The selected commits, newest first.
    pub keys: Vec<CommitKey>,
    /// The repository of every selected commit, when they share one.
    pub repo: Option<usize>,
    /// The branch `HEAD` is on in that repository; `None` when detached.
    pub branch: Option<String>,
    /// Every selected commit is reachable from `HEAD`.
    pub on_head: bool,
    /// No selected commit is reachable from `HEAD`.
    pub off_head: bool,
    /// Some selected commit is already on a remote branch.
    pub pushed: bool,
    /// The commits from the oldest selected one up to `HEAD`, oldest first, when they form a
    /// line along first parents with no merge among them.
    pub line: Option<Vec<ObjectId>>,
    /// Some selected commit has more than one parent.
    pub has_merge: bool,
    /// The repository has a remote to push to.
    pub has_remote: bool,
    /// For a single selected commit: its first parent and a child of it, to go to.
    pub parent: Option<CommitKey>,
    pub child: Option<CommitKey>,
}

impl Selection {
    pub fn of(data: &LogData, keys: Vec<CommitKey>) -> Self {
        let nodes: Vec<u32> = keys
            .iter()
            .filter_map(|key| data.node_of(key.repo, &key.id))
            .collect();
        let repo = keys
            .first()
            .map(|key| key.repo)
            .filter(|repo| keys.iter().all(|key| key.repo == *repo));
        let refs = repo.map(|repo| &data.repos[repo].refs);
        let head = repo.and_then(|repo| data.heads.get(repo).copied().flatten());
        let (on_head, off_head) = match head {
            Some(head) => {
                let reachable = data.dag.reachable(&[head]);
                (
                    nodes.iter().all(|node| reachable[*node as usize]),
                    nodes.iter().all(|node| !reachable[*node as usize]),
                )
            }
            None => (false, true),
        };
        let pushed = match (repo, refs) {
            (Some(repo), Some(refs)) => {
                let tips: Vec<u32> = refs
                    .remote_branches
                    .iter()
                    .filter_map(|branch| data.node_of(repo, &branch.target))
                    .collect();
                let reachable = data.dag.reachable(&tips);
                nodes.iter().any(|node| reachable[*node as usize])
            }
            _ => false,
        };
        let line = match head {
            Some(head) if on_head && !nodes.is_empty() => first_parent_line(data, head, &nodes),
            _ => None,
        };
        let single = (nodes.len() == 1).then(|| nodes[0]);
        let key_of = |node: u32| {
            let (repo, commit) = data.commit(node);
            CommitKey {
                repo,
                id: commit.id,
            }
        };
        Self {
            repo,
            branch: refs.and_then(|refs| refs.head.branch().map(str::to_owned)),
            on_head,
            off_head,
            pushed,
            line,
            has_merge: nodes.iter().any(|node| data.dag.parents(*node).len() > 1),
            has_remote: refs.is_some_and(|refs| !refs.remotes.is_empty()),
            parent: single
                .and_then(|node| data.dag.parents(node).first().copied())
                .map(key_of),
            child: single
                .and_then(|node| data.children.of_node(node).first().copied())
                .map(key_of),
            keys,
        }
    }

    /// The first protected remote branch, as `origin/main`, that already has one of the
    /// selected commits; their history is not rewritten then.
    pub fn published_to(&self, data: &LogData, protected: &ProtectedBranches) -> Option<String> {
        let repo = self.repo?;
        let nodes: Vec<u32> = self
            .keys
            .iter()
            .filter_map(|key| data.node_of(key.repo, &key.id))
            .collect();
        data.repos[repo]
            .refs
            .remote_branches
            .iter()
            .filter(|branch| protected.matches(&branch.name))
            .find(|branch| {
                data.node_of(repo, &branch.target).is_some_and(|tip| {
                    let reachable = data.dag.reachable(&[tip]);
                    nodes.iter().any(|node| reachable[*node as usize])
                })
            })
            .map(|branch| branch.short())
    }

    /// The selected commits, oldest first.
    pub fn oldest_first(&self) -> Vec<ObjectId> {
        self.keys.iter().rev().map(|key| key.id).collect()
    }

    /// The selected commits, newest first.
    pub fn newest_first(&self) -> Vec<ObjectId> {
        self.keys.iter().map(|key| key.id).collect()
    }

    fn single(&self) -> Option<CommitKey> {
        (self.keys.len() == 1).then(|| self.keys[0])
    }

    fn is_head(&self, data_head: Option<ObjectId>) -> bool {
        self.single().is_some_and(|key| Some(key.id) == data_head)
    }

    /// Whether the history from the oldest selected commit on can be rewritten here.
    fn can_rewrite(&self) -> bool {
        self.branch.is_some() && self.line.is_some()
    }
}

/// The commits from `head` down to the oldest of `nodes` along first parents, oldest first;
/// `None` when a merge lies on the way or not every node is on it.
fn first_parent_line(data: &LogData, head: u32, nodes: &[u32]) -> Option<Vec<ObjectId>> {
    let mut line = Vec::new();
    let mut remaining = nodes.len();
    let mut current = head;
    loop {
        let parents = data.dag.parents(current);
        if parents.len() > 1 {
            return None;
        }
        line.push(data.commit(current).1.id);
        if nodes.contains(&current) {
            remaining -= 1;
            if remaining == 0 {
                line.reverse();
                return Some(line);
            }
        }
        current = *parents.first()?;
    }
}

/// Selects a commit in the log.
pub type GoTo = Rc<dyn Fn(CommitKey, &mut Window, &mut App)>;

/// Actions of the log itself that the menu offers beside the commands.
pub struct LogActions {
    pub copy_hashes: MenuHandler,
    pub go_to: GoTo,
}

/// What the commits of a selection are to the protected branches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Publication {
    /// The first protected remote branch, as `origin/main`, that has one of the commits; the
    /// commands that rewrite history are off then.
    pub published: Option<String>,
    /// Picking the commits notes where each came from, as every one is on a protected branch.
    pub note_source: bool,
}

impl Publication {
    /// What the commits of `selection` are to `protected`, the cherry-pick note asked for when
    /// `suffix`.
    pub fn of(
        selection: &Selection,
        data: &LogData,
        protected: &ProtectedBranches,
        suffix: bool,
    ) -> Self {
        let note_source = suffix
            && !selection.keys.is_empty()
            && selection.keys.iter().all(|key| {
                Selection::of(data, vec![*key])
                    .published_to(data, protected)
                    .is_some()
            });
        Self {
            published: selection.published_to(data, protected),
            note_source,
        }
    }
}

/// Adds the commands for the commits of `selection` to `menu`. The commands that rewrite
/// history are off for commits already on a protected branch.
pub fn commit_menu(
    menu: MenuBuilder,
    selection: &Selection,
    head: Option<ObjectId>,
    publication: Publication,
    emit: CommandHandler,
    actions: LogActions,
) -> MenuBuilder {
    let Publication {
        published,
        note_source,
    } = publication;
    let protected_reason: Option<SharedString> = published
        .as_ref()
        .map(|branch| fill(t().published_to_protected, &[("branch", branch)]).into());
    // An entry that rewrites history, off with the reason while the commits are published.
    let rewriting = |menu: MenuBuilder,
                     label: &'static str,
                     icon: Option<IconName>,
                     disabled: bool,
                     handler: EntryHandler| {
        match &protected_reason {
            Some(reason) if !disabled => {
                menu.entry_unless(label, icon, None, Some(reason.clone()), handler)
            }
            _ => menu.entry_with(label, icon, None, disabled, handler),
        }
    };
    let run = |command: Command| {
        let emit = emit.clone();
        move |window: &mut Window, cx: &mut App| emit(command.clone(), window, cx)
    };
    let history = |command: HistoryCommand| run(command.into());
    let single = selection.single();
    let repo = selection.repo.unwrap_or(0);
    let copy = actions.copy_hashes.clone();
    let mut menu = menu
        .entry_with(
            t().copy_hash,
            Some(IconName::Copy),
            Some("⇧⌘C"),
            false,
            move |window, cx| copy(window, cx),
        )
        .entry_with(
            t().create_patch_action,
            Some(IconName::FileDiff),
            None,
            selection.repo.is_none(),
            history(HistoryCommand::CreatePatch {
                repo,
                commits: selection.oldest_first(),
                path: None,
            }),
        )
        .entry_with(
            t().cherry_pick,
            Some(IconName::GitCommitHorizontal),
            None,
            selection.repo.is_none() || !selection.off_head || selection.has_merge,
            history(HistoryCommand::CherryPick {
                repo,
                commits: selection.oldest_first(),
                note_source,
            }),
        )
        .separator();

    // Entries for one commit are disabled when more are selected; they name the first.
    let commit = selection.keys[0].id;
    let hash = commit.to_string();
    menu = menu
        .entry_with(
            t().checkout_revision_here,
            Some(IconName::GitBranch),
            None,
            single.is_none(),
            run(BranchCommand::CheckoutRevision {
                repos: vec![repo],
                revision: Some(hash.clone()),
                mode: Mode::Plain,
            }
            .into()),
        )
        .entry_with(
            t().compare_with_local,
            Some(IconName::GitCompareArrows),
            None,
            single.is_none(),
            run(BranchCommand::DiffWithWorktree(RefTarget::new(
                RefKind::Head,
                hash.clone(),
                vec![repo],
            ))
            .into()),
        )
        .entry_with(
            t().show_repository_action,
            Some(IconName::FolderTree),
            None,
            single.is_none(),
            run(FileCommand::ShowRepository { repo, commit }.into()),
        )
        .separator();

    let unpushed_head = selection.is_head(head) && !selection.pushed && !selection.has_merge;
    menu = menu
        .entry_with(
            t().reset_here,
            Some(IconName::RotateCcw),
            None,
            single.is_none(),
            history(HistoryCommand::Reset {
                repo,
                commit,
                mode: None,
            }),
        )
        .entry_with(
            t().revert_commit,
            Some(IconName::Undo2),
            None,
            selection.repo.is_none() || !selection.on_head || selection.has_merge,
            history(HistoryCommand::Revert {
                repo,
                commits: selection.newest_first(),
            }),
        )
        .separator();
    // Undoing takes back a commit that only this branch has, so a published one stays.
    let undo_disabled = !unpushed_head || selection.branch.is_none();
    let menu_with_undo = rewriting(
        menu,
        t().undo_commit,
        Some(IconName::Undo),
        undo_disabled,
        Box::new(history(HistoryCommand::Undo { repo, commit })),
    );
    menu = menu_with_undo.separator();

    let rewrite_one = single.is_some()
        && selection.branch.is_some()
        && selection.on_head
        && (selection.is_head(head) || selection.line.is_some());
    menu = rewriting(
        menu,
        t().reword_action,
        Some(IconName::Pencil),
        !rewrite_one,
        Box::new(history(HistoryCommand::Reword {
            repo,
            commit,
            message: None,
        })),
    );
    menu = rewriting(
        menu,
        t().fixup_action,
        None,
        single.is_none() || !selection.on_head || selection.branch.is_none(),
        Box::new(history(HistoryCommand::PrepareFixup {
            repo,
            commit,
            squash: false,
        })),
    );
    menu = rewriting(
        menu,
        t().squash_into_action,
        None,
        single.is_none() || !selection.on_head || selection.branch.is_none(),
        Box::new(history(HistoryCommand::PrepareFixup {
            repo,
            commit,
            squash: true,
        })),
    );
    menu = rewriting(
        menu,
        t().squash_commits_action,
        None,
        selection.keys.len() < 2 || !selection.can_rewrite(),
        Box::new(history(HistoryCommand::Squash {
            repo,
            commits: selection.oldest_first(),
            message: None,
        })),
    );
    menu = rewriting(
        menu,
        t().drop_commits_action,
        Some(IconName::Trash2),
        !selection.can_rewrite(),
        Box::new(history(HistoryCommand::Drop {
            repo,
            commits: selection.oldest_first(),
        })),
    );
    menu = rewriting(
        menu,
        t().rebase_here_action,
        None,
        single.is_none() || !selection.can_rewrite(),
        Box::new(history(HistoryCommand::Rebase {
            repo,
            base: commit,
            steps: None,
        })),
    );
    menu = menu
        .entry_with(
            t().push_up_to_action,
            Some(IconName::ArrowUpFromLine),
            None,
            single.is_none()
                || !selection.on_head
                || selection.pushed
                || selection.branch.is_none()
                || !selection.has_remote,
            run(RemoteCommand::Push {
                repos: vec![repo],
                branch: None,
                up_to: Some(commit),
            }
            .into()),
        )
        .separator()
        .entry_with(
            t().new_branch_action,
            Some(IconName::GitBranchPlus),
            Some("⌥⌘N"),
            single.is_none(),
            run(BranchCommand::NewBranch {
                repos: vec![repo],
                start: Some(hash.clone()),
            }
            .into()),
        )
        .entry_with(
            t().new_tag_action,
            Some(IconName::Tag),
            None,
            single.is_none(),
            run(BranchCommand::NewTag {
                repos: vec![repo],
                target: Some(hash),
            }
            .into()),
        )
        .separator();

    let go_to = |key: Option<CommitKey>| {
        let go_to = actions.go_to.clone();
        move |window: &mut Window, cx: &mut App| {
            if let Some(key) = key {
                go_to(key, window, cx)
            }
        }
    };
    menu.entry_with(
        t().go_to_parent,
        Some(IconName::ArrowDown),
        Some("←"),
        selection.parent.is_none(),
        go_to(selection.parent),
    )
    .entry_with(
        t().go_to_child,
        Some(IconName::ArrowUp),
        Some("→"),
        selection.child.is_none(),
        go_to(selection.child),
    )
}
