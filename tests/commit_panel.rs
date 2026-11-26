mod support;

use std::time::Duration;

use gpui::{
    Entity, Focusable as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
};
use paralog::diff::DiffView;
use paralog::diff::paint::Target;
use paralog::workspace::{Tab, Workspace};
use support::{Fixture, GO_SERVICE_PATH, click, open_changes, settle, toast_titles, wait};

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

fn type_message(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let message = workspace.commit_panel().read(cx).message().clone();
        message.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    });
}

/// The comparison beside the list.
fn preview(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<DiffView> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).preview().clone()
    })
}

/// The file the comparison beside the list shows, once it is read.
fn previewed(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    let diff = preview(workspace, cx);
    wait(cx, |cx| diff.read_with(cx, |diff, _| !diff.is_loading()));
    diff.read_with(cx, |diff, _| {
        diff.request().map(|request| request.path.clone())
    })
}

/// The label of the row the cursor is on.
fn cursor_label(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    let row = workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).cursor_row()
    })?;
    Some(row_labels(workspace, cx)[row].1.clone())
}

#[gpui::test]
fn the_chosen_file_shows_beside_the_list(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_changes(&fixture, cx);
    assert_eq!(previewed(&workspace, cx), None, "nothing is chosen yet");

    click(
        format!("change-row-{}", row_of(&workspace, "goservice.go", cx)),
        cx,
    );
    assert_eq!(previewed(&workspace, cx).as_deref(), Some(GO_SERVICE_PATH));

    // The keyboard moves the choice, and the comparison with it.
    click(
        format!("change-row-{}", row_of(&workspace, "main.rs", cx)),
        cx,
    );
    assert_eq!(previewed(&workspace, cx).as_deref(), Some("src/main.rs"));
    cx.simulate_keystrokes("down");
    assert_eq!(cursor_label(&workspace, cx).as_deref(), Some("README.md"));
    assert_eq!(previewed(&workspace, cx).as_deref(), Some("README.md"));

    // Stepping to another file in the comparison chooses it in the list.
    let comparable: Vec<String> = workspace.read_with(cx, |workspace, cx| {
        workspace
            .commit_panel()
            .read(cx)
            .entries()
            .iter()
            .map(|entry| entry.key.path.clone())
            .collect()
    });
    let readme = comparable
        .iter()
        .position(|path| path == "README.md")
        .expect("the deleted README is listed");
    let after = comparable[readme + 1].clone();
    assert_eq!(after, GO_SERVICE_PATH);
    let name = "goservice.go";
    click(
        format!(
            "change-chevron-{}",
            row_of(&workspace, "services/testenv", cx)
        ),
        cx,
    );
    assert!(
        row_labels(&workspace, cx)
            .iter()
            .all(|(_, label)| label != name)
    );
    click("button-next-file", cx);
    assert_eq!(previewed(&workspace, cx).as_deref(), Some(after.as_str()));
    assert_eq!(
        cursor_label(&workspace, cx).as_deref(),
        Some(name),
        "the closed folder opens to the file"
    );

    // Return opens the file in a tab of its own.
    click(format!("change-row-{}", row_of(&workspace, name, cx)), cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.active_tab(), Tab::Page(0));
        let shown = workspace.active_diff().expect("a comparison opens");
        assert_eq!(
            shown
                .read(cx)
                .request()
                .map(|request| request.path.as_str()),
            Some(after.as_str())
        );
    });

    // Without the comparison beside it, the list only chooses.
    click("button-tab-changes", cx);
    click("button-changes-preview", cx);
    assert!(workspace.read_with(cx, |workspace, cx| {
        !workspace.commit_panel().read(cx).is_preview_open()
    }));
    assert_eq!(previewed(&workspace, cx), None);
    click(
        format!("change-row-{}", row_of(&workspace, "goservice.go", cx)),
        cx,
    );
    assert_eq!(previewed(&workspace, cx), None);
    click("button-changes-preview", cx);
    assert_eq!(previewed(&workspace, cx).as_deref(), Some(GO_SERVICE_PATH));
}

#[gpui::test]
fn lists_the_changes_as_a_tree_with_untracked_files_folded(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_changes(&fixture, cx);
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
    let (workspace, cx) = open_changes(&fixture, cx);

    click(
        format!("change-check-{}", row_of(&workspace, "main.rs", cx)),
        cx,
    );

    let row = row_of(&workspace, "goservice.go", cx);
    click(format!("change-row-{row}"), cx);
    let diff = preview(&workspace, cx);
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| diff.text_diff().is_some())
    });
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
    // The comparison beside the list follows the new HEAD, and what was left out stays out of
    // the next commit.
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
    let (workspace, cx) = open_changes(&fixture, cx);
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
    let (workspace, cx) = open_changes(&fixture, cx);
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
    let (workspace, cx) = open_changes(&fixture, cx);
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
    let (workspace, cx) = open_changes(&fixture, cx);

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
    let (workspace, cx) = open_changes(&fixture, cx);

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

#[gpui::test]
fn the_controls_of_a_hunk_answer_the_pointer_like_buttons(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_changes(&fixture, cx);
    click(
        format!("change-row-{}", row_of(&workspace, "goservice.go", cx)),
        cx,
    );
    let diff = preview(&workspace, cx);
    let hunks = |cx: &mut VisualTestContext| {
        diff.read_with(cx, |diff, _| diff.text_diff().map(|text| text.hunks.len()))
    };
    wait(cx, |cx| hunks(cx) == Some(2));
    let file = fixture.path().join(GO_SERVICE_PATH);
    let edited = std::fs::read_to_string(&file).unwrap();
    let shows_tip = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("diff-control-tip").is_some()
    };
    let revert = Target::Revert(0);
    let area = diff
        .read_with(cx, |diff, _| diff.control_bounds(revert))
        .expect("the arrow of the first change is in view");
    assert!(area.size.width >= px(20.) && area.size.height >= px(20.));

    cx.simulate_mouse_move(area.center(), None, Modifiers::none());
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.hovered_control()),
        Some(revert)
    );
    assert!(!shows_tip(cx), "the tooltip waits for the pointer to rest");
    cx.executor().advance_clock(Duration::from_millis(600));
    assert!(shows_tip(cx));

    let away = point(area.center().x - px(300.), area.center().y);
    cx.simulate_mouse_down(area.center(), MouseButton::Left, Modifiers::none());
    assert!(!shows_tip(cx), "pressing hides the tooltip");
    cx.simulate_mouse_move(away, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(away, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.hovered_control()),
        None,
        "the pointer left the arrow"
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        edited,
        "sliding off before letting go rolls nothing back"
    );
    assert_eq!(hunks(cx), Some(2));

    cx.simulate_click(area.center(), Modifiers::none());
    wait(cx, |cx| hunks(cx) == Some(1));
    let content = std::fs::read_to_string(&file).unwrap();
    assert!(content.contains("// GoService runs the service against fake dependencies.\n"));
    assert!(content.contains("t.Fatalf(\"parse port %q: %v\", port, err)"));

    diff.update_in(cx, |diff, window, cx| {
        window.focus(&diff.focus_handle(cx), cx)
    });
    cx.simulate_keystrokes("ctrl-cmd-right");
    wait(cx, |_| {
        fixture
            .git(&["status", "--porcelain", "--", GO_SERVICE_PATH])
            .is_empty()
    });
}
