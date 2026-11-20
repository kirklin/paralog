mod support;

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext, point, px};
use paralog::branches::dialogs::ConfirmDialog;
use paralog::windows::Windows;
use paralog::workspace::{Tab, Workspace};
use paralog::worktrees::WorktreeCommand;
use paralog::worktrees::dialog::NewWorktreeDialog;
use paralog::worktrees::view::{WorktreeRow, WorktreesView};
use support::{Fixture, click, open_workspace, settle, toast_titles, wait};
use ui::Menu;

fn root(fixture: &Fixture) -> PathBuf {
    fixture.path().canonicalize().unwrap()
}

/// Where a working tree for `branch` goes by default: beside the fixture.
fn beside(fixture: &Fixture, branch: &str) -> PathBuf {
    let root = root(fixture);
    let name = root.file_name().unwrap().to_string_lossy().into_owned();
    root.parent()
        .unwrap()
        .join(format!("{name}-{}", branch.replace('/', "-")))
}

fn listed(view: &Entity<WorktreesView>, cx: &mut VisualTestContext) -> Vec<(PathBuf, bool)> {
    view.read_with(cx, |view, _| {
        view.rows()
            .iter()
            .filter_map(|row| match row {
                WorktreeRow::Worktree { worktree, .. } => {
                    Some((worktree.path.clone(), worktree.prunable))
                }
                WorktreeRow::Repo(_) => None,
            })
            .collect()
    })
}

fn view(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<WorktreesView> {
    click("button-tab-worktrees", cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Worktrees
    );
    let view = workspace.read_with(cx, |workspace, _| workspace.worktrees().clone());
    wait(cx, |cx| view.read_with(cx, |view, _| !view.is_loading()));
    view
}

fn new_worktree(
    workspace: &Entity<Workspace>,
    branch: Option<&str>,
    cx: &mut VisualTestContext,
) -> Entity<NewWorktreeDialog> {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_worktree_command(
            WorktreeCommand::New {
                repo: 0,
                branch: branch.map(str::to_owned),
            },
            window,
            cx,
        )
    });
    workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<NewWorktreeDialog>()
        })
        .expect("the dialog asks where")
}

fn remove(path: &Path) {
    std::fs::remove_dir_all(path).ok();
}

#[gpui::test]
fn adds_a_working_tree_on_a_new_branch_beside_the_project(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let target = beside(&fixture, "feat/cart");
    let (workspace, cx) = open_workspace(&fixture, cx);
    let worktrees = view(&workspace, cx);
    assert_eq!(listed(&worktrees, cx), [(root(&fixture), false)]);

    let dialog = new_worktree(&workspace, None, cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.is_new_branch()));
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.base().to_owned()),
        "main"
    );
    let name = dialog.read_with(cx, |dialog, _| dialog.name().clone());
    name.update_in(cx, |input, window, cx| {
        input.replace("feat/cart", window, cx)
    });
    cx.run_until_parked();
    let path = dialog.read_with(cx, |dialog, cx| dialog.path().read(cx).text().to_string());
    assert_eq!(PathBuf::from(path), target);
    dialog.update(cx, |dialog, cx| dialog.set_open(false, cx));
    click("button-worktree-create", cx);
    settle(&workspace, cx);
    wait(cx, |cx| listed(&worktrees, cx).len() == 2);

    assert_eq!(
        listed(&worktrees, cx),
        [(root(&fixture), false), (target.clone(), false)]
    );
    assert_eq!(
        fixture.git(&["-C", target.to_str().unwrap(), "branch", "--show-current"]),
        "feat/cart"
    );
    assert!(
        toast_titles(&workspace, cx)
            .iter()
            .any(|title| title.starts_with("已新建工作树"))
    );
    remove(&target);
}

#[gpui::test]
fn checks_out_a_branch_in_a_working_tree_and_opens_it(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    fixture.git(&["branch", "topic"]);
    let target = beside(&fixture, "topic");
    let (workspace, cx) = open_workspace(&fixture, cx);
    let dialog = new_worktree(&workspace, Some("topic"), cx);
    assert!(
        dialog.read_with(cx, |dialog, _| !dialog.is_new_branch()),
        "a branch no working tree has is checked out"
    );
    click("button-worktree-create", cx);
    settle(&workspace, cx);
    let opened = cx.read(|cx| cx.global::<Windows>().projects());
    assert_eq!(opened, [target.canonicalize().unwrap()]);

    let main = new_worktree(&workspace, Some("main"), cx);
    assert!(
        main.read_with(cx, |dialog, _| dialog.is_new_branch()),
        "main is checked out here, so a new branch starts from it"
    );
    main.update(cx, |dialog, cx| dialog.set_new_branch(false, cx));
    assert_eq!(
        main.read_with(cx, |dialog, cx| dialog.problem(cx)),
        Some("分支 main 已在其他工作树中签出".into()),
        "every branch is checked out somewhere"
    );
    remove(&target);
}

#[gpui::test]
fn removes_working_trees_after_asking_and_forgets_the_gone_ones(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let kept = beside(&fixture, "kept");
    let changed = beside(&fixture, "changed");
    let gone = beside(&fixture, "gone");
    for (branch, path) in [("kept", &kept), ("changed", &changed), ("gone", &gone)] {
        fixture.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            branch,
            path.to_str().unwrap(),
        ]);
    }
    std::fs::write(changed.join("notes.txt"), "edited\n").unwrap();
    std::fs::remove_dir_all(&gone).unwrap();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let worktrees = view(&workspace, cx);
    assert!(listed(&worktrees, cx).contains(&(gone.clone(), true)));

    click("button-worktree-prune", cx);
    settle(&workspace, cx);
    wait(cx, |cx| listed(&worktrees, cx).len() == 3);
    assert!(toast_titles(&workspace, cx).contains(&"已清理失效的工作树".to_owned()));

    let row_of = |path: &Path, cx: &mut VisualTestContext| {
        worktrees.read_with(cx, |view, _| {
            view.rows()
                .iter()
                .position(|row| {
                    matches!(row, WorktreeRow::Worktree { worktree, .. } if worktree.path == path)
                })
                .unwrap()
        })
    };
    let open_menu = |row: usize, cx: &mut VisualTestContext| {
        worktrees.update_in(cx, |view, window, cx| {
            view.open_menu(row, point(px(400.), px(200.)), window, cx)
        });
        worktrees
            .read_with(cx, |view, _| view.context_menu())
            .expect("the menu opens")
    };
    let pick = |menu: Entity<Menu>, label: &str, cx: &mut VisualTestContext| {
        menu.update_in(cx, |menu, window, cx| menu.pick(label, window, cx));
        cx.run_until_parked();
    };

    let row = row_of(&kept, cx);
    pick(open_menu(row, cx), "删除工作树...", cx);
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<ConfirmDialog>())
            .is_some()
    );
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert!(!kept.exists());

    let row = row_of(&changed, cx);
    pick(open_menu(row, cx), "删除工作树...", cx);
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert!(changed.exists(), "git keeps a working tree with changes");
    let refused = format!("无法删除工作树 {}", file_name(&changed));
    assert!(toast_titles(&workspace, cx).contains(&refused));
    click("toast-action-仍然删除", cx);
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert!(!changed.exists());
    wait(cx, |cx| listed(&worktrees, cx).len() == 1);
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

#[gpui::test]
fn locks_and_unlocks_a_working_tree(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let other = beside(&fixture, "other");
    fixture.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "other",
        other.to_str().unwrap(),
    ]);
    let (workspace, cx) = open_workspace(&fixture, cx);
    let worktrees = view(&workspace, cx);
    let locked = |cx: &mut VisualTestContext| {
        worktrees.read_with(cx, |view, _| {
            view.rows().iter().any(|row| {
                matches!(row, WorktreeRow::Worktree { worktree, .. } if worktree.locked.is_some())
            })
        })
    };
    let pick = |label: &str, cx: &mut VisualTestContext| {
        worktrees.update_in(cx, |view, window, cx| {
            view.open_menu(1, point(px(400.), px(200.)), window, cx)
        });
        let menu = worktrees
            .read_with(cx, |view, _| view.context_menu())
            .expect("the menu opens");
        menu.update_in(cx, |menu, window, cx| menu.pick(label, window, cx));
        cx.run_until_parked();
        settle(&workspace, cx);
    };
    pick("锁定", cx);
    wait(cx, locked);
    pick("解锁", cx);
    wait(cx, |cx| !locked(cx));
    remove(&other);
}
