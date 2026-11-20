mod support;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::diff::Source;
use paralog::settings::{self, StashDiff};
use paralog::stash::StashCommand;
use paralog::stash::dialogs::{StashBranchDialog, StashDialog};
use paralog::workspace::{Tab, Workspace};
use support::{Fixture, click, open_workspace, settle, toast_titles};

/// A repository with one commit, a change to `notes.txt` and an untracked `todo.txt`.
fn changed() -> Fixture {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    fixture.write("notes.txt", "first\nsecond\n");
    fixture.write("todo.txt", "buy milk\n");
    fixture
}

fn labels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<(usize, String)> {
    workspace.read_with(cx, |workspace, cx| {
        workspace.stash_panel().read(cx).row_labels()
    })
}

fn run(workspace: &Entity<Workspace>, command: StashCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_stash_command(command, window, cx)
    });
    cx.run_until_parked();
}

/// The stash Git lists first, by its commit.
fn newest_stash(fixture: &Fixture) -> vcs::ObjectId {
    vcs::ObjectId::from_hex(fixture.git(&["rev-parse", "stash@{0}"]).as_bytes()).unwrap()
}

#[gpui::test]
fn stashes_the_changes_with_a_message_and_lists_the_stash(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-tab-stash", cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Stash
    );
    assert!(labels(&workspace, cx).is_empty());

    click("button-stash-save", cx);
    let dialog = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<StashDialog>())
        .expect("the stash dialog is open");
    cx.simulate_input("halfway through notes");
    dialog.update(cx, |dialog, cx| dialog.set_options(false, true, cx));
    click("button-stash-confirm", cx);
    settle(&workspace, cx);

    assert_eq!(
        fixture.git(&["stash", "list", "--format=%gs"]),
        "On main: halfway through notes"
    );
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    assert!(toast_titles(&workspace, cx).contains(&"已储藏本地修改".to_owned()));
    assert_eq!(
        labels(&workspace, cx),
        [(0, "halfway through notes".to_owned())]
    );

    run(
        &workspace,
        StashCommand::Apply {
            repo: 0,
            commit: newest_stash(&fixture),
            pop: true,
        },
        cx,
    );
    settle(&workspace, cx);
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("todo.txt")).unwrap(),
        "buy milk\n"
    );
    assert_eq!(fixture.git(&["stash", "list"]), "");

    click("button-tab-changes", cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Changes
    );
}

#[gpui::test]
fn a_stash_opens_to_its_files_and_compares_them(cx: &mut TestAppContext) {
    let fixture = changed();
    fixture.git(&["stash", "push", "--include-untracked", "-m", "both files"]);
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-tab-stash", cx);
    click("stash-chevron-0", cx);
    assert_eq!(
        labels(&workspace, cx),
        [
            (0, "both files".to_owned()),
            (1, "notes.txt".to_owned()),
            (1, "todo.txt".to_owned()),
        ]
    );
    let open = |row: usize, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            workspace
                .stash_panel()
                .update(cx, |panel, cx| panel.open_file(row, cx))
        });
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let request = workspace
                .active_diff()
                .and_then(|diff| diff.read(cx).request().cloned())
                .expect("a comparison is open");
            (
                request.path,
                request.new == Source::Worktree,
                request.old_label.to_string(),
                request.new_label.to_string(),
            )
        })
    };
    assert_eq!(
        open(2, cx),
        (
            "todo.txt".to_owned(),
            true,
            "stash@{0}".to_owned(),
            "本地".to_owned()
        ),
        "a stash compares with the working tree first"
    );

    cx.update(|_, cx| {
        settings::update(cx, |settings| {
            settings.remote.stash_diff = StashDiff::Parent
        })
    });
    let base = fixture.git(&["rev-parse", "--short=8", "stash@{0}^"]);
    assert_eq!(
        open(1, cx),
        ("notes.txt".to_owned(), false, base, "stash@{0}".to_owned())
    );
}

#[gpui::test]
fn applies_pops_and_drops_after_asking(cx: &mut TestAppContext) {
    let fixture = changed();
    fixture.git(&["stash", "push", "-m", "notes"]);
    let stash = newest_stash(&fixture);
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-tab-stash", cx);
    click("stash-row-0", cx);

    click("button-stash-apply", cx);
    settle(&workspace, cx);
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("notes.txt")).unwrap(),
        "first\nsecond\n"
    );
    assert_eq!(fixture.git(&["stash", "list"]).lines().count(), 1);
    assert!(toast_titles(&workspace, cx).contains(&"已应用储藏".to_owned()));

    fixture.git(&["checkout", "--", "notes.txt"]);
    run(
        &workspace,
        StashCommand::Apply {
            repo: 0,
            commit: stash,
            pop: true,
        },
        cx,
    );
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["stash", "list"]), "");
    assert!(labels(&workspace, cx).is_empty());

    fixture.git(&["stash", "push", "-m", "again"]);
    let again = newest_stash(&fixture);
    run(
        &workspace,
        StashCommand::Drop {
            repo: 0,
            commit: again,
            confirmed: false,
        },
        cx,
    );
    assert_eq!(
        fixture.git(&["stash", "list"]).lines().count(),
        1,
        "it asks first"
    );
    click("button-confirm-accept", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["stash", "list"]), "");
    assert!(toast_titles(&workspace, cx).contains(&"已删除储藏".to_owned()));
}

#[gpui::test]
fn a_stash_that_clashes_offers_to_resolve_and_stays(cx: &mut TestAppContext) {
    let fixture = changed();
    fixture.git(&["stash", "push", "-m", "notes"]);
    let stash = newest_stash(&fixture);
    fixture.commit("notes.txt", "another second", "docs: add a second line");
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        StashCommand::Apply {
            repo: 0,
            commit: stash,
            pop: true,
        },
        cx,
    );
    settle(&workspace, cx);
    assert!(toast_titles(&workspace, cx).contains(&"应用储藏时有冲突".to_owned()));
    assert_eq!(fixture.git(&["stash", "list"]).lines().count(), 1);
}

#[gpui::test]
fn brings_a_stash_back_on_a_new_branch(cx: &mut TestAppContext) {
    let fixture = changed();
    fixture.git(&["stash", "push", "-m", "notes"]);
    let stash = newest_stash(&fixture);
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        StashCommand::Branch {
            repo: 0,
            commit: stash,
            name: None,
        },
        cx,
    );
    let dialog = workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<StashBranchDialog>()
        })
        .expect("the name is asked for");
    let name = dialog.read_with(cx, |dialog, _| dialog.name().clone());
    name.update(cx, |input, cx| input.set_text("main", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("dialog-problem").is_some(), "main exists");
    name.update(cx, |input, cx| input.set_text("feat/later", cx));
    cx.run_until_parked();
    click("button-stash-branch-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["branch", "--show-current"]), "feat/later");
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("notes.txt")).unwrap(),
        "first\nsecond\n"
    );
    assert_eq!(fixture.git(&["stash", "list"]), "");
}

#[gpui::test]
fn stashing_with_nothing_to_stash_says_so(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        StashCommand::Save {
            repos: vec![0],
            spec: Some(paralog::stash::StashSpec {
                message: String::new(),
                keep_index: false,
                untracked: false,
            }),
        },
        cx,
    );
    settle(&workspace, cx);
    assert!(toast_titles(&workspace, cx).contains(&"没有可以储藏的修改".to_owned()));
}
