mod support;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::remote::RemoteCommand;
use paralog::remote::remotes::RemotesDialog;
use paralog::workspace::Workspace;
use support::{Fixture, click, open_workspace, settle, toast_titles, wait};

fn dialog(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<RemotesDialog> {
    workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<RemotesDialog>())
        .expect("the remotes are listed")
}

fn write(dialog: &Entity<RemotesDialog>, name: &str, url: &str, cx: &mut VisualTestContext) {
    let (name_input, url_input) = dialog.read_with(cx, |dialog, _| {
        dialog.inputs().expect("a remote is being written")
    });
    name_input.update(cx, |input, cx| input.set_text(name.to_owned(), cx));
    url_input.update(cx, |input, cx| input.set_text(url.to_owned(), cx));
    cx.run_until_parked();
}

fn names(dialog: &Entity<RemotesDialog>, cx: &mut VisualTestContext) -> Vec<String> {
    dialog.read_with(cx, |dialog, cx| {
        dialog
            .remotes(cx)
            .into_iter()
            .map(|remote| remote.name)
            .collect()
    })
}

#[gpui::test]
fn adds_renames_and_removes_remotes(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let (workspace, cx) = open_workspace(&fixture, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_remote_command(
            RemoteCommand::ManageRemotes {
                repo: None,
                adding: false,
            },
            window,
            cx,
        )
    });
    let remotes = dialog(&workspace, cx);
    assert!(names(&remotes, cx).is_empty());

    click("button-remote-add", cx);
    write(
        &remotes,
        "bad name",
        "https://example.com/acme/shop.git",
        cx,
    );
    assert_eq!(
        remotes.read_with(cx, |dialog, cx| dialog.problem(cx)),
        Some("“bad name”不能用作远程仓库的名称".into())
    );
    write(&remotes, "origin", "https://example.com/acme/shop.git", cx);
    click("button-remote-save", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["remote", "get-url", "origin"]),
        "https://example.com/acme/shop.git"
    );
    assert!(toast_titles(&workspace, cx).contains(&"已添加远程仓库 origin".to_owned()));
    assert_eq!(names(&remotes, cx), ["origin"]);

    click("button-remote-add", cx);
    write(&remotes, "origin", "https://example.com/other.git", cx);
    assert_eq!(
        remotes.read_with(cx, |dialog, cx| dialog.problem(cx)),
        Some("已经有名为“origin”的远程仓库".into())
    );
    remotes.update_in(cx, |dialog, window, cx| dialog.back_to_list(window, cx));

    click("button-remote-edit-0", cx);
    write(
        &remotes,
        "upstream",
        "https://example.com/acme/upstream.git",
        cx,
    );
    click("button-remote-save", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["remote"]), "upstream");
    assert_eq!(
        fixture.git(&["remote", "get-url", "upstream"]),
        "https://example.com/acme/upstream.git"
    );

    click("button-remote-remove-0", cx);
    click("button-remote-confirm-remove", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["remote"]), "");
    assert!(names(&remotes, cx).is_empty());
    assert!(toast_titles(&workspace, cx).contains(&"已移除远程仓库 upstream".to_owned()));
}

#[gpui::test]
fn pushing_without_a_remote_offers_to_add_one(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-push", cx);
    wait(cx, |cx| {
        cx.debug_bounds("button-push-define-remote-0").is_some()
    });
    click("button-push-define-remote-0", cx);
    let remotes = dialog(&workspace, cx);
    assert!(remotes.read_with(cx, |dialog, _| dialog.is_editing()));
    assert_eq!(
        remotes.read_with(cx, |dialog, cx| {
            dialog
                .inputs()
                .map(|(name, _)| name.read(cx).text().to_string())
        }),
        Some("origin".to_owned()),
        "the first remote is named origin"
    );
}
