mod support;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::log::model::RefKind;
use paralog::remote::RemoteCommand;
use paralog::remote::incoming::FIRST_CHECK;
use paralog::settings::{self, FetchTags, IncomingCheck};
use paralog::workspace::Workspace;
use support::{Fixture, Origin, click, open_workspace, settle, toast_titles, wait};
use vcs::command::ConsoleLine;

fn run(workspace: &Entity<Workspace>, command: RemoteCommand, cx: &mut VisualTestContext) {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_command(command.into(), window, cx)
    });
    cx.run_until_parked();
}

fn fetch(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    run(workspace, RemoteCommand::Fetch { repos: vec![0] }, cx);
    settle(workspace, cx);
}

/// A commit made on `origin` from another clone, as a teammate's push.
fn teammate_pushes(origin: &Origin) -> String {
    let teammate = Fixture::clone_of(origin);
    let id = teammate.commit("docs/guide.md", "# Guide", "docs: add the guide");
    teammate.git(&["push", "-q", "origin", "main"]);
    id
}

/// Every git command the project ran, as the console shows it.
fn commands(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        let console = workspace.project().read(cx).console();
        console
            .lines(0..console.len())
            .into_iter()
            .filter_map(|(_, line)| match line {
                ConsoleLine::Command { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    })
}

fn change_settings(cx: &mut VisualTestContext, change: impl FnOnce(&mut settings::Settings)) {
    cx.update(|_, cx| settings::update(cx, change));
    cx.run_until_parked();
}

/// Turns on checking the remotes the way `check` says and lets the first check run.
fn check_remotes(check: IncomingCheck, cx: &mut VisualTestContext) {
    change_settings(cx, |settings| settings.remote.incoming = check);
    cx.executor().advance_clock(FIRST_CHECK);
    cx.run_until_parked();
}

#[gpui::test]
fn asks_the_remote_for_new_commits_without_fetching_them(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let tracked = fixture.git(&["rev-parse", "origin/main"]);
    let theirs = teammate_pushes(&origin);
    let (workspace, cx) = open_workspace(&fixture, cx);
    assert!(cx.debug_bounds("branch-incoming").is_none());

    check_remotes(IncomingCheck::LsRemote, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    wait(cx, |cx| {
        project.read_with(cx, |project, _| project.not_fetched(0, "main"))
    });
    assert_eq!(fixture.git(&["rev-parse", "origin/main"]), tracked);
    assert!(
        commands(&workspace, cx)
            .iter()
            .any(|command| command.ends_with("ls-remote --heads origin refs/heads/main"))
    );
    assert!(cx.debug_bounds("branch-incoming").is_some());
    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let main = popup.read_with(cx, |popup, _| {
        let entry = popup.entry(RefKind::Local, "main").expect("main is listed");
        (entry.behind, entry.not_fetched)
    });
    assert_eq!(main, (0, true), "the arrow shows without a count");
    cx.simulate_keystrokes("escape");

    fetch(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "origin/main"]), theirs);
    assert!(!project.read_with(cx, |project, _| project.not_fetched(0, "main")));
    click("branch-widget", cx);
    let popup = workspace
        .read_with(cx, |workspace, _| workspace.branch_popup())
        .expect("the popup is open");
    let main = popup.read_with(cx, |popup, _| {
        let entry = popup.entry(RefKind::Local, "main").expect("main is listed");
        (entry.behind, entry.not_fetched, entry.last_fetch.is_some())
    });
    assert_eq!(main, (1, false, true));
}

#[gpui::test]
fn fetches_in_the_background_when_asked_to(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let theirs = teammate_pushes(&origin);
    let (workspace, cx) = open_workspace(&fixture, cx);

    check_remotes(IncomingCheck::Fetch, cx);
    settle(&workspace, cx);
    assert_eq!(fixture.git(&["rev-parse", "origin/main"]), theirs);
    assert!(commands(&workspace, cx).iter().any(|command| {
        command.ends_with("fetch origin --recurse-submodules=no --progress --prune")
    }));
    assert!(
        toast_titles(&workspace, cx).is_empty(),
        "a fetch in the background leaves no notice"
    );
    wait(cx, |cx| cx.debug_bounds("branch-incoming").is_some());
}

#[gpui::test]
fn fetching_brings_the_tags_the_settings_ask_for(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let teammate = Fixture::clone_of(&origin);
    teammate.git(&["tag", "v1.0.0"]);
    teammate.git(&["push", "-q", "origin", "v1.0.0"]);
    fixture.git(&["tag", "local-only"]);
    let (workspace, cx) = open_workspace(&fixture, cx);

    change_settings(cx, |settings| settings.remote.fetch_tags = FetchTags::Never);
    fetch(&workspace, cx);
    assert_eq!(fixture.git(&["tag", "--list"]), "local-only");
    assert!(
        commands(&workspace, cx)
            .contains(&"git fetch --all --prune --progress --no-tags".to_owned())
    );

    change_settings(cx, |settings| settings.remote.fetch_tags = FetchTags::Sync);
    fetch(&workspace, cx);
    assert_eq!(
        fixture.git(&["tag", "--list"]),
        "v1.0.0",
        "tags the remote lacks are removed"
    );
}

#[gpui::test]
fn updating_the_project_fetches_then_merges(cx: &mut TestAppContext) {
    let (fixture, origin) = Fixture::with_origin();
    let theirs = teammate_pushes(&origin);
    let (workspace, cx) = open_workspace(&fixture, cx);
    change_settings(cx, |settings| {
        settings.remote.fetch_tags = FetchTags::Always
    });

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
    let commands = commands(&workspace, cx);
    assert!(commands.contains(&"git fetch origin --prune --progress --tags".to_owned()));
    assert!(commands.contains(&"git merge --autostash origin/main".to_owned()));
}

#[gpui::test]
fn a_fetch_offers_to_fetch_automatically_a_few_times(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let offers =
        |cx: &mut VisualTestContext| cx.update(|_, cx| settings::get(cx).remote.auto_fetch_offers);
    let last_detail = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            let shown = workspace.toasts().read(cx).shown();
            shown.last().and_then(|(_, _, detail)| detail.clone())
        })
    };

    for offered in 1..=3 {
        fetch(&workspace, cx);
        assert_eq!(offers(cx), offered);
        assert_eq!(
            last_detail(cx).as_deref(),
            Some("可以定时自动提取，随时看到远程的新提交")
        );
    }
    fetch(&workspace, cx);
    assert_eq!(offers(cx), 3);
    assert_eq!(last_detail(cx), None);

    click("toast-action-自动提取", cx);
    assert_eq!(
        cx.update(|_, cx| settings::get(cx).remote.incoming),
        IncomingCheck::Fetch
    );
    assert!(toast_titles(&workspace, cx).contains(&"已开启自动提取".to_owned()));
}
