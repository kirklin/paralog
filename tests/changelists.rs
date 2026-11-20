mod support;

use gpui::{DismissEvent, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use paralog::branches::dialogs::ConfirmDialog;
use paralog::changes::changelist_dialogs::{ChangelistDialog, MoveToChangelistDialog, Target};
use paralog::history::HistoryCommand;
use paralog::settings::EmptyChangelist;
use paralog::workspace::Workspace;
use support::{Fixture, click, open_changes, settle, wait};
use ui::{Menu, TextInput};
use vcs::ObjectId;

fn labels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .commit_panel()
            .read(cx)
            .row_labels()
            .into_iter()
            .map(|(_, label)| label)
            .collect()
    })
}

fn row_of(workspace: &Entity<Workspace>, label: &str, cx: &mut VisualTestContext) -> usize {
    labels(workspace, cx)
        .iter()
        .position(|row| row == label)
        .unwrap_or_else(|| panic!("no row is labeled {label}"))
}

/// Right-clicks the row labeled `label` and gives the menu that opens.
fn menu_of(workspace: &Entity<Workspace>, label: &str, cx: &mut VisualTestContext) -> Entity<Menu> {
    let selector: &'static str =
        Box::leak(format!("change-row-{}", row_of(workspace, label, cx)).into_boxed_str());
    let center = cx.debug_bounds(selector).expect("the row shows").center();
    cx.simulate_mouse_down(center, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    workspace
        .read_with(cx, |workspace, cx| {
            workspace.commit_panel().read(cx).context_menu()
        })
        .expect("the menu opens")
}

fn pick(menu: &Entity<Menu>, label: &str, cx: &mut VisualTestContext) {
    menu.update_in(cx, |menu, window, cx| menu.pick(label, window, cx));
    cx.run_until_parked();
}

fn type_into(input: &Entity<TextInput>, text: &str, cx: &mut VisualTestContext) {
    input.update_in(cx, |input, window, cx| input.replace(text, window, cx));
    cx.run_until_parked();
}

fn commit(workspace: &Entity<Workspace>, message: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let input = workspace.commit_panel().read(cx).message().clone();
        input.update(cx, |input, cx| input.set_text(message.to_owned(), cx));
    });
    click("button-commit", cx);
    settle(workspace, cx);
}

fn refresh(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(workspace, cx);
}

/// Three committed files, each changed since.
fn project() -> Fixture {
    let fixture = Fixture::empty();
    for file in ["a.txt", "b.txt", "c.txt"] {
        fixture.write(file, "one\n");
    }
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", "docs: start the notes"]);
    for file in ["a.txt", "b.txt", "c.txt"] {
        fixture.write(file, "two\n");
    }
    fixture
}

fn committed(fixture: &Fixture) -> String {
    fixture.git(&["show", "--name-only", "--format=%s", "HEAD"])
}

#[gpui::test]
fn sorts_changes_into_lists_and_commits_the_active_one(cx: &mut TestAppContext) {
    let fixture = project();
    let (workspace, cx) = open_changes(&fixture, cx);
    assert_eq!(labels(&workspace, cx), ["更改", "a.txt", "b.txt", "c.txt"]);

    let menu = menu_of(&workspace, "b.txt", cx);
    pick(&menu, "移动到其他更改列表...", cx);
    let dialog = workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<MoveToChangelistDialog>()
        })
        .expect("the dialog asks where to");
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.target()),
        Target::New,
        "the only list holds the file already"
    );
    let name = dialog.read_with(cx, |dialog, _| dialog.name().clone());
    type_into(&name, "更改", cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, cx| dialog.problem(cx)),
        Some("已经有名为“更改”的更改列表".into())
    );
    type_into(&name, "Login", cx);
    click("button-move-changelist-confirm", cx);
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "a.txt", "c.txt", "Login", "b.txt"]
    );

    commit(&workspace, "docs: rewrite a and c", cx);
    assert_eq!(
        committed(&fixture),
        "docs: rewrite a and c\n\na.txt\nc.txt",
        "the files of other lists stay out"
    );
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "Login", "b.txt"],
        "an empty list still shows"
    );

    let menu = menu_of(&workspace, "Login", cx);
    pick(&menu, "设为当前更改列表", cx);
    fixture.write("a.txt", "three\n");
    refresh(&workspace, cx);
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "Login", "a.txt", "b.txt"],
        "new changes join the active list"
    );

    let menu = menu_of(&workspace, "更改", cx);
    assert!(
        menu.read_with(cx, |menu, _| menu.entries())
            .contains(&("删除更改列表...".into(), true)),
        "a list other than the active one can go"
    );
    pick(&menu, "重命名更改列表...", cx);
    let rename = workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<ChangelistDialog>()
        })
        .expect("the dialog asks for the name");
    let name = rename.read_with(cx, |dialog, _| dialog.name().clone());
    type_into(&name, "Later", cx);
    click("button-changelist-confirm", cx);
    assert_eq!(labels(&workspace, cx), ["Later", "Login", "a.txt", "b.txt"]);

    let menu = menu_of(&workspace, "Login", cx);
    assert!(
        menu.read_with(cx, |menu, _| menu.entries())
            .contains(&("删除更改列表...".into(), false)),
        "the active list stays"
    );
    menu.update(cx, |_, cx| cx.emit(DismissEvent));
    cx.run_until_parked();
    let menu = menu_of(&workspace, "a.txt", cx);
    pick(&menu, "移动到其他更改列表...", cx);
    let dialog = workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<MoveToChangelistDialog>()
        })
        .unwrap();
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.target()),
        Target::Existing(0),
        "the first other list"
    );
    click("button-move-changelist-confirm", cx);
    assert_eq!(labels(&workspace, cx), ["Later", "a.txt", "Login", "b.txt"]);

    let menu = menu_of(&workspace, "Later", cx);
    pick(&menu, "删除更改列表...", cx);
    click("button-confirm-accept", cx);
    assert_eq!(
        labels(&workspace, cx),
        ["Login", "a.txt", "b.txt"],
        "the files of a deleted list join the active one"
    );
    commit(&workspace, "docs: rewrite a and b", cx);
    assert_eq!(committed(&fixture), "docs: rewrite a and b\n\na.txt\nb.txt");
}

/// Moves the file labeled `file` into a new list named `name`.
fn move_to_new_list(
    workspace: &Entity<Workspace>,
    file: &str,
    name: &str,
    cx: &mut VisualTestContext,
) {
    let menu = menu_of(workspace, file, cx);
    pick(&menu, "移动到其他更改列表...", cx);
    let dialog = workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<MoveToChangelistDialog>()
        })
        .expect("the dialog asks where to");
    dialog.update(cx, |dialog, cx| dialog.set_target(Target::New, cx));
    let input = dialog.read_with(cx, |dialog, _| dialog.name().clone());
    type_into(&input, name, cx);
    click("button-move-changelist-confirm", cx);
}

fn question(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .modal_view::<ConfirmDialog>()
            .map(|dialog| dialog.read(cx).detail().to_string())
    })
}

#[gpui::test]
fn a_list_left_empty_by_a_commit_or_a_rollback_asks_to_go(cx: &mut TestAppContext) {
    let fixture = project();
    let (workspace, cx) = open_changes(&fixture, cx);
    move_to_new_list(&workspace, "b.txt", "Login", cx);
    move_to_new_list(&workspace, "c.txt", "Later", cx);
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "a.txt", "Login", "b.txt", "Later", "c.txt"]
    );

    // A commit of the one file of a list that isn't active leaves it empty.
    click(
        format!("change-check-{}", row_of(&workspace, "a.txt", cx)),
        cx,
    );
    click(
        format!("change-check-{}", row_of(&workspace, "b.txt", cx)),
        cx,
    );
    commit(&workspace, "docs: rewrite b", cx);
    assert_eq!(committed(&fixture), "docs: rewrite b\n\nb.txt");
    wait(cx, |cx| question(&workspace, cx).is_some());
    assert_eq!(
        question(&workspace, cx).as_deref(),
        Some("更改列表“Login”里已经没有更改")
    );
    click("button-confirm-accept", cx);
    assert_eq!(labels(&workspace, cx), ["更改", "a.txt", "Later", "c.txt"]);

    // Rolled back, the file of another list leaves it empty; kept, the next ones stay too.
    click(
        format!("change-row-{}", row_of(&workspace, "c.txt", cx)),
        cx,
    );
    cx.simulate_keystrokes("alt-cmd-z");
    click("button-rollback-confirm", cx);
    settle(&workspace, cx);
    wait(cx, |cx| question(&workspace, cx).is_some());
    assert_eq!(
        question(&workspace, cx).as_deref(),
        Some("更改列表“Later”里已经没有更改")
    );
    click("checkbox-confirm-dont-ask", cx);
    click("button-confirm-cancel", cx);
    assert_eq!(labels(&workspace, cx), ["更改", "a.txt", "Later"]);
    let root = fixture.path().canonicalize().unwrap();
    assert_eq!(
        cx.update(|_, cx| paralog::settings::project(cx, &root).empty_changelist),
        EmptyChangelist::Keep
    );
}

#[gpui::test]
fn a_list_left_behind_empty_goes_without_asking_when_set_to(cx: &mut TestAppContext) {
    let fixture = project();
    let (workspace, cx) = open_changes(&fixture, cx);
    let root = fixture.path().canonicalize().unwrap();
    cx.update(|_, cx| {
        paralog::settings::update_project(cx, &root, |state| {
            state.empty_changelist = EmptyChangelist::Remove
        })
    });
    move_to_new_list(&workspace, "c.txt", "Later", cx);
    let menu = menu_of(&workspace, "Later", cx);
    pick(&menu, "设为当前更改列表", cx);
    move_to_new_list(&workspace, "c.txt", "Spare", cx);
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "a.txt", "b.txt", "Later", "Spare", "c.txt"]
    );

    // The active list, empty now, goes once another one is active.
    let menu = menu_of(&workspace, "更改", cx);
    pick(&menu, "设为当前更改列表", cx);
    assert!(question(&workspace, cx).is_none());
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "a.txt", "b.txt", "Spare", "c.txt"]
    );
}

/// `main` with a commit `clash` changes differently on its branch, and a branch `clean`
/// with a commit that applies without trouble.
fn picking() -> Fixture {
    let fixture = Fixture::empty();
    fixture.commit("README.md", "hello", "chore: start");
    fixture.git(&["switch", "-q", "-c", "clash"]);
    fixture.commit("README.md", "other words", "docs: describe it differently");
    fixture.git(&["switch", "-q", "-c", "clean", "main"]);
    fixture.commit("notes.txt", "notes", "docs: add the notes");
    fixture.git(&["switch", "-q", "main"]);
    fixture.commit("README.md", "our words", "docs: describe it our way");
    fixture
}

fn run(workspace: &Entity<Workspace>, command: HistoryCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_command(command.into(), window, cx)
    });
    settle(workspace, cx);
}

fn id(fixture: &Fixture, revision: &str) -> ObjectId {
    ObjectId::from_hex(fixture.git(&["rev-parse", revision]).as_bytes()).unwrap()
}

fn list_names(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        let changes = workspace.project().read(cx).changes().read(cx);
        changes
            .changelists()
            .lists()
            .iter()
            .map(|list| list.name.clone())
            .collect()
    })
}

fn active_list(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> String {
    workspace.read_with(cx, |workspace, cx| {
        let changes = workspace.project().read(cx).changes().read(cx);
        let lists = changes.changelists();
        lists.get(lists.active()).unwrap().name.clone()
    })
}

fn create_lists_automatically(cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        paralog::settings::update(cx, |settings| {
            settings.changelists.create_automatically = true
        })
    });
}

#[gpui::test]
fn a_cherry_pick_gathers_what_it_leaves_to_resolve_in_a_list_of_its_own(cx: &mut TestAppContext) {
    let fixture = picking();
    let (workspace, cx) = open_changes(&fixture, cx);
    create_lists_automatically(cx);

    let clash = id(&fixture, "clash");
    run(
        &workspace,
        HistoryCommand::CherryPick {
            repo: 0,
            commits: vec![clash],
            note_source: false,
        },
        cx,
    );
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "docs: describe it differently", "README.md"]
    );
    assert_eq!(active_list(&workspace, cx), "docs: describe it differently");

    run(&workspace, HistoryCommand::Abort { repo: 0 }, cx);
    assert_eq!(list_names(&workspace, cx), ["更改"]);
    assert_eq!(active_list(&workspace, cx), "更改");

    run(
        &workspace,
        HistoryCommand::CherryPick {
            repo: 0,
            commits: vec![id(&fixture, "clean")],
            note_source: false,
        },
        cx,
    );
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "docs: add the notes"
    );
    assert_eq!(
        list_names(&workspace, cx),
        ["更改"],
        "nothing was left to resolve"
    );
    assert_eq!(active_list(&workspace, cx), "更改");
}

#[gpui::test]
fn undoing_a_commit_offers_a_list_named_after_it(cx: &mut TestAppContext) {
    let fixture = picking();
    let (workspace, cx) = open_changes(&fixture, cx);
    create_lists_automatically(cx);

    run(
        &workspace,
        HistoryCommand::Undo {
            repo: 0,
            commit: id(&fixture, "HEAD"),
        },
        cx,
    );
    let dialog = workspace
        .read_with(cx, |workspace, _| {
            workspace.modal_view::<ChangelistDialog>()
        })
        .expect("a list is offered");
    let (name, active) = dialog.read_with(cx, |dialog, cx| {
        (
            dialog.name().read(cx).text().to_string(),
            dialog.makes_active(),
        )
    });
    assert_eq!((name.as_str(), active), ("docs: describe it our way", true));
    click("button-changelist-confirm", cx);
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "docs: describe it our way", "README.md"]
    );
    assert_eq!(active_list(&workspace, cx), "docs: describe it our way");
    let message = workspace.read_with(cx, |workspace, cx| {
        let input = workspace.commit_panel().read(cx).message().clone();
        input.read(cx).text().to_string()
    });
    assert_eq!(message, "docs: describe it our way");
}

#[gpui::test]
fn keeps_the_lists_for_the_next_time(cx: &mut TestAppContext) {
    let fixture = project();
    {
        let (workspace, cx) = open_changes(&fixture, cx);
        click(
            format!("change-row-{}", row_of(&workspace, "c.txt", cx)),
            cx,
        );
        cx.simulate_keystrokes("f6");
        let dialog = workspace
            .read_with(cx, |workspace, _| {
                workspace.modal_view::<MoveToChangelistDialog>()
            })
            .expect("F6 asks where the chosen files go");
        let name = dialog.read_with(cx, |dialog, _| dialog.name().clone());
        type_into(&name, "Later", cx);
        click("button-move-changelist-confirm", cx);
        assert_eq!(
            labels(&workspace, cx),
            ["更改", "a.txt", "b.txt", "Later", "c.txt"]
        );
        cx.update(|_, cx| paralog::settings::flush(cx));
    }
    let mut started = cx.new_app();
    let (workspace, cx) = open_changes(&fixture, &mut started);
    wait(cx, |cx| labels(&workspace, cx).len() == 5);
    assert_eq!(
        labels(&workspace, cx),
        ["更改", "a.txt", "b.txt", "Later", "c.txt"]
    );
    commit(&workspace, "docs: rewrite a and b", cx);
    assert_eq!(
        committed(&fixture),
        "docs: rewrite a and b\n\na.txt\nb.txt",
        "a kept list other than the active one stays out of the commit"
    );
}
