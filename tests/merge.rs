mod support;

use gpui::{Entity, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px};
use paralog::branches::dialogs::ConfirmDialog;
use paralog::history::HistoryCommand;
use paralog::merge::conflicts::{ConflictFile, ConflictsDialog, FileSide};
use paralog::merge::view::MergeView;
use paralog::workspace::Workspace;
use support::{Fixture, click, open_workspace, settle, toast_titles, wait};

const BASE: &str = support::MERGE_BASE;

fn stopped_merge() -> Fixture {
    Fixture::stopped_merge()
}

fn run(workspace: &Entity<Workspace>, command: HistoryCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_history_command(command, window, cx)
    });
    cx.run_until_parked();
}

/// Opens the merge window for `src/lib.rs` and waits until it shows the versions.
fn open_merge(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<MergeView> {
    run(
        workspace,
        HistoryCommand::MergeFile {
            repo: 0,
            path: "src/lib.rs".to_owned(),
        },
        cx,
    );
    let view = workspace
        .read_with(cx, |workspace, _| workspace.active_merge().cloned())
        .expect("the merge opens in a tab");
    wait(cx, |cx| view.read_with(cx, |view, _| view.is_ready()));
    view
}

fn result(view: &Entity<MergeView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, cx| {
        view.editor()
            .expect("it is ready")
            .read(cx)
            .text()
            .to_owned()
    })
}

fn conflicted(fixture: &Fixture) -> String {
    fixture.git(&["diff", "--name-only", "--diff-filter=U"])
}

#[gpui::test]
fn lists_the_files_in_conflict_and_takes_a_side_whole(cx: &mut TestAppContext) {
    let fixture = stopped_merge();
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(&workspace, HistoryCommand::ResolveConflicts { repo: 0 }, cx);
    let dialog = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<ConflictsDialog>())
        .expect("the conflicts are listed");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.files().to_vec()),
        [
            ConflictFile {
                path: "notes.txt".to_owned(),
                ours: FileSide::Modified,
                theirs: FileSide::Deleted,
            },
            ConflictFile {
                path: "src/lib.rs".to_owned(),
                ours: FileSide::Modified,
                theirs: FileSide::Modified,
            },
        ]
    );

    click("button-conflicts-theirs", cx);
    settle(&workspace, cx);
    assert!(!fixture.path().join("notes.txt").exists());
    assert_eq!(conflicted(&fixture), "src/lib.rs");
    assert!(toast_titles(&workspace, cx).contains(&"已解决 1 个文件的冲突".to_owned()));
    let files = dialog.read_with(cx, |dialog, _| dialog.files().len());
    assert_eq!(files, 1);

    click("button-conflicts-merge", cx);
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<ConflictsDialog>())
            .is_none()
    );
    let view = workspace
        .read_with(cx, |workspace, _| workspace.active_merge().cloned())
        .expect("the file opens to be merged");
    assert_eq!(
        view.read_with(cx, |view, _| view.path().to_owned()),
        "src/lib.rs"
    );
}

#[gpui::test]
fn takes_both_sides_of_a_conflict_and_saves_the_result(cx: &mut TestAppContext) {
    let fixture = stopped_merge();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let view = open_merge(&workspace, cx);
    assert_eq!(
        result(&view, cx),
        BASE.replace("fifth()", "fifth_topic()"),
        "what doesn't conflict is taken, and the conflict keeps the base"
    );
    assert_eq!(view.read_with(cx, |view, _| view.unresolved()), 1);

    view.update(cx, |view, cx| view.apply(0, true, cx));
    cx.run_until_parked();
    view.update(cx, |view, cx| view.apply(0, false, cx));
    cx.run_until_parked();
    let merged = BASE
        .replace(
            "fn second() {}\n",
            "fn second_main() {}\nfn second_topic() {}\n",
        )
        .replace("fifth()", "fifth_topic()");
    assert_eq!(result(&view, cx), merged);
    assert_eq!(view.read_with(cx, |view, _| view.unresolved()), 0);

    click("button-merge-apply", cx);
    settle(&workspace, cx);
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("src/lib.rs")).unwrap(),
        merged
    );
    assert!(!conflicted(&fixture).contains("src/lib.rs"));
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.active_merge().cloned())
            .is_none(),
        "the tab closes"
    );
    assert!(toast_titles(&workspace, cx).contains(&"已保存 src/lib.rs 的合并结果".to_owned()));
}

#[gpui::test]
fn typing_inside_a_conflict_resolves_it(cx: &mut TestAppContext) {
    let fixture = stopped_merge();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let view = open_merge(&workspace, cx);
    let start = view.read_with(cx, |view, _| view.changes()[0].result.start);
    let editor = view.read_with(cx, |view, _| view.editor().cloned().unwrap());
    editor.update(cx, |editor, cx| editor.move_caret(start + 3, cx));
    cx.run_until_parked();
    cx.simulate_input("merged_");
    assert!(result(&view, cx).contains("fn merged_second() {}"));
    assert_eq!(view.read_with(cx, |view, _| view.unresolved()), 0);
    let change = view.read_with(cx, |view, _| view.changes()[0].clone());
    assert!(change.edited);
    assert_eq!(
        &result(&view, cx)[change.result.clone()],
        "fn merged_second() {}\n"
    );
}

#[gpui::test]
fn saving_with_conflicts_left_asks_first(cx: &mut TestAppContext) {
    let fixture = stopped_merge();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let view = open_merge(&workspace, cx);
    click("button-merge-apply", cx);
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<ConfirmDialog>())
            .is_some()
    );
    assert_eq!(conflicted(&fixture), "notes.txt\nsrc/lib.rs");
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert_eq!(conflicted(&fixture), "notes.txt");
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("src/lib.rs")).unwrap(),
        BASE.replace("fifth()", "fifth_topic()")
    );
    drop(view);
}

#[gpui::test]
fn taking_a_whole_side_replaces_the_result(cx: &mut TestAppContext) {
    let fixture = stopped_merge();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let view = open_merge(&workspace, cx);
    click("button-merge-accept-theirs", cx);
    let theirs = BASE
        .replace("second()", "second_topic()")
        .replace("fifth()", "fifth_topic()");
    assert_eq!(result(&view, cx), theirs);
    assert_eq!(view.read_with(cx, |view, _| view.unresolved()), 0);
    click("button-merge-apply", cx);
    settle(&workspace, cx);
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("src/lib.rs")).unwrap(),
        theirs
    );
}

#[gpui::test]
fn the_branch_popup_offers_to_resolve_and_the_panel_opens_the_merge(cx: &mut TestAppContext) {
    let fixture = stopped_merge();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let labels = popup.read_with(cx, |popup, _| popup.row_labels());
    assert_eq!(&labels[..2], ["解决冲突...", "中止合并"]);
    popup.update_in(cx, |popup, window, cx| {
        popup.pick("解决冲突...", window, cx)
    });
    cx.run_until_parked();
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<ConflictsDialog>())
            .is_some()
    );

    let entry = workspace.read_with(cx, |workspace, cx| {
        workspace
            .commit_panel()
            .read(cx)
            .entries()
            .iter()
            .position(|entry| entry.key.path == "src/lib.rs")
            .expect("the conflicted file is listed")
    });
    workspace.update(cx, |workspace, cx| {
        workspace
            .commit_panel()
            .update(cx, |panel, cx| panel.open_diff(entry, cx))
    });
    cx.run_until_parked();
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.active_merge().cloned())
            .is_some()
    );
}

#[gpui::test]
fn the_sides_scroll_sideways_with_the_result(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    let long = format!("// {}\n", "x".repeat(300));
    fixture.commit("src/lib.rs", "// base", "docs: start");
    fixture.git(&["switch", "-q", "-c", "topic"]);
    fixture.write("src/lib.rs", &long);
    fixture.git(&["commit", "-q", "-am", "docs: say more"]);
    fixture.git(&["switch", "-q", "main"]);
    fixture.write("src/lib.rs", "// main\n");
    fixture.git(&["commit", "-q", "-am", "docs: say it differently"]);
    fixture.git_stopping(&["merge", "topic"]);

    let (workspace, cx) = open_workspace(&fixture, cx);
    let view = open_merge(&workspace, cx);
    cx.run_until_parked();
    let handle = view.read_with(cx, |view, cx| {
        view.editor().unwrap().read(cx).scroll_handle().clone()
    });
    let result = handle.bounds();
    assert!(
        handle.max_offset().x > result.size.width,
        "there is room to scroll to the end of their line, which the result lacks"
    );
    let scroll = |x, delta, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollEvent {
            position: point(x, result.top() + px(30.)),
            delta: ScrollDelta::Pixels(point(delta, px(0.))),
            ..Default::default()
        });
        cx.run_until_parked();
        handle.offset().x
    };
    let ours = result.left() - result.size.width / 2.;
    let theirs = result.right() + result.size.width / 2.;
    assert_eq!(scroll(theirs, px(-120.), cx), px(-120.));
    assert_eq!(scroll(ours, px(-30.), cx), px(-150.));
    assert_eq!(scroll(theirs, px(-100_000.), cx), -handle.max_offset().x);
    assert_eq!(scroll(ours, px(100_000.), cx), px(0.));
}
