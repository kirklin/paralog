use std::rc::Rc;

use gpui::{App, Window};
use ui::{IconName, MenuBuilder};

use super::{BranchCommand, Mode, RefTarget};
use crate::commands::Command;
use crate::i18n::{fill, t};
use crate::log::model::RefKind;
use crate::protected::ProtectedBranches;
use crate::remote::RemoteCommand;
use crate::worktrees::WorktreeCommand;

/// Runs a command picked from a menu.
pub type CommandHandler = Rc<dyn Fn(Command, &mut Window, &mut App)>;

/// What the menu of a branch or tag needs to know about it.
pub struct RefMenu<'a> {
    pub target: &'a RefTarget,
    /// The branch `HEAD` is on in the target's first repository; `None` when detached.
    pub current: Option<&'a str>,
    pub has_upstream: bool,
    pub favorite: bool,
    /// The target is a protected remote branch, which isn't deleted from here.
    pub protected: bool,
}

/// Whether `target` is a remote branch `protected` covers, its remote left out of the name.
pub fn is_protected_remote(target: &RefTarget, protected: &ProtectedBranches) -> bool {
    target.kind == RefKind::Remote
        && target
            .name
            .split_once('/')
            .is_some_and(|(_, name)| protected.matches(name))
}

/// Adds the commands for a branch or tag to `menu`, each running through `emit`.
pub fn ref_menu(menu: MenuBuilder, info: RefMenu, emit: CommandHandler) -> MenuBuilder {
    let target = info.target.clone();
    let name = target.name.as_str();
    let current = info.current.unwrap_or("HEAD");
    let is_current = target.kind == RefKind::Local && info.current == Some(name);
    let run_command = |command: Command| {
        let emit = emit.clone();
        move |window: &mut Window, cx: &mut App| emit(command.clone(), window, cx)
    };
    let run = |command: BranchCommand| run_command(command.into());
    let mut menu = menu;
    if !is_current {
        menu = menu.entry_with(
            t().checkout,
            Some(IconName::GitBranch),
            None,
            false,
            run(BranchCommand::Checkout {
                target: target.clone(),
                mode: Mode::Plain,
            }),
        );
    }
    menu = menu.entry_with(
        fill(t().new_branch_from, &[("name", &name)]),
        Some(IconName::GitBranchPlus),
        None,
        false,
        run(BranchCommand::NewBranch {
            repos: target.repos.clone(),
            start: Some(name.to_owned()),
        }),
    );
    if !is_current && target.kind != RefKind::Tag && info.current.is_some() {
        menu = menu.entry(
            fill(t().checkout_and_rebase, &[("current", &current)]),
            run(BranchCommand::CheckoutAndRebase {
                target: target.clone(),
                mode: Mode::Plain,
            }),
        );
    }
    if target.kind == RefKind::Local
        && let Some(repo) = target.repos.first()
    {
        menu = menu.entry_with(
            t().new_worktree_action,
            Some(IconName::FolderTree),
            None,
            false,
            run_command(
                WorktreeCommand::New {
                    repo: *repo,
                    branch: Some(name.to_owned()),
                }
                .into(),
            ),
        );
    }
    if !is_current {
        menu = menu
            .separator()
            .entry_with(
                fill(t().compare_with, &[("current", &current)]),
                Some(IconName::GitCompareArrows),
                None,
                false,
                run(BranchCommand::Compare(target.clone())),
            )
            .entry_with(
                t().diff_with_worktree,
                Some(IconName::FileDiff),
                None,
                false,
                run(BranchCommand::DiffWithWorktree(target.clone())),
            );
        if info.current.is_some() {
            menu = menu
                .separator()
                .entry(
                    fill(t().rebase_onto, &[("current", &current), ("name", &name)]),
                    run(BranchCommand::Rebase {
                        target: target.clone(),
                        mode: Mode::Plain,
                    }),
                )
                .entry_with(
                    fill(t().merge_into, &[("name", &name), ("current", &current)]),
                    Some(IconName::GitMerge),
                    None,
                    false,
                    run(BranchCommand::Merge {
                        target: target.clone(),
                        mode: Mode::Plain,
                    }),
                );
        }
    }
    menu = menu.separator();
    if target.kind == RefKind::Local && info.has_upstream {
        menu = menu.entry_with(
            t().update_branch,
            Some(IconName::ArrowDownToLine),
            None,
            false,
            run(BranchCommand::Update(target.clone())),
        );
    }
    if target.kind == RefKind::Local {
        menu = menu.entry_with(
            t().push_ellipsis,
            Some(IconName::ArrowUpFromLine),
            None,
            false,
            run_command(
                RemoteCommand::Push {
                    repos: target.repos.clone(),
                    branch: Some(name.to_owned()),
                    up_to: None,
                }
                .into(),
            ),
        );
    }
    if target.kind == RefKind::Local {
        menu = menu.entry_with(
            t().rename_ellipsis,
            Some(IconName::PenLine),
            None,
            false,
            run(BranchCommand::Rename(target.clone())),
        );
    }
    if !is_current {
        let protected = (info.protected && target.kind == RefKind::Remote)
            .then(|| fill(t().protected_not_deleted, &[("name", &name)]).into());
        menu = menu.entry_unless(
            t().delete_ref,
            Some(IconName::Trash2),
            None,
            protected,
            run(BranchCommand::Delete(target.clone())),
        );
    }
    if target.kind != RefKind::Tag {
        menu = menu.separator().entry_with(
            if info.favorite {
                t().remove_favorite
            } else {
                t().add_favorite
            },
            Some(if info.favorite {
                IconName::StarOff
            } else {
                IconName::Star
            }),
            None,
            false,
            run(BranchCommand::ToggleFavorite(target.clone())),
        );
    }
    menu
}
