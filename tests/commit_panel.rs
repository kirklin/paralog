mod support;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use paralog::workspace::Workspace;
use support::{Fixture, GO_SERVICE_PATH, open_workspace, settle, wait};

fn row_labels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).row_labels()
    })
}

fn row_of(workspace: &Entity<Workspace>, label: &str, cx: &mut VisualTestContext) -> usize {
    row_labels(workspace, cx)
        .iter()
        .position(|(_, row)| row == label)
        .unwrap_or_else(|| panic!("no row is labeled {label}"))
}

fn click(selector: String, cx: &mut VisualTestContext) {
    cx.run_until_parked();
    let bounds = cx
        .debug_bounds(Box::leak(selector.clone().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn type_message(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let message = workspace.commit_panel().read(cx).message().clone();
        message.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    });
}

fn toast_titles(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .toasts()
            .read(cx)
            .titles()
            .into_iter()
            .map(|title| title.to_string())
            .collect()
    })
}

#[gpui::test]
fn lists_the_changes_as_a_tree_with_untracked_files_folded(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let labels: Vec<(usize, String)> = row_labels(&workspace, cx);
    let expected: Vec<(usize, String)> = [
        (0, "更改"),
        (1, "services/testenv"),
        (2, "goservice.go"),
        (1, "src"),
        (2, "billing"),
        (3, "payments.rs"),
        (2, "wechat"),
        (3, "notify.rs"),
        (2, "main.rs"),
        (1, "README.md"),
        (0, "未纳入版本管理的文件"),
    ]
    .into_iter()
    .map(|(depth, label)| (depth, label.to_owned()))
    .collect();
    assert_eq!(labels, expected);

    click(
        format!(
            "change-chevron-{}",
            row_of(&workspace, "未纳入版本管理的文件", cx)
        ),
        cx,
    );
    let labels = row_labels(&workspace, cx);
    assert_eq!(
        labels[labels.len() - 3..]
            .iter()
            .map(|(_, label)| label.as_str())
            .collect::<Vec<_>>(),
        ["docs", "notes.md", "scratch.txt"]
    );
}

#[gpui::test]
fn commits_the_checked_files_and_only_the_checked_hunks(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);

    click(
        format!("change-check-{}", row_of(&workspace, "main.rs", cx)),
        cx,
    );

    let row = row_of(&workspace, "goservice.go", cx);
    click(format!("change-row-{row}"), cx);
    cx.simulate_keystrokes("enter");
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_diff()
                .is_some_and(|diff| diff.read(cx).text_diff().is_some())
        })
    });
    let diff = workspace.read_with(cx, |workspace, _| workspace.active_diff().unwrap().clone());
    assert_eq!(
        diff.read_with(cx, |diff, cx| diff.included_hunks(cx)),
        Some(vec![true, true])
    );
    diff.update(cx, |diff, cx| diff.toggle_hunk(1, cx));
    cx.run_until_parked();
    assert_eq!(
        diff.read_with(cx, |diff, cx| diff.included_hunks(cx)),
        Some(vec![true, false])
    );

    type_message(&workspace, "fix(wechat): verify the callback signature", cx);
    click("button-commit".to_owned(), cx);
    settle(&workspace, cx);

    assert_eq!(
        fixture.git(&["show", "--name-status", "--format=%s", "HEAD"]),
        "fix(wechat): verify the callback signature\n\nD\tREADME.md\nM\tservices/testenv/goservice.go\nR100\tsrc/payments.rs\tsrc/billing/payments.rs\nA\tsrc/wechat/notify.rs"
    );
    let committed = fixture.git(&["show", &format!("HEAD:{GO_SERVICE_PATH}")]);
    assert!(committed.contains("against fake dependencies and records its calls."));
    assert!(committed.contains("t.Fatalf(\"port %s: %v\", port, err)"));
    assert_eq!(
        std::fs::read_to_string(fixture.path().join(GO_SERVICE_PATH)).unwrap(),
        support::partly_edited_go_service()
    );
    assert_eq!(
        fixture.git(&["status", "--porcelain"]),
        " M services/testenv/goservice.go\n M src/main.rs\n?? docs/\n?? scratch.txt"
    );
    assert_eq!(toast_titles(&workspace, cx), ["已提交 4 个文件"]);
    workspace.read_with(cx, |workspace, cx| {
        let panel = workspace.commit_panel().read(cx);
        assert!(panel.message().read(cx).text().is_empty());
        assert_eq!(
            panel.history(),
            ["fix(wechat): verify the callback signature"]
        );
    });
    // The open comparison follows the new HEAD, and what was left out stays out of the next
    // commit.
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| {
            diff.text_diff().is_some_and(|text| text.hunks.len() == 1)
        })
    });
    assert_eq!(
        diff.read_with(cx, |diff, cx| diff.included_hunks(cx)),
        Some(vec![false])
    );
}

#[gpui::test]
fn explains_what_is_missing_before_committing(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let head = fixture.git(&["rev-parse", "HEAD"]);

    click("button-commit".to_owned(), cx);
    let error = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .commit_panel()
                .read(cx)
                .error()
                .map(|error| error.to_string())
        })
    };
    assert_eq!(error(cx).as_deref(), Some("请输入提交消息"));

    click(
        format!("change-check-{}", row_of(&workspace, "更改", cx)),
        cx,
    );
    type_message(&workspace, "chore: nothing yet", cx);
    click("button-commit".to_owned(), cx);
    assert_eq!(error(cx).as_deref(), Some("请选择要提交的更改"));
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[gpui::test]
fn amending_starts_from_the_last_message(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let parent = fixture.git(&["rev-parse", "HEAD~1"]);
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);

    click(
        format!("change-check-{}", row_of(&workspace, "更改", cx)),
        cx,
    );
    click("amend-checkbox".to_owned(), cx);
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            !workspace
                .commit_panel()
                .read(cx)
                .message()
                .read(cx)
                .text()
                .is_empty()
        })
    });
    let filled = workspace.read_with(cx, |workspace, cx| {
        workspace
            .commit_panel()
            .read(cx)
            .message()
            .read(cx)
            .text()
            .to_string()
    });
    assert_eq!(
        filled,
        "fix(trim): drop the blank line left by the readme cleanup"
    );

    type_message(
        &workspace,
        "fix(trim): drop the blank line the cleanup left",
        cx,
    );
    click("button-commit".to_owned(), cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "fix(trim): drop the blank line the cleanup left"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD~1"]), parent);
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert_eq!(toast_titles(&workspace, cx), ["已修正上次提交"]);
    assert!(!workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).is_amending()
    }));
}

#[gpui::test]
fn untracked_files_go_in_once_checked(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click(
        format!("change-check-{}", row_of(&workspace, "更改", cx)),
        cx,
    );
    click(
        format!(
            "change-check-{}",
            row_of(&workspace, "未纳入版本管理的文件", cx)
        ),
        cx,
    );
    type_message(&workspace, "docs: keep the notes", cx);
    click("button-commit".to_owned(), cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["show", "--name-status", "--format=", "HEAD"]),
        "A\tdocs/notes.md\nA\tscratch.txt"
    );
    let labels = row_labels(&workspace, cx);
    assert!(
        !labels
            .iter()
            .any(|(_, label)| label == "未纳入版本管理的文件")
    );
}

#[gpui::test]
fn rolls_back_after_confirming(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);

    click(
        format!("change-row-{}", row_of(&workspace, "main.rs", cx)),
        cx,
    );
    cx.simulate_keystrokes("alt-cmd-z");
    assert!(workspace.read_with(cx, |workspace, _| workspace.has_modal()));
    click("button-rollback-confirm".to_owned(), cx);
    settle(&workspace, cx);

    assert!(!workspace.read_with(cx, |workspace, _| workspace.has_modal()));
    assert_eq!(fixture.git(&["status", "--porcelain", "src/main.rs"]), "");
    assert!(
        !row_labels(&workspace, cx)
            .iter()
            .any(|(_, label)| label == "main.rs")
    );
    assert_eq!(toast_titles(&workspace, cx), ["已回滚 1 个文件"]);
}

#[gpui::test]
fn the_arrow_of_a_hunk_rolls_back_just_that_hunk(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_workspace(&fixture, cx);

    let row = row_of(&workspace, "goservice.go", cx);
    click(format!("change-row-{row}"), cx);
    cx.simulate_keystrokes("cmd-d");
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_diff()
                .is_some_and(|diff| diff.read(cx).text_diff().is_some())
        })
    });
    let diff = workspace.read_with(cx, |workspace, _| workspace.active_diff().unwrap().clone());
    diff.update(cx, |diff, cx| diff.revert_hunk(0, cx));
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| {
            diff.text_diff().is_some_and(|text| text.hunks.len() == 1)
        })
    });
    let content = std::fs::read_to_string(fixture.path().join(GO_SERVICE_PATH)).unwrap();
    assert!(content.contains("// GoService runs the service against fake dependencies.\n"));
    assert!(content.contains("t.Fatalf(\"parse port %q: %v\", port, err)"));
}
