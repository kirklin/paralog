mod support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use paralog::settings::dialog::SettingsDialog;
use paralog::settings::{PreviewPlace, SettingsStore};
use paralog::workspace::Workspace;
use support::{Fixture, Keyring, click, open_workspace, wait};
use vcs::signature::Signature;

fn shows(selector: &str, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

fn bounds(selector: &str, cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    cx.run_until_parked();
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is on screen"))
}

fn change_log(
    workspace: &gpui::Entity<Workspace>,
    change: impl FnOnce(&mut paralog::settings::LogSettings),
    cx: &mut VisualTestContext,
) {
    workspace.update(cx, |_, cx| {
        paralog::settings::update(cx, |settings| change(&mut settings.log))
    });
    cx.run_until_parked();
}

/// The row of the commit whose subject is `subject`.
fn row_of(workspace: &gpui::Entity<Workspace>, subject: &str, cx: &mut VisualTestContext) -> usize {
    workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        (0..snapshot.len())
            .find(|row| snapshot.commit(*row).1.subject == subject)
            .unwrap_or_else(|| panic!("no commit is called {subject}"))
    })
}

#[gpui::test]
fn the_log_page_chooses_the_columns_and_where_the_labels_go(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    assert!(shows("log-author-0", cx) && shows("log-date-0", cx));
    assert!(!shows("log-hash-0", cx) && !shows("log-signature-0", cx));
    assert!(
        bounds("log-labels-0", cx).left() > bounds("log-subject-0", cx).left(),
        "the labels follow the subject"
    );

    cx.simulate_keystrokes("cmd-,");
    click("settings-category-log", cx);
    click("checkbox-settings-log-hash", cx);
    click("checkbox-settings-log-author", cx);
    click("checkbox-settings-log-references-left", cx);
    click("checkbox-settings-log-commit-time", cx);
    click("button-settings-confirm", cx);
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<SettingsDialog>())
            .is_none()
    );

    let written = SettingsStore::load(fixture.settings_file())
        .unwrap()
        .settings()
        .log;
    assert!(written.columns.hash && !written.columns.author);
    assert!(written.references_left && written.commit_time);
    assert!(shows("log-hash-0", cx));
    assert!(!shows("log-author-0", cx));
    assert!(
        bounds("log-labels-0", cx).left() < bounds("log-subject-0", cx).left(),
        "the labels come first"
    );
}

#[gpui::test]
fn the_view_options_change_the_log_at_once(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-view-options", cx);
    let menu = workspace
        .read_with(cx, |workspace, cx| workspace.log().read(cx).context_menu())
        .expect("the view options are open");
    menu.update_in(cx, |menu: &mut ui::Menu, window, cx| {
        menu.pick("表格里显示标签名称", window, cx)
    });
    cx.run_until_parked();
    let settings = workspace.read_with(cx, |_, cx| paralog::settings::get(cx).log);
    assert!(settings.tag_names);
}

#[gpui::test]
fn the_diff_preview_shows_the_file_chosen_in_the_details(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    assert!(!shows("log-diff-preview", cx));
    change_log(&workspace, |log| log.diff_preview = true, cx);
    let row = row_of(&workspace, "fix(wechat): 签名校验失败时返回明确的错误", cx);
    let center = bounds(&format!("log-row-{row}"), cx).center();
    cx.simulate_click(center, Modifiers::none());
    let preview = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).preview().clone()
    });
    wait(cx, |cx| {
        preview.read_with(cx, |preview, _| {
            preview
                .request()
                .is_some_and(|request| request.path == "src/wechat.rs")
                && !preview.is_loading()
        })
    });
    let below = bounds("log-diff-preview", cx);
    assert!(
        below.top() > bounds(&format!("log-row-{row}"), cx).top(),
        "the preview is at the bottom"
    );

    change_log(
        &workspace,
        |log| log.diff_preview_place = PreviewPlace::Right,
        cx,
    );
    let beside = bounds("log-diff-preview", cx);
    assert!(
        beside.left() > bounds("file-row-0", cx).left(),
        "the preview is at the right"
    );
    assert_eq!(beside.top(), bounds("log-diff-preview", cx).top());

    change_log(&workspace, |log| log.diff_preview = false, cx);
    assert!(!shows("log-diff-preview", cx));
}

#[gpui::test]
fn the_history_of_a_file_follows_its_own_settings(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("docs/plan.md", "# Plan\n\n- first", "docs: add the plan");
    fixture.git(&["mv", "docs/plan.md", "docs/roadmap.md"]);
    fixture.git(&["commit", "-q", "-m", "docs: call the plan a roadmap"]);
    fixture.commit(
        "docs/roadmap.md",
        "# Roadmap\n\n- first",
        "docs: retitle the roadmap",
    );
    let (workspace, cx) = open_workspace(&fixture, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.run_file_command(
            paralog::file_history::FileCommand::ShowHistory {
                repo: 0,
                path: "docs/roadmap.md".into(),
            },
            window,
            cx,
        )
    });
    let history = workspace
        .read_with(cx, |workspace, _| workspace.active_file_history().cloned())
        .expect("the history shows");
    wait(cx, |cx| history.read_with(cx, |view, _| !view.is_loading()));

    // By default: a mark of each name, author and date, the difference at the right.
    assert!(shows("history-path-strip-0", cx));
    assert!(!shows("history-file-name-0", cx));
    assert!(shows("history-author-0", cx) && shows("history-date-0", cx));
    assert!(!shows("history-hash-0", cx));
    assert!(!shows("history-details", cx));
    let preview = bounds("history-preview", cx);
    assert!(preview.left() > bounds("history-row-0", cx).left());

    // Clicking the mark names the files.
    click("history-path-strip-0", cx);
    assert!(shows("history-file-name-0", cx));
    let changed = workspace.read_with(cx, |_, cx| paralog::settings::get(cx).file_history);
    assert!(changed.file_names);

    workspace.update(cx, |_, cx| {
        paralog::settings::update(cx, |settings| {
            settings.file_history.details = true;
            settings.file_history.columns.hash = true;
            settings.file_history.diff_preview_place = PreviewPlace::Bottom;
        })
    });
    cx.run_until_parked();
    let details = history.read_with(cx, |view, _| view.details().clone());
    wait(cx, |cx| {
        details.read_with(cx, |details, _| {
            details
                .info()
                .is_some_and(|info| info.details.subject() == "docs: retitle the roadmap")
        })
    });
    assert!(shows("history-details", cx) && shows("history-hash-0", cx));
    assert!(bounds("history-preview", cx).top() > bounds("history-details", cx).top());

    workspace.update(cx, |_, cx| {
        paralog::settings::update(cx, |settings| settings.file_history.diff_preview = false)
    });
    cx.run_until_parked();
    assert!(!shows("history-preview", cx));
}

#[gpui::test]
fn signed_commits_show_how_they_are_signed(cx: &mut TestAppContext) {
    let keyring = Keyring::new();
    let fixture = Fixture::project();
    fixture.write("SIGNED.md", "signed\n");
    let signed = fixture.signed_commit(&keyring, "docs: a signed note");
    keyring.use_for_app();
    let (workspace, cx) = open_workspace(&fixture, cx);
    change_log(&workspace, |log| log.columns.signature = true, cx);
    let head = vcs::ObjectId::from_hex(signed.as_bytes()).unwrap();
    for _ in 0..200 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(350));
        cx.run_until_parked();
        let found = workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).signatures().get(0, &head).cloned()
        });
        if found.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let found = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).signatures().get(0, &head).cloned()
    });
    assert!(
        matches!(&found, Some(Signature::Verified { signer, .. }) if signer == "Signer <signer@example.com>"),
        "{found:?}"
    );
    assert!(shows("log-signature-0", cx));
    let unsigned = row_of(&workspace, "fix(wechat): 签名校验失败时返回明确的错误", cx);
    let key = workspace.read_with(cx, |workspace, cx| {
        let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
        snapshot.commit(unsigned).1.id
    });
    let unsigned_found = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).signatures().get(0, &key).cloned()
    });
    assert_eq!(unsigned_found, Some(Signature::Unsigned));

    // The details of the commit say who signed it.
    let center = bounds("log-row-0", cx).center();
    cx.simulate_click(center, Modifiers::none());
    let details = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).details().clone()
    });
    wait(cx, |cx| {
        details.read_with(cx, |details, _| {
            details.info().is_some_and(|info| info.signature.is_some())
        })
    });
    assert!(shows("details-signature", cx));
}
