mod support;

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use paralog::branches::dialogs::ConfirmDialog;
use paralog::history::RebaseAction;
use paralog::history::ResetMode;
use paralog::history::dialogs::{MessageDialog, ResetDialog};
use paralog::history::rebase_dialog::RebaseDialog;
use paralog::remote::push::PushDialog;
use paralog::settings::AfterPatch;
use paralog::workspace::{Tab, Workspace};
use support::{Fixture, Origin, click, open_workspace, settle, toast_titles, wait};
use ui::Menu;
use vcs::refs::Operation;

/// A history pushed up to its second commit, three local commits on `main` after it, and a
/// branch `other` with a commit `main` lacks.
fn project() -> (Fixture, Origin) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.git(&["switch", "-q", "-c", "other"]);
    fixture.commit(
        "src/helper.rs",
        "pub fn help() {}",
        "feat(other): add a helper",
    );
    fixture.git(&["switch", "-q", "main"]);
    fixture.commit(
        "src/config.rs",
        "pub struct Config;",
        "feat: parse the config",
    );
    fixture.commit("src/main.rs", "// exit", "fix: keep the exit code");
    fixture.commit("README.md", "flags", "docs: describe the flags");
    (fixture, origin)
}

fn subjects(fixture: &Fixture) -> Vec<String> {
    fixture
        .git(&["log", "--format=%s", "main"])
        .lines()
        .map(str::to_owned)
        .collect()
}

fn id_of(fixture: &Fixture, subject: &str) -> String {
    fixture.git(&[
        "log",
        "--all",
        "--format=%H",
        "--fixed-strings",
        "--grep",
        subject,
    ])
}

fn row_of(workspace: &Entity<Workspace>, subject: &str, cx: &mut VisualTestContext) -> usize {
    workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace
            .log()
            .read(cx)
            .snapshot()
            .expect("the log is read")
            .clone();
        (0..snapshot.len())
            .find(|row| snapshot.commit(*row).1.subject == subject)
            .unwrap_or_else(|| panic!("{subject} is in the log"))
    })
}

fn row_center(row: usize, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let selector: &'static str = Box::leak(format!("log-row-{row}").into_boxed_str());
    cx.debug_bounds(selector)
        .expect("the row is on screen")
        .center()
}

/// Clicks the commits titled `chosen`, the first plainly and the others with ⌘, then
/// right-clicks the last and returns the menu that opens.
fn open_menu(
    workspace: &Entity<Workspace>,
    chosen: &[&str],
    cx: &mut VisualTestContext,
) -> Entity<Menu> {
    let mut last = None;
    for (index, subject) in chosen.iter().enumerate() {
        let center = row_center(row_of(workspace, subject, cx), cx);
        let modifiers = if index == 0 {
            Modifiers::none()
        } else {
            Modifiers::command()
        };
        cx.simulate_click(center, modifiers);
        last = Some(center);
    }
    cx.simulate_mouse_down(
        last.expect("a commit is chosen"),
        MouseButton::Right,
        Modifiers::none(),
    );
    cx.run_until_parked();
    workspace
        .read_with(cx, |workspace, cx| workspace.log().read(cx).context_menu())
        .expect("the menu opens")
}

fn enabled(menu: &Entity<Menu>, cx: &mut VisualTestContext) -> Vec<String> {
    menu.read_with(cx, |menu, _| {
        menu.entries()
            .into_iter()
            .filter(|(_, enabled)| *enabled)
            .map(|(label, _)| label.to_string())
            .collect()
    })
}

fn pick(menu: &Entity<Menu>, label: &str, cx: &mut VisualTestContext) {
    menu.update_in(cx, |menu, window, cx| menu.pick(label, window, cx));
    cx.run_until_parked();
}

fn operation(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Operation> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).repos()[0].refs.operation
    })
}

fn modal<T: 'static>(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<T> {
    workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<T>())
        .expect("the dialog is open")
}

#[gpui::test]
fn the_menu_offers_what_the_chosen_commits_allow(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["docs: describe the flags"], cx);
    assert_eq!(
        enabled(&menu, cx),
        [
            "复制哈希",
            "创建补丁...",
            "签出修订",
            "与本地比较",
            "显示此修订时的仓库",
            "将当前分支重置到此处...",
            "还原提交",
            "撤销提交",
            "编辑提交消息...",
            "修正...",
            "压缩到...",
            "删除提交",
            "从这里开始交互式变基...",
            "推送到此处...",
            "新建分支...",
            "新建标记...",
            "转到父提交",
        ]
    );
    pick(&menu, "复制哈希", cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(fixture.git(&["rev-parse", "HEAD"]))
    );

    // A commit on the protected main of the remote keeps its history.
    let menu = open_menu(&workspace, &["feat: add the command line entry"], cx);
    let offered = enabled(&menu, cx);
    assert!(!offered.contains(&"撤销提交".to_owned()), "it is pushed");
    assert!(
        !offered.contains(&"推送到此处...".to_owned()),
        "it is pushed"
    );
    assert!(!offered.contains(&"拣选".to_owned()), "it is on the branch");
    for label in ["编辑提交消息...", "修正...", "压缩到...", "删除提交"] {
        assert!(!offered.contains(&label.to_owned()), "{label} is offered");
    }
    assert_eq!(
        menu.read_with(cx, |menu, _| menu.reason("编辑提交消息...")),
        Some("这个提交已经推送到受保护的分支 origin/main".into())
    );

    // Once main isn't protected, its pushed commits can be rewritten, with a warning.
    let root = workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).root().to_path_buf()
    });
    workspace.update(cx, |_, cx| {
        paralog::settings::update_project(cx, &root, |state| {
            state.protected_branches = Some(vec!["release/.*".into()])
        })
    });
    menu.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
    cx.run_until_parked();
    let menu = open_menu(&workspace, &["feat: add the command line entry"], cx);
    assert_eq!(
        menu.read_with(cx, |menu, _| menu.reason("编辑提交消息...")),
        None
    );
    assert!(
        enabled(&menu, cx).contains(&"编辑提交消息...".to_owned()),
        "{:?}",
        enabled(&menu, cx)
    );

    let menu = open_menu(&workspace, &["feat(other): add a helper"], cx);
    let offered = enabled(&menu, cx);
    assert!(offered.contains(&"拣选".to_owned()));
    for label in ["还原提交", "编辑提交消息...", "删除提交", "撤销提交"] {
        assert!(!offered.contains(&label.to_owned()), "{label} is offered");
    }

    let menu = open_menu(
        &workspace,
        &["feat: parse the config", "docs: describe the flags"],
        cx,
    );
    let offered = enabled(&menu, cx);
    assert!(offered.contains(&"压缩提交...".to_owned()));
    assert!(
        !offered.contains(&"编辑提交消息...".to_owned()),
        "it takes one commit"
    );
}

#[gpui::test]
fn arrows_go_to_the_parent_and_the_child(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let center = row_center(row_of(&workspace, "docs: describe the flags", cx), cx);
    cx.simulate_click(center, Modifiers::none());
    let chosen = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let log = workspace.log().read(cx);
            log.selected_in_order()
                .iter()
                .map(|key| key.id.to_string())
                .collect::<Vec<_>>()
        })
    };
    cx.simulate_keystrokes("left");
    assert_eq!(chosen(cx), [id_of(&fixture, "fix: keep the exit code")]);
    cx.simulate_keystrokes("right");
    assert_eq!(chosen(cx), [id_of(&fixture, "docs: describe the flags")]);
    cx.simulate_keystrokes("shift-cmd-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(id_of(&fixture, "docs: describe the flags"))
    );
}

#[gpui::test]
fn cherry_picks_and_reverts(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["feat(other): add a helper"], cx);
    pick(&menu, "拣选", cx);
    settle(&workspace, cx);
    assert_eq!(subjects(&fixture)[0], "feat(other): add a helper");
    assert!(fixture.path().join("src/helper.rs").exists());
    assert!(toast_titles(&workspace, cx).contains(&"已拣选 1 个提交".to_owned()));

    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).current_data(cx).is_some()
        })
    });
    let menu = open_menu(&workspace, &["feat(other): add a helper"], cx);
    pick(&menu, "还原提交", cx);
    settle(&workspace, cx);
    assert_eq!(
        subjects(&fixture)[0],
        "Revert \"feat(other): add a helper\""
    );
    assert!(!fixture.path().join("src/helper.rs").exists());
    assert!(toast_titles(&workspace, cx).contains(&"已还原 1 个提交".to_owned()));
}

#[gpui::test]
fn resets_the_branch_the_way_chosen(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let target = id_of(&fixture, "feat: parse the config");

    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "将当前分支重置到此处...", cx);
    let dialog = modal::<ResetDialog>(&workspace, cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.mode()),
        ResetMode::Mixed
    );
    dialog.update(cx, |dialog, cx| dialog.set_mode(ResetMode::Soft, cx));
    click("button-reset-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), target);
    assert_eq!(
        fixture.git(&["diff", "--cached", "--name-only"]),
        "README.md\nsrc/main.rs"
    );
    assert!(
        toast_titles(&workspace, cx)
            .iter()
            .any(|title| title.starts_with("已将 main 重置到"))
    );
}

#[gpui::test]
fn undoing_the_last_commit_brings_back_its_changes_and_message(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["docs: describe the flags"], cx);
    pick(&menu, "撤销提交", cx);
    settle(&workspace, cx);
    assert_eq!(subjects(&fixture)[0], "fix: keep the exit code");
    assert_eq!(
        fixture.git(&["diff", "--cached", "--name-only"]),
        "README.md"
    );
    let message = workspace.read_with(cx, |workspace, cx| {
        let panel = workspace.commit_panel().read(cx);
        panel.message().read(cx).text().to_string()
    });
    assert_eq!(message, "docs: describe the flags");
}

#[gpui::test]
fn rewords_the_last_commit_and_an_earlier_one(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);

    let menu = open_menu(&workspace, &["docs: describe the flags"], cx);
    pick(&menu, "编辑提交消息...", cx);
    let dialog = modal::<MessageDialog>(&workspace, cx);
    let input = dialog.read_with(cx, |dialog, _| dialog.input().clone());
    assert_eq!(
        input.read_with(cx, |input, _| input.text().to_string()),
        "docs: describe the flags"
    );
    input.update(cx, |input, cx| {
        input.set_text("docs: explain every flag", cx)
    });
    click("button-message-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B"]),
        "docs: explain every flag"
    );

    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).current_data(cx).is_some()
        })
    });
    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "编辑提交消息...", cx);
    let dialog = modal::<MessageDialog>(&workspace, cx);
    let input = dialog.read_with(cx, |dialog, _| dialog.input().clone());
    input.update(cx, |input, cx| {
        input.set_text("feat: read the config file\n\nwith defaults", cx)
    });
    click("button-message-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        subjects(&fixture),
        [
            "docs: explain every flag",
            "fix: keep the exit code",
            "feat: read the config file",
            "feat: add the command line entry",
            "chore: initialize the project",
        ]
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert!(toast_titles(&workspace, cx).contains(&"已修改提交消息".to_owned()));
    assert!(!fixture.path().join(".git/paralog-rebase").exists());
}

#[gpui::test]
fn squashes_commits_into_one_and_drops_a_commit(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);

    let menu = open_menu(
        &workspace,
        &["feat: parse the config", "docs: describe the flags"],
        cx,
    );
    pick(&menu, "压缩提交...", cx);
    let dialog = modal::<MessageDialog>(&workspace, cx);
    let input = dialog.read_with(cx, |dialog, _| dialog.input().clone());
    assert_eq!(
        input.read_with(cx, |input, _| input.text().to_string()),
        "feat: parse the config\n\ndocs: describe the flags"
    );
    click("button-message-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        subjects(&fixture),
        [
            "fix: keep the exit code",
            "feat: parse the config",
            "feat: add the command line entry",
            "chore: initialize the project",
        ]
    );
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B", "HEAD~1"]),
        "feat: parse the config\n\ndocs: describe the flags"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert!(toast_titles(&workspace, cx).contains(&"已将 2 个提交压缩成一个".to_owned()));

    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).current_data(cx).is_some()
        })
    });
    let menu = open_menu(&workspace, &["fix: keep the exit code"], cx);
    pick(&menu, "删除提交", cx);
    let question = modal::<ConfirmDialog>(&workspace, cx);
    assert_eq!(
        question.read_with(cx, |dialog, _| (
            dialog.title().to_string(),
            dialog.detail().to_string()
        )),
        (
            "确定从 main 分支删除 1 个提交？".to_owned(),
            "fix: keep the exit code".to_owned()
        )
    );
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert_eq!(subjects(&fixture)[0], "feat: parse the config");
    let main = std::fs::read_to_string(fixture.path().join("src/main.rs")).unwrap();
    assert!(!main.contains("// exit"));
    assert!(toast_titles(&workspace, cx).contains(&"已删除 1 个提交".to_owned()));
}

#[gpui::test]
fn dropped_commits_come_back_and_the_question_can_stop(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let before = fixture.git(&["rev-parse", "HEAD"]);

    let menu = open_menu(
        &workspace,
        &["feat: parse the config", "fix: keep the exit code"],
        cx,
    );
    pick(&menu, "删除提交", cx);
    let question = modal::<ConfirmDialog>(&workspace, cx);
    assert_eq!(
        question.read_with(cx, |dialog, _| dialog.detail().to_string()),
        "feat: parse the config\nfix: keep the exit code"
    );
    click("checkbox-confirm-dont-ask", cx);
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert!(!cx.update(|_, cx| paralog::settings::get(cx).confirm.drop_commits));
    assert_eq!(
        subjects(&fixture)[..2],
        [
            "docs: describe the flags",
            "feat: add the command line entry"
        ]
    );
    let shown = workspace.read_with(cx, |workspace, cx| workspace.toasts().read(cx).shown());
    let (_, title, detail) = shown.last().expect("the drop says so").clone();
    assert_eq!(title.as_ref(), "已删除 2 个提交");
    assert_eq!(
        detail.as_deref(),
        Some("feat: parse the config\nfix: keep the exit code")
    );

    click("toast-action-撤销", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), before);
    assert!(toast_titles(&workspace, cx).contains(&"已恢复删除的提交".to_owned()));

    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).current_data(cx).is_some()
        })
    });
    let menu = open_menu(&workspace, &["docs: describe the flags"], cx);
    pick(&menu, "删除提交", cx);
    assert!(
        workspace.read_with(cx, |workspace, _| !workspace.has_modal()),
        "dropping no longer asks"
    );
    settle(&workspace, cx);
    assert_eq!(subjects(&fixture)[0], "fix: keep the exit code");
}

#[gpui::test]
fn an_interactive_rebase_reorders_fixes_up_and_rewords(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);

    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "从这里开始交互式变基...", cx);
    let dialog = modal::<RebaseDialog>(&workspace, cx);
    let order = |cx: &mut VisualTestContext| {
        dialog.read_with(cx, |dialog, _| {
            dialog
                .entries()
                .iter()
                .map(|entry| (entry.subject.to_string(), entry.action))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        order(cx),
        [
            ("docs: describe the flags".to_owned(), RebaseAction::Pick),
            ("fix: keep the exit code".to_owned(), RebaseAction::Pick),
            ("feat: parse the config".to_owned(), RebaseAction::Pick),
        ]
    );
    dialog.update(cx, |dialog, cx| dialog.move_selected(1, cx));
    click("rebase-row-0", cx);
    dialog.update(cx, |dialog, cx| dialog.set_action(RebaseAction::Fixup, cx));
    click("rebase-row-2", cx);
    dialog.update(cx, |dialog, cx| {
        dialog.set_action(RebaseAction::Reword, cx);
        dialog.set_message("feat: load the config", cx);
    });
    assert_eq!(
        order(cx),
        [
            ("fix: keep the exit code".to_owned(), RebaseAction::Fixup),
            ("docs: describe the flags".to_owned(), RebaseAction::Pick),
            ("feat: parse the config".to_owned(), RebaseAction::Reword),
        ]
    );
    click("button-rebase-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        subjects(&fixture),
        [
            "docs: describe the flags",
            "feat: load the config",
            "feat: add the command line entry",
            "chore: initialize the project",
        ]
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert!(toast_titles(&workspace, cx).contains(&"已完成 main 的变基".to_owned()));
}

#[gpui::test]
fn squashing_in_the_rebase_combines_the_messages(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "从这里开始交互式变基...", cx);
    let dialog = modal::<RebaseDialog>(&workspace, cx);
    click("rebase-row-1", cx);
    dialog.update(cx, |dialog, cx| dialog.set_action(RebaseAction::Squash, cx));
    let shown = dialog.read_with(cx, |dialog, cx| {
        dialog.message_input().read(cx).text().to_string()
    });
    assert_eq!(shown, "feat: parse the config\n\nfix: keep the exit code");
    click("button-rebase-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B", "HEAD~1"]),
        "feat: parse the config\n\nfix: keep the exit code"
    );
    assert_eq!(subjects(&fixture).len(), 4);
}

#[gpui::test]
fn an_edit_step_pauses_until_continued_from_the_branch_popup(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);

    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "从这里开始交互式变基...", cx);
    let dialog = modal::<RebaseDialog>(&workspace, cx);
    click("rebase-row-1", cx);
    dialog.update(cx, |dialog, cx| dialog.set_action(RebaseAction::Edit, cx));
    click("button-rebase-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(operation(&workspace, cx), Some(Operation::Rebase));
    assert!(toast_titles(&workspace, cx).contains(&"变基已暂停".to_owned()));
    assert!(cx.debug_bounds("operation-badge").is_some());
    let rebasing = workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).repos()[0]
            .refs
            .rebasing
            .clone()
    });
    assert_eq!(rebasing.as_deref(), Some("main"));

    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let labels = popup.read_with(cx, |popup, _| popup.row_labels());
    assert_eq!(&labels[..3], ["继续变基", "跳过提交", "中止变基"]);
    popup.update_in(cx, |popup, window, cx| popup.pick("继续变基", window, cx));
    settle(&workspace, cx);
    assert_eq!(operation(&workspace, cx), None);
    assert!(toast_titles(&workspace, cx).contains(&"已完成变基".to_owned()));
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert_eq!(subjects(&fixture)[0], "docs: describe the flags");
}

#[gpui::test]
fn a_cherry_pick_that_clashes_can_be_aborted(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    fixture.git(&["switch", "-q", "-c", "clash", "HEAD~1"]);
    fixture.commit("README.md", "other words", "docs: describe it differently");
    fixture.git(&["switch", "-q", "main"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["docs: describe it differently"], cx);
    pick(&menu, "拣选", cx);
    settle(&workspace, cx);
    assert_eq!(operation(&workspace, cx), Some(Operation::CherryPick));
    assert!(toast_titles(&workspace, cx).contains(&"拣选时有冲突".to_owned()));

    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let labels = popup.read_with(cx, |popup, _| popup.row_labels());
    assert_eq!(
        &labels[..4],
        ["解决冲突...", "继续拣选", "跳过提交", "中止拣选"]
    );
    popup.update_in(cx, |popup, window, cx| popup.pick("中止拣选", window, cx));
    settle(&workspace, cx);
    assert_eq!(operation(&workspace, cx), None);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
    assert!(toast_titles(&workspace, cx).contains(&"已中止拣选".to_owned()));
}

#[gpui::test]
fn picking_a_published_commit_notes_where_it_came_from(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    let local = fixture.commit("src/main.rs", "// local", "fix: keep it local");
    let published = id_of(&fixture, "feat: add the command line entry");
    fixture.git(&["switch", "-q", "-c", "side", "HEAD~2"]);
    let (workspace, cx) = open_workspace(&fixture, cx);
    cx.update(|_, cx| {
        paralog::settings::update(cx, |settings| settings.commit.cherry_pick_suffix = true)
    });

    let menu = open_menu(&workspace, &["feat: add the command line entry"], cx);
    pick(&menu, "拣选", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B"]),
        format!("feat: add the command line entry\n\n(cherry picked from commit {published})")
    );

    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).current_data(cx).is_some()
        })
    });
    let menu = open_menu(&workspace, &["fix: keep it local"], cx);
    pick(&menu, "拣选", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B"]),
        "fix: keep it local",
        "a commit no protected branch has stays as it was"
    );
    assert_ne!(fixture.git(&["rev-parse", "HEAD"]), local);
}

#[gpui::test]
fn creates_a_patch_where_the_user_saves_it(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let folder = tempfile::tempdir().unwrap();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["docs: describe the flags"], cx);
    pick(&menu, "创建补丁...", cx);
    assert!(cx.did_prompt_for_new_path());
    let path = folder.path().join("flags.patch");
    let chosen = path.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    settle(&workspace, cx);
    let patch = std::fs::read_to_string(&path).unwrap();
    assert!(
        patch.contains("Subject: [PATCH] docs: describe the flags"),
        "{patch}"
    );
    assert!(toast_titles(&workspace, cx).contains(&"已创建补丁 flags.patch".to_owned()));

    // Asked whether to show it, the user stops being asked and leaves it.
    let question = modal::<ConfirmDialog>(&workspace, cx);
    assert_eq!(
        question.read_with(cx, |dialog, _| dialog.detail().to_string()),
        path.display().to_string()
    );
    click("checkbox-confirm-dont-ask", cx);
    click("button-confirm-cancel", cx);
    assert_eq!(
        cx.update(|_, cx| paralog::settings::get(cx).confirm.after_patch),
        AfterPatch::Nothing
    );

    let menu = open_menu(&workspace, &["fix: keep the exit code"], cx);
    pick(&menu, "创建补丁...", cx);
    let second = folder.path().join("exit.patch");
    let chosen = second.clone();
    cx.simulate_new_path_selection(move |_| Some(chosen));
    settle(&workspace, cx);
    assert!(second.exists());
    assert!(workspace.read_with(cx, |workspace, _| !workspace.has_modal()));
}

#[gpui::test]
fn pushes_up_to_the_chosen_commit(cx: &mut TestAppContext) {
    let (fixture, origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "推送到此处...", cx);
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, _| {
            workspace.modal_view::<PushDialog>().is_some()
        })
    });
    let dialog = modal::<PushDialog>(&workspace, cx);
    let commits = dialog.read_with(cx, |dialog, _| dialog.plans()[0].commits.len());
    assert_eq!(commits, 1);
    click("button-push-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        origin.resolve("refs/heads/main"),
        Some(id_of(&fixture, "feat: parse the config"))
    );
}

#[gpui::test]
fn fixup_and_squash_prepare_the_commit_message(cx: &mut TestAppContext) {
    let (fixture, _origin) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let message = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let panel = workspace.commit_panel().read(cx);
            panel.message().read(cx).text().to_string()
        })
    };

    let menu = open_menu(&workspace, &["feat: parse the config"], cx);
    pick(&menu, "修正...", cx);
    assert_eq!(message(cx), "fixup! feat: parse the config");
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Changes,
        "the message shows where it is committed from"
    );
    click("button-tab-log", cx);
    let menu = open_menu(&workspace, &["fix: keep the exit code"], cx);
    pick(&menu, "压缩到...", cx);
    assert_eq!(message(cx), "squash! fix: keep the exit code");
}
