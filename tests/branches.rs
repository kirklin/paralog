mod support;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::branches::dialogs::{
    BlockedDialog, ConfirmDialog, NewBranchDialog, NewTagDialog, RenameDialog,
};
use paralog::branches::{BranchCommand, Mode, RefTarget};
use paralog::log::model::RefKind;
use paralog::workspace::Workspace;
use support::{Fixture, click, open_workspace, settle, toast_titles, wait};

fn run(workspace: &Entity<Workspace>, command: BranchCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_branch_command(command, window, cx)
    });
    cx.run_until_parked();
}

fn local(name: &str) -> RefTarget {
    RefTarget::new(RefKind::Local, name, vec![0])
}

fn current_branch(fixture: &Fixture) -> String {
    fixture.git(&["branch", "--show-current"])
}

fn type_into(input: &Entity<ui::TextInput>, text: &str, cx: &mut VisualTestContext) {
    input.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    cx.run_until_parked();
}

fn problem_text(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("dialog-problem").is_some()
}

fn diverged() -> Fixture {
    Fixture::diverged()
}

#[gpui::test]
fn the_new_branch_dialog_checks_names_and_checks_the_branch_out(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        BranchCommand::NewBranch {
            repos: vec![0],
            start: None,
        },
        cx,
    );
    let dialog = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<NewBranchDialog>())
        .expect("the dialog is open");
    let name = dialog.read_with(cx, |dialog, _| dialog.name().clone());

    type_into(&name, "bad name", cx);
    assert!(problem_text(cx));
    type_into(&name, "feat/login", cx);
    assert!(problem_text(cx), "an existing branch can't be made again");
    type_into(&name, "feat/search-v2", cx);
    assert!(!problem_text(cx));
    click("button-new-branch-create", cx);
    settle(&workspace, cx);

    assert_eq!(current_branch(&fixture), "feat/search-v2");
    assert_eq!(
        toast_titles(&workspace, cx),
        ["已新建并签出分支 feat/search-v2"]
    );
    assert!(!workspace.read_with(cx, |workspace, _| workspace.has_modal()));
}

#[gpui::test]
fn local_changes_in_the_way_can_be_carried_over_by_a_smart_checkout(cx: &mut TestAppContext) {
    let fixture = diverged();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        BranchCommand::Checkout {
            target: local("other"),
            mode: Mode::Plain,
        },
        cx,
    );
    settle(&workspace, cx);
    assert_eq!(current_branch(&fixture), "main");
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<BlockedDialog>())
            .is_some(),
        "the checkout stops and asks"
    );

    click("button-blocked-smart", cx);
    settle(&workspace, cx);
    assert_eq!(current_branch(&fixture), "other");
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("list.txt")).unwrap(),
        "one\n2\n3\n4\n5\n6\n7\n8\n9\nten\n"
    );
    assert_eq!(fixture.git(&["stash", "list"]), "");
    assert_eq!(toast_titles(&workspace, cx), ["已签出 other"]);
}

#[gpui::test]
fn a_forced_checkout_drops_the_local_changes(cx: &mut TestAppContext) {
    let fixture = diverged();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        BranchCommand::Checkout {
            target: local("other"),
            mode: Mode::Plain,
        },
        cx,
    );
    settle(&workspace, cx);
    click("button-blocked-force", cx);
    settle(&workspace, cx);
    assert_eq!(current_branch(&fixture), "other");
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
}

#[gpui::test]
fn deleted_branches_come_back_from_the_notice(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let tip = fixture.git(&["rev-parse", "feat/login"]);
    run(&workspace, BranchCommand::Delete(local("feat/login")), cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["branch", "--list", "feat/login"]), "");
    assert_eq!(toast_titles(&workspace, cx), ["已删除分支 feat/login"]);

    click("toast-action-恢复", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "feat/login"]), tip);
    assert!(toast_titles(&workspace, cx).contains(&"已恢复 feat/login".to_owned()));
}

#[gpui::test]
fn unmerged_branches_need_a_forced_delete(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(&workspace, BranchCommand::Delete(local("feat/wechat")), cx);
    settle(&workspace, cx);
    assert_eq!(
        toast_titles(&workspace, cx),
        ["分支 feat/wechat 还没有完全合并"]
    );
    assert_ne!(fixture.git(&["branch", "--list", "feat/wechat"]), "");

    click("toast-action-强制删除", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["branch", "--list", "feat/wechat"]), "");
}

#[gpui::test]
fn renames_branches(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(&workspace, BranchCommand::Rename(local("feat/login")), cx);
    let dialog = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<RenameDialog>())
        .expect("the dialog is open");
    let name = dialog.read_with(cx, |dialog, _| dialog.name().clone());
    assert_eq!(
        name.read_with(cx, |input, _| input.text().to_string()),
        "feat/login"
    );
    type_into(&name, "feat/sign-in", cx);
    cx.simulate_keystrokes("enter");
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["branch", "--list", "feat/login"]), "");
    assert_ne!(fixture.git(&["branch", "--list", "feat/sign-in"]), "");
    assert_eq!(
        toast_titles(&workspace, cx),
        ["已将分支 feat/login 重命名为 feat/sign-in"]
    );
}

#[gpui::test]
fn merges_into_the_current_branch(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        BranchCommand::Merge {
            target: local("feat/wechat"),
            mode: Mode::Plain,
        },
        cx,
    );
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["rev-parse", "HEAD^2"]),
        fixture.git(&["rev-parse", "feat/wechat"])
    );
    assert_eq!(
        toast_titles(&workspace, cx),
        ["已将 feat/wechat 合并到 main"]
    );

    run(
        &workspace,
        BranchCommand::Merge {
            target: local("feat/login"),
            mode: Mode::Plain,
        },
        cx,
    );
    settle(&workspace, cx);
    assert!(toast_titles(&workspace, cx).contains(&"已是最新".to_owned()));
}

#[gpui::test]
fn tags_are_made_with_a_message_and_restored_after_deleting(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        BranchCommand::NewTag {
            repos: vec![0],
            target: None,
        },
        cx,
    );
    let dialog = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<NewTagDialog>())
        .expect("the dialog is open");
    let (name, message) = dialog.read_with(cx, |dialog, _| {
        (dialog.name().clone(), dialog.message().clone())
    });
    type_into(&name, "v0.2.0", cx);
    assert!(problem_text(cx), "the tag exists already");
    type_into(&name, "v0.3.0", cx);
    type_into(&message, "third release", cx);
    click("button-new-tag-create", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["cat-file", "-t", "v0.3.0"]), "tag");
    let object = fixture.git(&["rev-parse", "refs/tags/v0.3.0"]);

    run(
        &workspace,
        BranchCommand::Delete(RefTarget::new(RefKind::Tag, "v0.3.0", vec![0])),
        cx,
    );
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["tag", "--list", "v0.3.0"]), "");
    click("toast-action-恢复", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "refs/tags/v0.3.0"]), object);
}

#[gpui::test]
fn the_branch_popup_filters_and_runs_what_is_picked(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.git(&["switch", "-q", "feat/login"]);
    fixture.git(&["switch", "-q", "main"]);
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let labels = popup.read_with(cx, |popup, _| popup.row_labels());
    // Making the fixture visited feat/wechat too, before this test visited feat/login.
    assert_eq!(
        &labels[..13],
        [
            "新建分支...",
            "签出标记或修订...",
            "新建标记...",
            "提取",
            "拉取...",
            "管理远程仓库...",
            "最近",
            "feat/login",
            "feat/wechat",
            "本地",
            "main",
            "feat/login",
            "feat/wechat",
        ]
    );
    assert!(labels.contains(&"远程".to_owned()));

    cx.simulate_input("wech");
    let labels = popup.read_with(cx, |popup, _| popup.row_labels());
    assert_eq!(labels, ["最近", "feat/wechat", "本地", "feat/wechat"]);
    assert_eq!(
        popup.read_with(cx, |popup, _| popup.highlighted_label()),
        Some("feat/wechat".to_owned())
    );
    cx.simulate_keystrokes("enter");
    assert!(popup.read_with(cx, |popup, _| popup.has_submenu()));
    cx.simulate_keystrokes("enter");
    settle(&workspace, cx);
    assert_eq!(current_branch(&fixture), "feat/wechat");
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.branch_popup())
            .is_none()
    );
}

#[gpui::test]
fn rebasing_commits_a_protected_branch_has_asks_first(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    fixture.git(&["switch", "-q", "-c", "other", "HEAD~1"]);
    fixture.commit(
        "src/helper.rs",
        "pub fn help() {}",
        "feat(other): add a helper",
    );
    fixture.git(&["switch", "-q", "main"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let (workspace, cx) = open_workspace(&fixture, cx);

    let rebase = |cx: &mut VisualTestContext| {
        run(
            &workspace,
            BranchCommand::Rebase {
                target: local("other"),
                mode: Mode::Plain,
            },
            cx,
        )
    };
    rebase(cx);
    let question = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<ConfirmDialog>())
        .expect("rebasing pushed commits asks first");
    assert_eq!(
        question.read_with(cx, |dialog, _| dialog.title().to_string()),
        "变基已发布的提交"
    );
    click("button-confirm-cancel", cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);

    rebase(cx);
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["rev-parse", "HEAD~1"]),
        fixture.git(&["rev-parse", "other"]),
        "main goes on from other"
    );
}

#[gpui::test]
fn protected_remote_branches_are_not_deleted_from_the_popup(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let delete_entry = |name: &str, cx: &mut VisualTestContext| {
        popup.update_in(cx, |popup, window, cx| popup.pick(name, window, cx));
        cx.run_until_parked();
        let menu = popup
            .read_with(cx, |popup, _| popup.submenu().cloned())
            .expect("the branch's menu is open");
        menu.read_with(cx, |menu, _| {
            let enabled = menu
                .entries()
                .into_iter()
                .find(|(label, _)| label.as_ref() == "删除")
                .expect("the menu deletes")
                .1;
            (
                enabled,
                menu.reason("删除").map(|reason| reason.to_string()),
            )
        })
    };
    assert_eq!(
        delete_entry("origin/main", cx),
        (
            false,
            Some("origin/main 是受保护的分支，不能在这里删除".to_owned())
        )
    );
    assert_eq!(delete_entry("origin/feat/login", cx), (true, None));
}

#[gpui::test]
fn compares_the_commits_branches_do_not_share(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(&workspace, BranchCommand::Compare(local("feat/wechat")), cx);
    let compare = workspace
        .read_with(cx, |workspace, _| workspace.active_compare().cloned())
        .expect("the comparison opens in a tab");
    let sections = compare.read_with(cx, |view, _| view.section_subjects());
    assert_eq!(
        sections,
        [
            vec![
                "fix(wechat): 签名校验失败时返回明确的错误".to_owned(),
                "feat(wechat): 接入微信支付回调".to_owned(),
            ],
            vec![
                "fix(trim): drop the blank line left by the readme cleanup".to_owned(),
                "feat(trim): redesign as a friendly feature picker".to_owned(),
                "refactor(ai-elements): migrate to the shared elements".to_owned(),
            ],
        ]
    );
    wait(cx, |cx| {
        compare.read_with(cx, |view, cx| {
            view.details().read(cx).info().is_some_and(|info| {
                info.details.subject() == "fix(wechat): 签名校验失败时返回明确的错误"
            })
        })
    });
}

#[gpui::test]
fn compares_a_branch_with_the_working_tree_file_by_file(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.write("scripts/trim.ts", "edited in the working tree\n");
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        BranchCommand::DiffWithWorktree(local("feat/wechat")),
        cx,
    );
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_diff()
                .is_some_and(|diff| diff.read(cx).text_diff().is_some())
        })
    });
    let paths = workspace.read_with(cx, |workspace, cx| {
        let diff = workspace.active_diff().unwrap().read(cx);
        (
            diff.request().unwrap().path.clone(),
            diff.request().unwrap().old_label.to_string(),
        )
    });
    assert_eq!(
        paths,
        ("scripts/trim.ts".to_owned(), "feat/wechat".to_owned())
    );
}
