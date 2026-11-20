mod support;

use gpui::{
    Entity, Focusable as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
};
use paralog::diff::Source;
use paralog::path_tree::PathRow;
use paralog::revision::{Content, RevisionView};
use paralog::workspace::Workspace;
use support::{Fixture, open_workspace, wait};
use ui::Menu;
use vcs::ObjectId;

fn labels(view: &Entity<RevisionView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, _| {
        view.rows()
            .iter()
            .map(|row| match row {
                PathRow::Folder { label, .. } => format!("{label}/"),
                PathRow::File { label, .. } => label.clone(),
            })
            .collect()
    })
}

fn row(view: &Entity<RevisionView>, path: &str, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, _| view.row_of(path))
        .unwrap_or_else(|| panic!("{path} is listed"))
}

fn activate(view: &Entity<RevisionView>, path: &str, cx: &mut VisualTestContext) {
    let row = row(view, path, cx);
    view.update_in(cx, |view, window, cx| view.activate(row, window, cx));
    wait(cx, |cx| view.read_with(cx, |view, _| !view.is_loading()));
}

fn shown(view: &Entity<RevisionView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, cx| view.shown_text(cx))
}

fn menu_of(view: &Entity<RevisionView>, path: &str, cx: &mut VisualTestContext) -> Entity<Menu> {
    let row = row(view, path, cx);
    view.update_in(cx, |view, window, cx| {
        view.open_menu(row, point(px(200.), px(200.)), window, cx)
    });
    view.read_with(cx, |view, _| view.context_menu())
        .expect("the menu opens")
}

fn pick(menu: &Entity<Menu>, label: &str, cx: &mut VisualTestContext) {
    menu.update_in(cx, |menu, window, cx| menu.pick(label, window, cx));
    cx.run_until_parked();
}

/// A project whose first commit has three files, which the second commit changes.
fn project() -> (Fixture, ObjectId) {
    let fixture = Fixture::empty();
    fixture.write("README.md", "# Notes\n");
    fixture.write("docs/guide.md", "first\n");
    fixture.write("src/app/main.rs", "fn main() {}\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", "docs: start the notes"]);
    let first = fixture.git(&["rev-parse", "HEAD"]);
    fixture.write("docs/guide.md", "second\n");
    fixture.git(&["rm", "-q", "README.md"]);
    fixture.write("src/lib.rs", "pub fn run() {}\n");
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", "docs: rewrite the guide"]);
    let first = ObjectId::from_hex(first.as_bytes()).expect("git prints a hash");
    (fixture, first)
}

/// Right-clicks the commit titled `subject` in the log and picks `label` from its menu.
fn pick_in_log(
    workspace: &Entity<Workspace>,
    subject: &str,
    label: &str,
    cx: &mut VisualTestContext,
) {
    let row = workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        (0..snapshot.len())
            .find(|row| snapshot.commit(*row).1.subject == subject)
            .unwrap()
    });
    let selector: &'static str = Box::leak(format!("log-row-{row}").into_boxed_str());
    let center = cx.debug_bounds(selector).expect("the row shows").center();
    cx.simulate_click(center, Modifiers::none());
    cx.simulate_mouse_down(center, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let menu = workspace
        .read_with(cx, |workspace, cx| workspace.log().read(cx).context_menu())
        .expect("the menu opens");
    pick(&menu, label, cx);
}

#[gpui::test]
fn browses_the_files_as_a_commit_had_them(cx: &mut TestAppContext) {
    let (fixture, first) = project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    pick_in_log(
        &workspace,
        "docs: start the notes",
        "显示此修订时的仓库",
        cx,
    );
    let view = workspace
        .read_with(cx, |workspace, _| workspace.active_revision().cloned())
        .expect("the files of the commit show in a tab");
    wait(cx, |cx| view.read_with(cx, |view, _| !view.is_loading()));
    assert_eq!(view.read_with(cx, |view, _| view.commit()), first);
    assert_eq!(
        view.read_with(cx, |view, _| view.files().to_vec()),
        ["README.md", "docs/guide.md", "src/app/main.rs"]
    );
    assert_eq!(
        labels(&view, cx),
        ["docs/", "src/app/", "README.md"],
        "folders start closed, and a folder holding one folder joins it"
    );

    activate(&view, "docs", cx);
    assert_eq!(
        labels(&view, cx),
        ["docs/", "guide.md", "src/app/", "README.md"]
    );
    activate(&view, "docs/guide.md", cx);
    assert_eq!(
        shown(&view, cx),
        Some("first\n".to_owned()),
        "as the commit had it"
    );

    view.update_in(cx, |view, window, cx| {
        window.focus(&view.focus_handle(cx), cx)
    });
    cx.simulate_keystrokes("down down");
    wait(cx, |cx| view.read_with(cx, |view, _| !view.is_loading()));
    assert_eq!(
        view.read_with(cx, |view, _| view.content().path().map(str::to_owned)),
        Some("README.md".to_owned()),
        "moving down past a closed folder shows the next file"
    );
    assert_eq!(shown(&view, cx), Some("# Notes\n".to_owned()));
    cx.simulate_keystrokes("up right");
    assert_eq!(
        labels(&view, cx),
        ["docs/", "guide.md", "src/app/", "main.rs", "README.md"]
    );

    let compare = menu_of(&view, "docs/guide.md", cx);
    pick(&compare, "与本地比较", cx);
    let diff = workspace
        .read_with(cx, |workspace, _| workspace.active_diff().cloned())
        .expect("the file compares with the working tree");
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| diff.text_diff().is_some())
    });
    diff.read_with(cx, |diff, _| {
        let request = diff.request().unwrap();
        assert!(matches!(request.old, Source::Blob(_)));
        assert_eq!(request.new, Source::Worktree);
        let text = diff.text_diff().unwrap();
        assert_eq!(text.old.text, "first\n");
        assert_eq!(text.new.text, "second\n");
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_command(
            paralog::file_history::FileCommand::ShowRepository {
                repo: 0,
                commit: first,
            }
            .into(),
            window,
            cx,
        )
    });
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_revision().cloned()),
        Some(view.clone()),
        "the same commit reuses its tab"
    );
    let history = menu_of(&view, "README.md", cx);
    pick(&history, "显示历史", cx);
    let history = workspace
        .read_with(cx, |workspace, _| workspace.active_file_history().cloned())
        .expect("the history of the file shows");
    assert_eq!(
        history.read_with(cx, |history, _| history.path().to_owned()),
        "README.md"
    );
}

#[gpui::test]
fn tells_binary_files_apart(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.write("notes.txt", "first\n");
    std::fs::write(
        fixture.path().join("logo.png"),
        [0x89, b'P', b'N', b'G', 0, 1, 2],
    )
    .unwrap();
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", "docs: start the notes"]);
    let head = ObjectId::from_hex(fixture.git(&["rev-parse", "HEAD"]).as_bytes()).unwrap();
    let (workspace, cx) = open_workspace(&fixture, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_revision(0, head, window, cx)
    });
    let view = workspace
        .read_with(cx, |workspace, _| workspace.active_revision().cloned())
        .unwrap();
    wait(cx, |cx| view.read_with(cx, |view, _| !view.is_loading()));
    activate(&view, "logo.png", cx);
    assert!(matches!(
        view.read_with(cx, |view, _| match view.content() {
            Content::Binary { size, .. } => Some(*size),
            _ => None,
        }),
        Some(7)
    ));
}
