mod support;

use gpui::{Focusable, Modifiers, TestAppContext, VisualTestContext};
use paralog::workspace::Workspace;
use support::{Fixture, open_workspace as open};

fn selected_subjects(
    workspace: &gpui::Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    workspace.read_with(cx, |workspace, cx| {
        let log = workspace.log().read(cx);
        let snapshot = log.snapshot().expect("the history is loaded").clone();
        let mut rows: Vec<usize> = log
            .selected()
            .iter()
            .filter_map(|key| snapshot.row_of_commit(key.repo, &key.id))
            .collect();
        rows.sort_unstable();
        rows.into_iter()
            .map(|row| snapshot.commit(row).1.subject.to_owned())
            .collect()
    })
}

fn click_row(row: usize, modifiers: Modifiers, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(Box::leak(format!("log-row-{row}").into_boxed_str()))
        .expect("the row is on screen");
    cx.simulate_click(bounds.center(), modifiers);
}

#[gpui::test]
fn selects_head_first_and_moves_with_the_keyboard(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open(&fixture, cx);
    assert_eq!(
        selected_subjects(&workspace, cx),
        ["fix(trim): drop the blank line left by the readme cleanup"]
    );
    cx.simulate_keystrokes("down");
    assert_eq!(
        selected_subjects(&workspace, cx),
        ["feat(trim): redesign as a friendly feature picker"]
    );
    cx.simulate_keystrokes("shift-down shift-down");
    assert_eq!(
        selected_subjects(&workspace, cx),
        [
            "feat(trim): redesign as a friendly feature picker",
            "refactor(ai-elements): migrate to the shared elements",
            "fix(wechat): 签名校验失败时返回明确的错误",
        ]
    );
    cx.simulate_keystrokes("cmd-up");
    assert_eq!(
        selected_subjects(&workspace, cx),
        ["fix(trim): drop the blank line left by the readme cleanup"]
    );
}

#[gpui::test]
fn branch_tree_navigates_to_branches_and_narrows_to_the_search(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open(&fixture, cx);
    let branches = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).branches().clone()
    });
    let labels = branches.read_with(cx, |branches, _| branches.row_labels());
    let labels: Vec<&str> = labels.iter().map(|label| label.as_ref()).collect();
    assert_eq!(
        labels,
        [
            "HEAD（当前分支）",
            "本地",
            "main",
            "feat",
            "login",
            "wechat",
            "远程",
            "origin",
            "feat",
            "login",
            "main",
            "标签"
        ]
    );

    let wechat = labels.iter().position(|label| *label == "wechat").unwrap();
    let bounds = cx
        .debug_bounds(Box::leak(format!("branch-row-{wechat}").into_boxed_str()))
        .expect("the branch row is on screen");
    cx.simulate_click(bounds.center(), Modifiers::none());
    assert_eq!(
        selected_subjects(&workspace, cx),
        ["fix(wechat): 签名校验失败时返回明确的错误"]
    );

    let search = branches.read_with(cx, |branches, _| branches.search().clone());
    cx.update(|window, cx| window.focus(&search.read(cx).focus_handle(cx), cx));
    cx.simulate_input("LOG");
    let labels = branches.read_with(cx, |branches, _| branches.row_labels());
    let labels: Vec<&str> = labels.iter().map(|label| label.as_ref()).collect();
    assert_eq!(
        labels,
        ["本地", "feat", "login", "远程", "origin", "feat", "login"]
    );
}

#[gpui::test]
fn details_show_the_files_message_and_branches_of_the_selection(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open(&fixture, cx);
    let details = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).details().clone()
    });
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..200 {
            cx.run_until_parked();
            if !details.read_with(cx, |details, _| details.is_loading()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the details never finished loading");
    };

    click_row(3, Modifiers::none(), cx);
    settle(cx);
    details.read_with(cx, |details, _| {
        let info = details.info().expect("one commit is shown");
        assert_eq!(
            info.details.subject(),
            "fix(wechat): 签名校验失败时返回明确的错误"
        );
        let branches: Vec<&str> = info
            .branches
            .iter()
            .map(|label| label.name.as_ref())
            .collect();
        assert_eq!(branches, ["feat/wechat"]);
        let files: Vec<&str> = details
            .files()
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(files, ["src/wechat.rs"]);
    });

    // A merge that took both sides as they were changed nothing of its own; the link lists
    // its changes against each parent.
    let merge = workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        (0..snapshot.len())
            .find(|row| snapshot.commit(*row).1.subject == "Merge branch 'feat/login'")
            .unwrap()
    });
    click_row(merge, Modifiers::none(), cx);
    settle(cx);
    details.read_with(cx, |details, _| {
        assert!(details.files().is_empty());
        assert!(details.shows_no_merge_changes());
        let info = details.info().unwrap();
        let branches: Vec<&str> = info
            .branches
            .iter()
            .map(|label| label.name.as_ref())
            .collect();
        assert_eq!(branches, ["main", "feat/wechat", "origin/main"]);
    });
    support::click("show-changes-to-parents", cx);
    settle(cx);
    details.read_with(cx, |details, _| {
        let sections = details.sections();
        assert_eq!(sections.len(), 3, "{sections:?}");
        assert!(sections[1].heading.as_ref().unwrap().starts_with("与 "));
        let files: Vec<&str> = details.files()[sections[1].files.clone()]
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(
            files,
            ["src/login.rs"],
            "what the merge brought to the first parent"
        );
        assert!(!details.files()[sections[2].files.clone()].is_empty());
    });
    workspace.update(cx, |_, cx| {
        paralog::settings::update(cx, |settings| settings.log.changes_from_parents = false)
    });
    settle(cx);

    // Several commits show every file any of them changed.
    click_row(merge + 1, Modifiers::shift(), cx);
    settle(cx);
    details.read_with(cx, |details, _| {
        assert!(details.info().is_none());
        let files: Vec<&str> = details
            .files()
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(files, ["src/login.rs"]);
    });
}

fn visible_subjects(
    workspace: &gpui::Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    for _ in 0..400 {
        cx.run_until_parked();
        if !workspace.read_with(cx, |workspace, cx| workspace.log().read(cx).is_filtering()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        (0..snapshot.len())
            .map(|row| snapshot.commit(row).1.subject.to_owned())
            .collect()
    })
}

fn set_filters(
    workspace: &gpui::Entity<Workspace>,
    cx: &mut VisualTestContext,
    change: impl FnOnce(&mut paralog::log::filters::LogFilters),
) {
    workspace.update(cx, |workspace, cx| {
        workspace.log().update(cx, |log, cx| {
            let mut filters = log.filters().clone();
            change(&mut filters);
            log.set_filters(filters, cx);
        })
    });
}

#[gpui::test]
fn filters_narrow_the_log(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open(&fixture, cx);
    let all = visible_subjects(&workspace, cx);
    assert_eq!(all.len(), 22);

    // Typing filters after a short pause.
    let input = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).text_filter().clone()
    });
    cx.update(|window, cx| window.focus(&input.read(cx).focus_handle(cx), cx));
    cx.simulate_input("WECHAT");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    assert_eq!(
        visible_subjects(&workspace, cx),
        [
            "fix(wechat): 签名校验失败时返回明确的错误",
            "feat(wechat): 接入微信支付回调"
        ]
    );
    set_filters(&workspace, cx, |filters| {
        filters.match_case = true;
        filters.text = "WECHAT".into();
    });
    assert!(visible_subjects(&workspace, cx).is_empty());
    set_filters(&workspace, cx, |filters| {
        filters.match_case = false;
        filters.regex = true;
        filters.text = "^feat\\((auth|search)\\)".into();
    });
    assert_eq!(
        visible_subjects(&workspace, cx),
        [
            "feat(search): index commit subjects",
            "feat(auth): 记住上次登录的账号",
            "feat(auth): 添加飞书登录",
        ]
    );

    // A hash prefix finds its commit.
    let hash = fixture.git(&["rev-parse", "--short=7", "feat/wechat"]);
    set_filters(&workspace, cx, |filters| {
        filters.regex = false;
        filters.text = hash.clone();
    });
    assert_eq!(
        visible_subjects(&workspace, cx),
        ["fix(wechat): 签名校验失败时返回明确的错误"]
    );

    set_filters(&workspace, cx, |filters| {
        filters.text.clear();
        filters.branches = vec!["feat/login".into()];
    });
    assert_eq!(
        visible_subjects(&workspace, cx),
        [
            "test(auth): cover the expired token case",
            "feat(auth): 记住上次登录的账号",
            "feat(auth): 添加飞书登录",
            "fix: exit with an error code when the config is broken",
            "feat(config): read settings from the home folder",
            "feat: add the command line entry",
            "chore: initialize the project",
        ]
    );

    set_filters(&workspace, cx, |filters| {
        filters.branches.clear();
        filters.users = vec!["lisi@example.com".into()];
        filters.paths = vec!["src/payments.rs".into()];
    });
    assert_eq!(
        visible_subjects(&workspace, cx),
        [
            "fix(styles): define global shortcuts as utilities",
            "refactor(stripe): move payments into one service",
        ]
    );

    set_filters(&workspace, cx, |filters| *filters = Default::default());
    assert_eq!(visible_subjects(&workspace, cx).len(), 22);
}

#[gpui::test]
fn clicking_selects_and_modifiers_extend_or_toggle(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open(&fixture, cx);
    click_row(3, Modifiers::none(), cx);
    assert_eq!(
        selected_subjects(&workspace, cx),
        ["fix(wechat): 签名校验失败时返回明确的错误"]
    );
    click_row(5, Modifiers::shift(), cx);
    assert_eq!(selected_subjects(&workspace, cx).len(), 3);
    click_row(4, Modifiers::command(), cx);
    assert_eq!(
        selected_subjects(&workspace, cx),
        [
            "fix(wechat): 签名校验失败时返回明确的错误",
            "fix(styles): define global shortcuts as utilities",
        ]
    );
}

/// The subject of every commit in the log, with the column and the color it is drawn in.
fn drawn(
    workspace: &gpui::Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(String, u16, u16)> {
    workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        (0..snapshot.len())
            .map(|row| {
                let place = snapshot.layout.row(row);
                let subject = snapshot.commit(row).1.subject.to_owned();
                (subject, place.lane, place.color)
            })
            .collect()
    })
}

#[gpui::test]
fn the_main_branch_stays_first_while_another_is_checked_out(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    fixture.git(&["switch", "-q", "-c", "topic"]);
    fixture.commit("topic.txt", "one", "topic one");
    fixture.git(&["switch", "-q", "main"]);
    fixture.commit("README.md", "more", "main ahead");
    fixture.git(&["switch", "-q", "topic"]);
    fixture.commit("topic.txt", "two", "topic two");
    let (workspace, cx) = open(&fixture, cx);
    let rows = drawn(&workspace, cx);
    let topic = rows[0].2;
    assert_ne!(topic, 0);
    let expected = [
        ("topic two", 1, topic),
        ("topic one", 1, topic),
        ("main ahead", 0, 0),
        ("feat: add the command line entry", 0, 0),
        ("chore: initialize the project", 0, 0),
    ];
    assert_eq!(
        rows,
        expected.map(|(subject, lane, color)| (subject.to_owned(), lane, color))
    );
}

#[gpui::test]
fn commits_to_pull_continue_the_main_branch(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    fixture.commit("README.md", "more", "to pull");
    fixture.git(&["push", "-q"]);
    fixture.git(&["reset", "-q", "--hard", "HEAD~1"]);
    let (workspace, cx) = open(&fixture, cx);
    let rows = drawn(&workspace, cx);
    assert_eq!(rows[0].0, "to pull");
    assert!(
        rows.iter()
            .all(|(_, lane, color)| (*lane, *color) == (0, 0))
    );
}

#[gpui::test]
fn a_main_branch_that_parted_from_its_remote_goes_first(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    fixture.commit("README.md", "theirs", "theirs");
    fixture.git(&["push", "-q"]);
    fixture.git(&["reset", "-q", "--hard", "HEAD~1"]);
    fixture.commit("README.md", "ours", "ours");
    let (workspace, cx) = open(&fixture, cx);
    let rows = drawn(&workspace, cx);
    let lane_of = |subject: &str| rows.iter().find(|row| row.0 == subject).unwrap().1;
    assert_eq!((lane_of("ours"), lane_of("theirs")), (0, 1));
}

#[gpui::test]
fn the_branch_checked_out_goes_first_without_a_main_branch(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("README.md", "hello", "start");
    fixture.git(&["branch", "-m", "main", "trunk"]);
    fixture.git(&["switch", "-q", "-c", "topic"]);
    fixture.commit("topic.txt", "one", "topic");
    fixture.git(&["switch", "-q", "trunk"]);
    fixture.commit("README.md", "more", "trunk");
    fixture.git(&["switch", "-q", "topic"]);
    let (workspace, cx) = open(&fixture, cx);
    let rows = drawn(&workspace, cx);
    let lane_of = |subject: &str| rows.iter().find(|row| row.0 == subject).unwrap().1;
    assert_eq!((lane_of("topic"), lane_of("trunk")), (0, 1));
}
