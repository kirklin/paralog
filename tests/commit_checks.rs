mod support;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::changes::check_dialog::CommitCheckDialog;
use paralog::changes::checks::CommitProblem;
use paralog::workspace::Workspace;
use support::{Fixture, click, open_changes, settle, wait};

fn type_message(workspace: &Entity<Workspace>, text: &str, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        let message = workspace.commit_panel().read(cx).message().clone();
        message.update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    });
}

/// The problem the commit waits on, once the checks have run.
fn question(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<CommitProblem> {
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.modal_view::<CommitCheckDialog>().is_some()
                || !workspace.commit_panel().read(cx).is_checking()
        })
    });
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .modal_view::<CommitCheckDialog>()
            .map(|dialog| dialog.read(cx).problem().clone())
    })
}

fn commit(workspace: &Entity<Workspace>, message: &str, cx: &mut VisualTestContext) {
    // Every change of the list goes in.
    type_message(workspace, message, cx);
    click("button-commit", cx);
}

fn head(fixture: &Fixture) -> String {
    fixture.git(&["rev-parse", "HEAD"])
}

#[gpui::test]
fn asks_before_committing_what_may_cause_trouble(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let global = tempfile::NamedTempFile::new().unwrap();
    let (workspace, cx) = open_changes(&fixture, cx);
    vcs::command::set_environment(vec![("GIT_CONFIG_GLOBAL".into(), global.path().into())]);

    // CRLF line separators: commit as they are, and stop being asked.
    fixture.write("notes/windows.txt", "line one\r\nline two\r\n");
    fixture.git(&["add", "notes/windows.txt"]);
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(&workspace, cx);
    commit(&workspace, "docs: windows notes", cx);
    assert!(matches!(
        question(&workspace, cx),
        Some(CommitProblem::Crlf { files, .. }) if files == ["notes/windows.txt"]
    ));
    click("checkbox-commit-check-stop", cx);
    click("button-commit-check-proceed", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "docs: windows notes"
    );
    assert!(!workspace.read_with(cx, |_, cx| paralog::settings::get(cx).commit.warn_crlf));

    // Fixing sets core.autocrlf for every repository before committing.
    workspace.update(cx, |_, cx| {
        paralog::settings::update(cx, |settings| settings.commit.warn_crlf = true)
    });
    fixture.write("notes/more.txt", "one\r\ntwo\r\n");
    fixture.git(&["add", "notes/more.txt"]);
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(&workspace, cx);
    commit(&workspace, "docs: more notes", cx);
    assert!(matches!(
        question(&workspace, cx),
        Some(CommitProblem::Crlf { .. })
    ));
    click("button-commit-check-fix", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "docs: more notes"
    );
    let written = std::fs::read_to_string(global.path()).unwrap();
    assert!(written.contains("autocrlf = input"), "{written}");
    vcs::command::set_environment(vec![("GIT_CONFIG_GLOBAL".into(), "/dev/null".into())]);

    // Large files: giving up leaves everything as it was.
    workspace.update(cx, |_, cx| {
        paralog::settings::update(cx, |settings| settings.commit.large_file_limit = 1)
    });
    fixture.write("assets/big.bin", &"x".repeat(2 * 1024 * 1024 + 10));
    fixture.git(&["add", "assets/big.bin"]);
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(&workspace, cx);
    let before = head(&fixture);
    commit(&workspace, "chore: add a large asset", cx);
    assert!(matches!(
        question(&workspace, cx),
        Some(CommitProblem::LargeFiles { count: 1, bytes }) if bytes > 2 * 1024 * 1024
    ));
    click("button-commit-check-cancel", cx);
    settle(&workspace, cx);
    assert_eq!(head(&fixture), before);
    assert!(!workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).is_checking()
    }));
    fixture.git(&["rm", "-q", "--cached", "assets/big.bin"]);
    std::fs::remove_file(fixture.path().join("assets/big.bin")).unwrap();

    // A name Windows reserves.
    fixture.write("docs/aux.md", "# Notes\n");
    fixture.git(&["add", "docs/aux.md"]);
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(&workspace, cx);
    commit(&workspace, "docs: aux notes", cx);
    assert_eq!(
        question(&workspace, cx),
        Some(CommitProblem::ReservedName {
            name: "aux.md".into()
        })
    );
    click("button-commit-check-proceed", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "docs: aux notes"
    );

    // A commit on a detached HEAD.
    fixture.git(&["checkout", "-q", "--detach"]);
    fixture.write("README.md", "# Detached\n");
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(&workspace, cx);
    commit(&workspace, "docs: try on a detached head", cx);
    assert!(matches!(
        question(&workspace, cx),
        Some(CommitProblem::DetachedHead { .. })
    ));
    click("button-commit-check-proceed", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "docs: try on a detached head"
    );
}
