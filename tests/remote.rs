mod support;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::remote::RemoteCommand;
use paralog::remote::dialogs::{PullDialog, PullOption, PushRejectedDialog, UpdateProjectDialog};
use paralog::remote::push::PushDialog;
use paralog::settings::UpdateMethod;
use paralog::workspace::Workspace;
use support::{Fixture, Origin, click, open_changes, open_workspace, settle, toast_titles, wait};

fn run(workspace: &Entity<Workspace>, command: RemoteCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_command(command.into(), window, cx)
    });
    cx.run_until_parked();
}

fn modal<T: 'static>(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<T>> {
    workspace.read_with(cx, |workspace, _| workspace.modal_view::<T>())
}

/// Waits for the push dialog, which opens once the history shows the latest refs.
fn push_dialog(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<PushDialog> {
    wait(cx, |cx| modal::<PushDialog>(workspace, cx).is_some());
    modal::<PushDialog>(workspace, cx).expect("the push dialog is open")
}

/// For each repository in the push dialog: the branch, where it goes, how many commits go
/// with it and whether the remote lacks the branch.
fn plans(
    workspace: &Entity<Workspace>,
    dialog: &Entity<PushDialog>,
    cx: &mut VisualTestContext,
) -> Vec<(String, String, usize, bool)> {
    workspace.read_with(cx, |workspace, cx| {
        let project = workspace.project().read(cx);
        dialog
            .read(cx)
            .plans()
            .iter()
            .map(|plan| {
                (
                    plan.source.clone(),
                    format!("{}/{}", plan.remote, plan.target.read(cx).text()),
                    plan.commits.len(),
                    plan.is_new(project, cx),
                )
            })
            .collect()
    })
}

/// A commit made on `origin` from another clone, as a teammate's push.
fn teammate_pushes(origin: &Origin, file: &str, line: &str, message: &str) -> String {
    let teammate = Fixture::clone_of(origin);
    let id = teammate.commit(file, line, message);
    teammate.git(&["push", "-q", "origin", "main"]);
    id
}

#[gpui::test]
fn pushes_the_commits_the_remote_lacks(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.commit("src/main.rs", "// version", "feat: print the version");
    fixture.commit("src/main.rs", "// exit", "fix: keep the exit code");
    let (workspace, cx) = open_workspace(&fixture, cx);

    click("button-push", cx);
    let dialog = push_dialog(&workspace, cx);
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [("main".to_owned(), "origin/main".to_owned(), 2, false)]
    );
    let subject =
        |cx: &mut VisualTestContext| dialog.read_with(cx, |dialog, _| dialog.selected_subject());
    assert_eq!(subject(cx).as_deref(), Some("fix: keep the exit code"));
    cx.simulate_keystrokes("down");
    assert_eq!(subject(cx).as_deref(), Some("feat: print the version"));
    cx.simulate_keystrokes("down");
    assert_eq!(subject(cx).as_deref(), Some("feat: print the version"));

    click("button-push-confirm", cx);
    settle(&workspace, cx);
    assert!(modal::<PushDialog>(&workspace, cx).is_none());
    assert_eq!(
        origin.resolve("refs/heads/main"),
        Some(fixture.git(&["rev-parse", "HEAD"]))
    );
    assert!(toast_titles(&workspace, cx).contains(&"已推送 2 个提交到 origin/main".to_owned()));
}

#[gpui::test]
fn pushes_a_new_branch_under_the_name_given_and_tracks_it(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.git(&["switch", "-q", "-c", "feat/pay"]);
    fixture.commit(
        "src/pay.rs",
        "pub fn pay() {}",
        "feat(pay): accept card payments",
    );
    let (workspace, cx) = open_workspace(&fixture, cx);

    run(
        &workspace,
        RemoteCommand::Push {
            repos: vec![0],
            branch: None,
            up_to: None,
        },
        cx,
    );
    let dialog = push_dialog(&workspace, cx);
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [("feat/pay".to_owned(), "origin/feat/pay".to_owned(), 1, true)]
    );
    let target = dialog.read_with(cx, |dialog, _| dialog.plans()[0].target.clone());
    target.update(cx, |input, cx| input.set_text("feature/pay", cx));
    cx.run_until_parked();
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [(
            "feat/pay".to_owned(),
            "origin/feature/pay".to_owned(),
            1,
            true
        )]
    );

    cx.simulate_keystrokes("enter");
    settle(&workspace, cx);
    assert_eq!(
        origin.resolve("refs/heads/feature/pay"),
        Some(fixture.git(&["rev-parse", "feat/pay"]))
    );
    assert_eq!(
        fixture.git(&["rev-parse", "--abbrev-ref", "feat/pay@{upstream}"]),
        "origin/feature/pay"
    );
    assert!(
        toast_titles(&workspace, cx).contains(&"已推送 1 个提交到 origin/feature/pay".to_owned())
    );
}

#[gpui::test]
fn says_when_there_is_nothing_to_push(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-push", cx);
    let dialog = push_dialog(&workspace, cx);
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [("main".to_owned(), "origin/main".to_owned(), 0, false)]
    );
    assert!(cx.debug_bounds("push-nothing").is_some());
    assert!(dialog.read_with(cx, |dialog, cx| !dialog.can_push(cx)));
}

fn rejected_push_comes_in_and_goes_out(rebase: bool, cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let theirs = teammate_pushes(&origin, "docs/guide.md", "# Guide", "docs: add the guide");
    fixture.commit("src/main.rs", "// version", "feat: print the version");
    let (workspace, cx) = open_workspace(&fixture, cx);

    click("button-push", cx);
    push_dialog(&workspace, cx);
    click("button-push-confirm", cx);
    settle(&workspace, cx);
    assert!(modal::<PushRejectedDialog>(&workspace, cx).is_some());
    assert_eq!(origin.resolve("refs/heads/main"), Some(theirs.clone()));

    click(
        if rebase {
            "button-rejected-rebase"
        } else {
            "button-rejected-merge"
        },
        cx,
    );
    settle(&workspace, cx);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    assert_eq!(origin.resolve("refs/heads/main"), Some(head));
    let merges = fixture.git(&["rev-list", "--count", "--merges", "HEAD"]);
    if rebase {
        assert_eq!(merges, "0");
        assert_eq!(fixture.git(&["rev-parse", "HEAD~1"]), theirs);
    } else {
        assert_eq!(merges, "1");
        assert_eq!(fixture.git(&["rev-parse", "HEAD^2"]), theirs);
    }
    assert!(toast_titles(&workspace, cx).contains(&"已推送 1 个提交到 origin/main".to_owned()));
}

#[gpui::test]
fn a_rejected_push_rebases_onto_the_remote_and_pushes_again(cx: &mut TestAppContext) {
    rejected_push_comes_in_and_goes_out(true, cx);
}

#[gpui::test]
fn a_rejected_push_merges_the_remote_and_pushes_again(cx: &mut TestAppContext) {
    rejected_push_comes_in_and_goes_out(false, cx);
}

/// Reads the refs and history again, after commits made outside the app.
fn reload(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace.update(cx, |workspace, cx| {
        workspace.project().update(cx, |project, cx| {
            project.reload(cx);
            project.refresh_changes(cx);
        })
    });
    settle(workspace, cx);
}

fn push_now(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    click("button-push", cx);
    push_dialog(workspace, cx);
    click("button-push-confirm", cx);
    settle(workspace, cx);
}

#[gpui::test]
fn a_remembered_update_takes_rejected_pushes_in_by_itself(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    teammate_pushes(&origin, "docs/guide.md", "# Guide", "docs: add the guide");
    fixture.commit("src/main.rs", "// version", "feat: print the version");
    let (workspace, cx) = open_workspace(&fixture, cx);

    push_now(&workspace, cx);
    assert!(modal::<PushRejectedDialog>(&workspace, cx).is_some());
    assert!(
        cx.debug_bounds("button-rejected-force").is_none(),
        "main is protected"
    );
    click("checkbox-rejected-remember", cx);
    click("button-rejected-rebase", cx);
    settle(&workspace, cx);
    assert_eq!(
        origin.resolve("refs/heads/main"),
        Some(fixture.git(&["rev-parse", "HEAD"]))
    );
    let root = fixture.path().canonicalize().unwrap();
    assert!(cx.update(|_, cx| paralog::settings::get(cx).push.update_when_rejected));
    assert_eq!(
        cx.update(|_, cx| paralog::settings::project(cx, &root).update),
        Some(UpdateMethod::Rebase)
    );

    teammate_pushes(&origin, "docs/faq.md", "# FAQ", "docs: add the questions");
    fixture.commit("src/main.rs", "// exit", "fix: keep the exit code");
    reload(&workspace, cx);
    push_now(&workspace, cx);
    assert!(modal::<PushRejectedDialog>(&workspace, cx).is_none());
    assert_eq!(
        origin.resolve("refs/heads/main"),
        Some(fixture.git(&["rev-parse", "HEAD"]))
    );
    assert_eq!(
        fixture.git(&["rev-list", "--count", "--merges", "HEAD"]),
        "0",
        "rebased onto the remote's commits"
    );
}

#[gpui::test]
fn a_rejected_push_of_an_unprotected_branch_can_go_over_the_remote(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.git(&["switch", "-q", "-c", "feature"]);
    fixture.git(&["push", "-q", "-u", "origin", "feature"]);
    let teammate = Fixture::clone_of(&origin);
    teammate.git(&["switch", "-q", "feature"]);
    teammate.commit("docs/guide.md", "# Guide", "docs: add the guide");
    teammate.git(&["push", "-q", "origin", "feature"]);
    // Fetched, the remote branch is known, as a push over it expects.
    fixture.git(&["fetch", "-q", "origin"]);
    let ours = fixture.commit("src/main.rs", "// ours", "feat: do it our way");
    let (workspace, cx) = open_workspace(&fixture, cx);

    push_now(&workspace, cx);
    assert!(modal::<PushRejectedDialog>(&workspace, cx).is_some());
    click("button-rejected-force", cx);
    settle(&workspace, cx);
    assert_eq!(origin.resolve("refs/heads/feature"), Some(ours));
}

#[gpui::test]
fn commit_and_push_skips_the_dialog_unless_the_settings_ask_for_it(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.write("src/main.rs", "fn main() {\n    println!(\"hello\");\n}\n");
    let (workspace, cx) = open_changes(&fixture, cx);
    let commit_and_push = |message: &str, cx: &mut VisualTestContext| {
        workspace.update(cx, |workspace, cx| {
            let input = workspace.commit_panel().read(cx).message().clone();
            input.update(cx, |input, cx| input.set_text(message.to_owned(), cx));
        });
        click("button-commit-and-push", cx);
        settle(&workspace, cx);
    };

    cx.update(|_, cx| {
        paralog::settings::update(cx, |settings| settings.push.dialog_after_commit = false)
    });
    commit_and_push("feat: say hello", cx);
    wait(cx, |_| {
        origin.resolve("refs/heads/main") == Some(fixture.git(&["rev-parse", "HEAD"]))
    });
    assert!(modal::<PushDialog>(&workspace, cx).is_none());

    // Shown for protected branches alone, the dialog shows for `main`.
    cx.update(|_, cx| {
        paralog::settings::update(cx, |settings| {
            settings.push.dialog_after_commit = true;
            settings.push.dialog_only_protected = true;
        })
    });
    fixture.write("src/main.rs", "fn main() {\n    println!(\"bye\");\n}\n");
    reload(&workspace, cx);
    commit_and_push("feat: say bye", cx);
    let dialog = push_dialog(&workspace, cx);
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [("main".to_owned(), "origin/main".to_owned(), 1, false)]
    );
}

#[gpui::test]
fn a_rejected_push_of_another_branch_says_to_check_it_out(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.git(&["push", "-q", "origin", "main:release"]);
    fixture.git(&["branch", "-q", "--track", "release", "origin/release"]);
    let teammate = Fixture::clone_of(&origin);
    teammate.git(&["switch", "-q", "release"]);
    teammate.commit("CHANGELOG.md", "## 1.0", "docs: start the changelog");
    teammate.git(&["push", "-q", "origin", "release"]);
    fixture.git(&["switch", "-q", "release"]);
    fixture.commit("src/main.rs", "// release", "chore: prepare the release");
    fixture.git(&["switch", "-q", "main"]);
    let (workspace, cx) = open_workspace(&fixture, cx);

    run(
        &workspace,
        RemoteCommand::Push {
            repos: vec![0],
            branch: Some("release".to_owned()),
            up_to: None,
        },
        cx,
    );
    let dialog = push_dialog(&workspace, cx);
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [("release".to_owned(), "origin/release".to_owned(), 1, false)]
    );
    click("button-push-confirm", cx);
    settle(&workspace, cx);
    assert!(modal::<PushRejectedDialog>(&workspace, cx).is_none());
    assert!(toast_titles(&workspace, cx).contains(&"推送被拒绝".to_owned()));
    assert_eq!(fixture.git(&["branch", "--show-current"]), "main");
}

#[gpui::test]
fn fetches_and_pulls_what_teammates_pushed(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let theirs = teammate_pushes(&origin, "docs/guide.md", "# Guide", "docs: add the guide");

    run(&workspace, RemoteCommand::Fetch { repos: vec![0] }, cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "origin/main"]), theirs);
    assert!(toast_titles(&workspace, cx).contains(&"已提取所有远程仓库".to_owned()));

    run(&workspace, RemoteCommand::Pull { repos: vec![0] }, cx);
    let dialog = modal::<PullDialog>(&workspace, cx).expect("the pull dialog is open");
    dialog.read_with(cx, |dialog, _| {
        assert_eq!(dialog.source(), ("origin", "main"));
    });
    dialog.update(cx, |dialog, cx| dialog.toggle(PullOption::Rebase, cx));
    dialog.read_with(cx, |dialog, _| {
        assert!(dialog.is_chosen(PullOption::Rebase));
        for option in [
            PullOption::FfOnly,
            PullOption::NoFf,
            PullOption::Squash,
            PullOption::NoCommit,
        ] {
            assert!(!dialog.is_available(option), "{option:?} goes with a merge");
        }
    });
    dialog.update(cx, |dialog, cx| dialog.toggle(PullOption::Squash, cx));
    assert!(dialog.read_with(cx, |dialog, _| !dialog.is_chosen(PullOption::Squash)));

    click("button-pull-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), theirs);
    assert!(toast_titles(&workspace, cx).contains(&"已更新 1 个文件".to_owned()));
}

#[gpui::test]
fn a_branch_without_upstream_pulls_a_branch_the_remote_has(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let theirs = teammate_pushes(&origin, "docs/guide.md", "# Guide", "docs: add the guide");
    fixture.git(&["switch", "-q", "-c", "feat/pay"]);
    let (workspace, cx) = open_workspace(&fixture, cx);
    run(&workspace, RemoteCommand::Fetch { repos: vec![0] }, cx);
    settle(&workspace, cx);

    run(&workspace, RemoteCommand::Pull { repos: vec![0] }, cx);
    let dialog = modal::<PullDialog>(&workspace, cx).expect("the pull dialog is open");
    dialog.read_with(cx, |dialog, _| {
        assert_eq!(dialog.source(), ("origin", "main"));
    });
    click("button-pull-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "feat/pay"]), theirs);
}

#[gpui::test]
fn a_squashed_pull_leaves_the_changes_to_commit(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let ours = fixture.commit("src/main.rs", "// version", "feat: print the version");
    teammate_pushes(&origin, "docs/guide.md", "# Guide", "docs: add the guide");
    let (workspace, cx) = open_workspace(&fixture, cx);

    run(&workspace, RemoteCommand::Pull { repos: vec![0] }, cx);
    let dialog = modal::<PullDialog>(&workspace, cx).expect("the pull dialog is open");
    dialog.update(cx, |dialog, cx| dialog.toggle(PullOption::Squash, cx));
    assert!(dialog.read_with(cx, |dialog, _| !dialog.is_available(PullOption::NoFf)));
    click("button-pull-confirm", cx);
    settle(&workspace, cx);

    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), ours);
    assert_eq!(
        fixture.git(&["diff", "--cached", "--name-only"]),
        "docs/guide.md"
    );
    assert!(
        toast_titles(&workspace, cx).contains(&"已拉取 origin/main，更改还没有提交".to_owned())
    );
}

#[gpui::test]
fn updating_asks_once_and_keeps_local_changes(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let theirs = teammate_pushes(&origin, "docs/guide.md", "# Guide", "docs: add the guide");
    fixture.write("src/main.rs", "fn main() {\n    println!(\"local\");\n}\n");
    let (workspace, cx) = open_workspace(&fixture, cx);

    click("button-update-project", cx);
    let dialog = modal::<UpdateProjectDialog>(&workspace, cx)
        .expect("updating asks how to bring commits in");
    dialog.update(cx, |dialog, cx| {
        dialog.set_rebase(true, cx);
        dialog.set_remember(true, cx);
    });
    click("button-update-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), theirs);
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("src/main.rs")).unwrap(),
        "fn main() {\n    println!(\"local\");\n}\n"
    );
    assert!(toast_titles(&workspace, cx).contains(&"已更新 1 个文件".to_owned()));

    click("button-update-project", cx);
    assert!(modal::<UpdateProjectDialog>(&workspace, cx).is_none());
    settle(&workspace, cx);
    assert!(toast_titles(&workspace, cx).contains(&"已是最新".to_owned()));
}

#[gpui::test]
fn local_changes_that_clash_with_the_update_stay_in_the_stash(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let theirs = teammate_pushes(&origin, "src/main.rs", "// theirs", "fix: log the start");
    fixture.write("src/main.rs", "fn main() {}\n// ours\n");
    let (workspace, cx) = open_workspace(&fixture, cx);

    run(
        &workspace,
        RemoteCommand::UpdateProject {
            repos: vec![0],
            rebase: Some(false),
        },
        cx,
    );
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), theirs);
    assert!(toast_titles(&workspace, cx).contains(&"恢复本地修改时有冲突".to_owned()));
    assert_eq!(fixture.git(&["stash", "list"]).lines().count(), 1);
}

#[gpui::test]
fn commit_and_push_opens_the_push_dialog_with_the_new_commit(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    fixture.write("src/main.rs", "fn main() {\n    println!(\"hello\");\n}\n");
    let (workspace, cx) = open_changes(&fixture, cx);
    workspace.update(cx, |workspace, cx| {
        let message = workspace.commit_panel().read(cx).message().clone();
        message.update(cx, |input, cx| input.set_text("feat: say hello", cx));
    });

    click("button-commit-and-push", cx);
    let dialog = push_dialog(&workspace, cx);
    assert_eq!(
        plans(&workspace, &dialog, cx),
        [("main".to_owned(), "origin/main".to_owned(), 1, false)]
    );
    assert_eq!(
        dialog
            .read_with(cx, |dialog, _| dialog.selected_subject())
            .as_deref(),
        Some("feat: say hello")
    );
    click("button-push-confirm", cx);
    settle(&workspace, cx);
    assert_eq!(
        origin.resolve("refs/heads/main"),
        Some(fixture.git(&["rev-parse", "HEAD"]))
    );
}
