mod support;

use gpui::{DismissEvent, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use paralog::changes::changelist_dialogs::{ChangelistDialog, MoveToChangelistDialog, Target};
use paralog::workspace::Workspace;
use support::{Fixture, click, open_workspace, settle, wait};
use ui::{Menu, TextInput};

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
    let (workspace, cx) = open_workspace(&fixture, cx);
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

#[gpui::test]
fn keeps_the_lists_for_the_next_time(cx: &mut TestAppContext) {
    let fixture = project();
    {
        let (workspace, cx) = open_workspace(&fixture, cx);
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
    let (workspace, cx) = open_workspace(&fixture, &mut started);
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
