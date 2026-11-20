mod support;

use gpui::{
    Entity, Focusable as _, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
};
use paralog::annotate::AnnotateView;
use paralog::diff::Source;
use paralog::file_history::FileCommand;
use paralog::file_history::view::FileHistoryView;
use paralog::workspace::{Tab, Workspace};
use support::{Fixture, click, open_changes, open_workspace, settle, toast_titles, wait};
use ui::Menu;
use vcs::ObjectId;
use vcs::changes::ChangeKind;

fn id(hex: &str) -> ObjectId {
    ObjectId::from_hex(hex.as_bytes()).expect("git prints valid ids")
}

/// `docs/plan.md` added, extended, renamed to `docs/roadmap.md`, then retitled; an unrelated
/// commit in between.
struct Renamed {
    fixture: Fixture,
    added: String,
    extended: String,
    renamed: String,
    retitled: String,
}

fn renamed() -> Renamed {
    let fixture = Fixture::empty();
    let added = fixture.commit("docs/plan.md", "# Plan\n\n- first", "docs: add the plan");
    fixture.commit("src/main.rs", "fn main() {}", "feat: add the entry");
    let extended = fixture.commit(
        "docs/plan.md",
        "# Plan\n\n- first\n- second",
        "docs: extend the plan",
    );
    fixture.git(&["mv", "docs/plan.md", "docs/roadmap.md"]);
    fixture.git(&["commit", "-q", "-m", "docs: call the plan a roadmap"]);
    let renamed = fixture.git(&["rev-parse", "HEAD"]);
    fixture.by(1);
    let retitled = fixture.commit(
        "docs/roadmap.md",
        "# Roadmap\n\n- first\n- second",
        "docs: retitle the roadmap",
    );
    Renamed {
        fixture,
        added,
        extended,
        renamed,
        retitled,
    }
}

fn run(workspace: &Entity<Workspace>, command: FileCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_file_command(command, window, cx)
    });
    cx.run_until_parked();
}

fn history(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<FileHistoryView> {
    let view = workspace
        .read_with(cx, |workspace, _| workspace.active_file_history().cloned())
        .expect("the history shows");
    wait(cx, |cx| view.read_with(cx, |view, _| !view.is_loading()));
    view
}

fn annotated(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<AnnotateView> {
    let view = workspace
        .read_with(cx, |workspace, _| workspace.active_annotate().cloned())
        .expect("the blame shows");
    wait(cx, |cx| {
        view.read_with(cx, |view, _| view.annotation().is_some())
    });
    view
}

/// Commits everything in the working tree as it is.
fn commit_all(fixture: &Fixture, message: &str) -> String {
    fixture.git(&["add", "-A"]);
    fixture.git(&["commit", "-q", "-m", message]);
    fixture.git(&["rev-parse", "HEAD"])
}

fn pick(menu: &Entity<Menu>, label: &str, cx: &mut VisualTestContext) {
    menu.update_in(cx, |menu, window, cx| menu.pick(label, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn lists_the_commits_of_a_file_across_its_rename_with_their_changes(cx: &mut TestAppContext) {
    let sample = renamed();
    let (workspace, cx) = open_workspace(&sample.fixture, cx);
    run(
        &workspace,
        FileCommand::ShowHistory {
            repo: 0,
            path: "docs/roadmap.md".into(),
        },
        cx,
    );
    let view = history(&workspace, cx);
    let rows = view.read_with(cx, |view, _| view.rows().to_vec());
    let listed: Vec<(ObjectId, ChangeKind, String, String)> = rows
        .iter()
        .map(|row| {
            (
                row.revision.commit,
                row.revision.kind,
                row.subject.to_string(),
                row.author.to_string(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (
                id(&sample.retitled),
                ChangeKind::Modified,
                "docs: retitle the roadmap".into(),
                "张三".into()
            ),
            (
                id(&sample.renamed),
                ChangeKind::Renamed,
                "docs: call the plan a roadmap".into(),
                "Kirk Lin".into()
            ),
            (
                id(&sample.extended),
                ChangeKind::Modified,
                "docs: extend the plan".into(),
                "Kirk Lin".into()
            ),
            (
                id(&sample.added),
                ChangeKind::Added,
                "docs: add the plan".into(),
                "Kirk Lin".into()
            ),
        ]
    );
    let preview = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, cx| {
            view.preview()
                .and_then(|preview| preview.read(cx).request().cloned())
        })
        .expect("the selected change shows below")
    };
    assert_eq!(preview(cx).path, "docs/roadmap.md");

    cx.simulate_keystrokes("down");
    let request = preview(cx);
    assert_eq!(
        (request.old_path.as_str(), request.path.as_str()),
        ("docs/plan.md", "docs/roadmap.md")
    );
    cx.simulate_keystrokes("down down");
    assert_eq!(preview(cx).old, Source::Empty, "the first commit added it");

    cx.simulate_keystrokes("enter");
    let opened = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_diff()
            .and_then(|diff| diff.read(cx).request().cloned())
    });
    assert_eq!(
        opened.map(|request| request.path),
        Some("docs/plan.md".into())
    );
}

#[gpui::test]
fn restores_blames_and_finds_a_version_from_the_history(cx: &mut TestAppContext) {
    let sample = renamed();
    let (workspace, cx) = open_workspace(&sample.fixture, cx);
    run(
        &workspace,
        FileCommand::ShowHistory {
            repo: 0,
            path: "docs/roadmap.md".into(),
        },
        cx,
    );
    let view = history(&workspace, cx);
    let open_menu = |row: usize, cx: &mut VisualTestContext| {
        view.update_in(cx, |view, window, cx| {
            view.open_menu(row, point(px(300.), px(200.)), window, cx)
        });
        view.read_with(cx, |view, _| view.context_menu())
            .expect("the menu opens")
    };

    let menu = open_menu(3, cx);
    pick(&menu, "恢复到此版本", cx);
    settle(&workspace, cx);
    assert_eq!(
        std::fs::read_to_string(sample.fixture.path().join("docs/roadmap.md")).unwrap(),
        "# Plan\n\n- first\n",
        "the version from before the rename lands at the new path"
    );
    let short = &sample.added[..8];
    assert!(
        toast_titles(&workspace, cx).contains(&format!("已将 roadmap.md 恢复到 {short} 的版本"))
    );

    let menu = open_menu(2, cx);
    pick(&menu, "追溯此版本", cx);
    let blamed = annotated(&workspace, cx);
    blamed.read_with(cx, |view, _| {
        assert_eq!(view.path(), "docs/plan.md");
        assert_eq!(view.revision(), Some(id(&sample.extended)));
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate(Tab::Page(0), window, cx)
    });
    let menu = open_menu(1, cx);
    pick(&menu, "在日志中显示", cx);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.active_tab(), Tab::Log);
        let selected = workspace.log().read(cx).selected().to_vec();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].id, id(&sample.renamed));
    });
}

#[gpui::test]
fn names_who_wrote_each_line_and_what_is_not_committed(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.write("notes.txt", "one\ntwo\nthree\n");
    let first = commit_all(&fixture, "docs: start the notes");
    fixture.by(1);
    fixture.write("notes.txt", "one\nTWO\nthree\n");
    let second = commit_all(&fixture, "docs: shout the second line");
    fixture.write("notes.txt", "one\nTWO\nthree\nfour\n");
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(
        &workspace,
        FileCommand::Annotate {
            repo: 0,
            path: "notes.txt".into(),
            revision: None,
            line: None,
        },
        cx,
    );
    let view = annotated(&workspace, cx);
    let annotation = view.read_with(cx, |view, _| view.annotation().unwrap().clone());
    let authors: Vec<Option<(ObjectId, String)>> = (0..4)
        .map(|line| {
            annotation
                .commit_of(line)
                .map(|commit| (commit.id, commit.author.clone()))
        })
        .collect();
    assert_eq!(
        authors,
        [
            Some((id(&first), "Kirk Lin".into())),
            Some((id(&second), "张三".into())),
            Some((id(&first), "Kirk Lin".into())),
            None,
        ]
    );

    let editor = view.read_with(cx, |view, _| view.editor().unwrap().clone());
    let selector = format!("code-editor-{}", editor.entity_id().as_u64());
    let bounds = cx
        .debug_bounds(Box::leak(selector.into_boxed_str()))
        .expect("the editor is on screen");
    let second_note = bounds.origin + point(px(12.), px(30.));
    cx.simulate_mouse_move(second_note, None, Modifiers::none());
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.shows_card()));
    assert!(cx.debug_bounds("annotate-card").is_some());

    cx.simulate_click(second_note, Modifiers::none());
    assert_eq!(view.read_with(cx, |view, _| view.highlighted()), Some(1));

    let text = editor.read_with(cx, |editor, _| editor.text().to_owned());
    let focus = editor.read_with(cx, |editor, cx| editor.focus_handle(cx));
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.simulate_input("typed");
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.text().to_owned()),
        text,
        "read only"
    );

    cx.simulate_mouse_down(second_note, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let menu = view
        .read_with(cx, |view, _| view.context_menu())
        .expect("the menu opens");
    pick(&menu, "追溯上一个版本", cx);
    let earlier = annotated(&workspace, cx);
    earlier.read_with(cx, |view, _| {
        assert_eq!(view.revision(), Some(id(&first)));
        let annotation = view.annotation().unwrap();
        assert!(annotation.lines.iter().all(|line| line.is_some()));
    });
}

#[gpui::test]
fn the_changes_and_the_commit_details_lead_to_the_past_of_a_file(cx: &mut TestAppContext) {
    let sample = renamed();
    sample.fixture.write(
        "docs/roadmap.md",
        "# Roadmap\n\n- first\n- second\n- third\n",
    );
    let (workspace, cx) = open_changes(&sample.fixture, cx);

    let panel = workspace.read_with(cx, |workspace, _| workspace.commit_panel().clone());
    let row = panel.read_with(cx, |panel, _| {
        panel
            .row_labels()
            .iter()
            .position(|(_, label)| label == "roadmap.md")
            .expect("the change is listed")
    });
    let bounds = cx
        .debug_bounds(Box::leak(format!("change-row-{row}").into_boxed_str()))
        .expect("the change is on screen");
    cx.simulate_mouse_down(bounds.center(), MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    let menu = panel
        .read_with(cx, |panel, _| panel.context_menu())
        .expect("the menu opens");
    pick(&menu, "逐行追溯", cx);
    let blamed = annotated(&workspace, cx);
    assert_eq!(blamed.read_with(cx, |view, _| view.revision()), None);

    click("button-tab-log", cx);
    let details = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).details().clone()
    });
    workspace.update(cx, |workspace, cx| {
        let log = workspace.log().clone();
        log.update(cx, |log, cx| {
            log.go_to(
                paralog::log::view::CommitKey {
                    repo: 0,
                    id: id(&sample.retitled),
                },
                cx,
            )
        });
    });
    wait(cx, |cx| {
        details.read_with(cx, |details, _| {
            !details.is_loading() && !details.files().is_empty()
        })
    });
    details.update_in(cx, |details, window, cx| {
        let row = details.row_of_file(0).unwrap();
        details.open_file_menu(row, point(px(900.), px(300.)), window, cx)
    });
    let menu = details
        .read_with(cx, |details, _| details.context_menu())
        .expect("the menu opens");
    pick(&menu, "显示历史", cx);
    let shown = history(&workspace, cx);
    assert_eq!(shown.read_with(cx, |view, _| view.rows().len()), 4);
}
