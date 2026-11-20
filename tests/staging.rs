mod support;

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use paralog::diff::DiffView;
use paralog::settings::{Settings, SettingsStore};
use paralog::workspace::Workspace;
use support::{Fixture, GO_SERVICE_PATH, click, open_changes, settle, toast_titles, wait};
use ui::Menu;

fn labels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).row_labels()
    })
}

/// The row of file `label` inside the group labeled `group`.
fn row_in(
    workspace: &Entity<Workspace>,
    group: &str,
    label: &str,
    cx: &mut VisualTestContext,
) -> usize {
    let rows = labels(workspace, cx);
    let start = rows
        .iter()
        .position(|(depth, row)| *depth == 0 && row == group)
        .unwrap_or_else(|| panic!("no group is labeled {group}: {rows:?}"));
    rows.iter()
        .enumerate()
        .skip(start + 1)
        .take_while(|(_, (depth, _))| *depth > 0)
        .find(|(_, (_, row))| row == label)
        .map(|(index, _)| index)
        .unwrap_or_else(|| panic!("{group} has no row labeled {label}: {rows:?}"))
}

fn groups(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    labels(workspace, cx)
        .into_iter()
        .filter(|(depth, _)| *depth == 0)
        .map(|(_, label)| label)
        .collect()
}

/// Right-clicks row `row` and picks `label` from the menu that opens.
fn pick_from_row(
    workspace: &Entity<Workspace>,
    row: usize,
    label: &str,
    cx: &mut VisualTestContext,
) {
    let selector: &'static str = Box::leak(format!("change-row-{row}").into_boxed_str());
    let center = cx.debug_bounds(selector).expect("the row shows").center();
    cx.simulate_mouse_down(center, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let menu = workspace
        .read_with(cx, |workspace, cx| {
            workspace.commit_panel().read(cx).context_menu()
        })
        .expect("the menu opens");
    menu.update_in(cx, |menu: &mut Menu, window, cx| {
        menu.pick(label, window, cx)
    });
    cx.run_until_parked();
}

fn staged_names(fixture: &Fixture) -> String {
    fixture.git(&["diff", "--cached", "--name-only", "--no-renames"])
}

fn type_message(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let message = workspace.commit_panel().read(cx).message().clone();
        message.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    });
}

fn preview(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<DiffView> {
    let diff = workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).preview().clone()
    });
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| {
            !diff.is_loading() && diff.text_diff().is_some()
        })
    });
    diff
}

/// Starts the app with the staging area in place of changelists.
fn with_staging_area(fixture: &Fixture) {
    let mut settings = Settings::default();
    settings.commit.staging_area = true;
    std::fs::write(
        fixture.settings_file(),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
}

#[gpui::test]
fn the_view_options_switch_to_the_staging_area(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    let (workspace, cx) = open_changes(&fixture, cx);
    assert_eq!(groups(&workspace, cx), ["更改", "未纳入版本管理的文件"]);

    click("button-changes-view", cx);
    let menu = workspace
        .read_with(cx, |workspace, cx| {
            workspace.commit_panel().read(cx).context_menu()
        })
        .expect("the view options are open");
    menu.update_in(cx, |menu: &mut Menu, window, cx| {
        menu.pick("暂存区域", window, cx)
    });
    cx.run_until_parked();

    let written = SettingsStore::load(fixture.settings_file()).unwrap();
    assert!(written.settings().commit.staging_area);
    assert_eq!(
        groups(&workspace, cx),
        ["已暂存", "未暂存", "未纳入版本管理的文件"]
    );
    row_in(&workspace, "已暂存", "notify.rs", cx);
    row_in(&workspace, "已暂存", "payments.rs", cx);
    row_in(&workspace, "未暂存", "main.rs", cx);
    row_in(&workspace, "未暂存", "goservice.go", cx);
    row_in(&workspace, "未暂存", "README.md", cx);
    // A renamed file shows where it came from.
    let rows = labels(&workspace, cx);
    assert!(rows.iter().any(|(_, label)| label == "billing"), "{rows:?}");
}

#[gpui::test]
fn stages_and_unstages_files_and_single_changes(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    with_staging_area(&fixture);
    let (workspace, cx) = open_changes(&fixture, cx);
    assert_eq!(
        staged_names(&fixture),
        "src/billing/payments.rs\nsrc/payments.rs\nsrc/wechat/notify.rs"
    );

    // The button of a chosen row stages it.
    let row = row_in(&workspace, "未暂存", "main.rs", cx);
    click(format!("change-row-{row}"), cx);
    click(format!("change-stage-{row}"), cx);
    settle(&workspace, cx);
    assert_eq!(
        staged_names(&fixture),
        "src/billing/payments.rs\nsrc/main.rs\nsrc/payments.rs\nsrc/wechat/notify.rs"
    );
    assert_eq!(toast_titles(&workspace, cx), ["已暂存 1 个文件"]);
    row_in(&workspace, "已暂存", "main.rs", cx);

    // One change of a file goes into the index from the comparison beside the list.
    let row = row_in(&workspace, "未暂存", "goservice.go", cx);
    click(format!("change-row-{row}"), cx);
    let diff = preview(&workspace, cx);
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.text_diff().map(|text| text.hunks.len())),
        Some(2)
    );
    diff.update(cx, |diff, cx| diff.toggle_hunk(0, cx));
    settle(&workspace, cx);
    let staged = fixture.git(&["diff", "--cached", "--", GO_SERVICE_PATH]);
    assert!(staged.contains(
        "+// GoService runs the service against fake dependencies and records its calls."
    ));
    assert!(!staged.contains("parse port"));
    let unstaged = fixture.git(&["diff", "--", GO_SERVICE_PATH]);
    assert!(unstaged.contains("parse port"));
    assert!(!unstaged.contains("records its calls"));
    assert_eq!(
        std::fs::read_to_string(fixture.path().join(GO_SERVICE_PATH)).unwrap(),
        support::partly_edited_go_service(),
        "the working tree keeps both changes"
    );

    // Unstaging takes it back out of the index, change by change or the whole file.
    let row = row_in(&workspace, "已暂存", "goservice.go", cx);
    click(format!("change-row-{row}"), cx);
    let diff = preview(&workspace, cx);
    diff.update(cx, |diff, cx| diff.toggle_hunk(0, cx));
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["diff", "--cached", "--", GO_SERVICE_PATH]),
        ""
    );

    let row = row_in(&workspace, "已暂存", "main.rs", cx);
    pick_from_row(&workspace, row, "取消暂存", cx);
    settle(&workspace, cx);
    assert_eq!(
        staged_names(&fixture),
        "src/billing/payments.rs\nsrc/payments.rs\nsrc/wechat/notify.rs"
    );

    // Unstaging a renamed file puts its old name back.
    let row = row_in(&workspace, "已暂存", "payments.rs", cx);
    pick_from_row(&workspace, row, "取消暂存", cx);
    settle(&workspace, cx);
    assert_eq!(staged_names(&fixture), "src/wechat/notify.rs");
    assert_eq!(
        fixture.git(&["status", "--porcelain", "src/payments.rs", "src/billing"]),
        " D src/payments.rs\n?? src/billing/"
    );

    // Untracked files are staged, or only tracked with nothing staged.
    let rows = labels(&workspace, cx);
    let group = rows
        .iter()
        .position(|(_, label)| label == "未纳入版本管理的文件")
        .unwrap();
    click(format!("change-chevron-{group}"), cx);
    let row = row_in(&workspace, "未纳入版本管理的文件", "scratch.txt", cx);
    pick_from_row(&workspace, row, "暂存但不含内容", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["status", "--porcelain", "scratch.txt"]),
        " A scratch.txt"
    );
    row_in(&workspace, "未暂存", "scratch.txt", cx);
}

#[gpui::test]
fn commits_what_is_staged_or_every_tracked_change_when_nothing_is(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    with_staging_area(&fixture);
    let (workspace, cx) = open_changes(&fixture, cx);
    let commit_label = |cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds("button-commit").expect("the button shows");
        bounds.size.width
    };
    let staged_width = commit_label(cx);

    type_message(&workspace, "refactor: move payments under billing", cx);
    click("button-commit", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["show", "--name-status", "--format=%s", "HEAD"]),
        "refactor: move payments under billing\n\nR100\tsrc/payments.rs\tsrc/billing/payments.rs\nA\tsrc/wechat/notify.rs"
    );
    assert_eq!(toast_titles(&workspace, cx), ["已提交 2 个文件"]);
    assert_eq!(
        fixture.git(&["status", "--porcelain"]),
        " D README.md\n M services/testenv/goservice.go\n M src/main.rs\n?? docs/\n?? scratch.txt",
        "the unstaged changes stay"
    );

    // With nothing staged, the button commits every tracked change.
    assert!(
        commit_label(cx) > staged_width,
        "the button reads 全部提交 now"
    );
    type_message(&workspace, "chore: tidy up", cx);
    click("button-commit", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["show", "--name-status", "--format=%s", "HEAD"]),
        "chore: tidy up\n\nD\tREADME.md\nM\tservices/testenv/goservice.go\nM\tsrc/main.rs"
    );
    assert_eq!(
        fixture.git(&["status", "--porcelain"]),
        "?? docs/\n?? scratch.txt"
    );
}

#[gpui::test]
fn asks_to_stage_first_when_committing_all_is_off(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    fixture.git(&["reset", "-q"]);
    let mut settings = Settings::default();
    settings.commit.staging_area = true;
    settings.commit.commit_all = false;
    std::fs::write(
        fixture.settings_file(),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let (workspace, cx) = open_changes(&fixture, cx);
    let head = fixture.git(&["rev-parse", "HEAD"]);

    type_message(&workspace, "chore: nothing staged", cx);
    click("button-commit", cx);
    let error = workspace.read_with(cx, |workspace, cx| {
        workspace
            .commit_panel()
            .read(cx)
            .error()
            .map(|error| error.to_string())
    });
    assert_eq!(error.as_deref(), Some("请先暂存要提交的更改"));
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), head);
}

#[gpui::test]
fn rolls_back_unstaged_changes_to_the_staged_version(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.edit_working_tree();
    fixture.git(&["add", "src/main.rs"]);
    let staged = std::fs::read_to_string(fixture.path().join("src/main.rs")).unwrap();
    fixture.write("src/main.rs", &format!("{staged}// not yet\n"));
    with_staging_area(&fixture);
    let (workspace, cx) = open_changes(&fixture, cx);

    let row = row_in(&workspace, "未暂存", "main.rs", cx);
    click(format!("change-row-{row}"), cx);
    cx.simulate_keystrokes("alt-cmd-z");
    assert!(workspace.read_with(cx, |workspace, _| workspace.has_modal()));
    click("button-rollback-confirm", cx);
    settle(&workspace, cx);

    assert_eq!(
        std::fs::read_to_string(fixture.path().join("src/main.rs")).unwrap(),
        staged
    );
    assert_eq!(
        fixture.git(&["status", "--porcelain", "src/main.rs"]),
        "M  src/main.rs",
        "the staged change stays"
    );
    assert_eq!(toast_titles(&workspace, cx), ["已回滚 1 个文件"]);
}
