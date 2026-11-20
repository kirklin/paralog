mod support;

use gpui::{TestAppContext, VisualTestContext};
use paralog::diff::paint::DiffMode;
use paralog::project::Project;
use paralog::workspace::Workspace;
use support::{Fixture, GO_SERVICE_PATH};

fn wait(cx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the view never got there");
}

fn open_go_service_diff<'a>(
    fixture: &Fixture,
    cx: &'a mut TestAppContext,
) -> (gpui::Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(paralog::init);
    paralog::i18n::set_locale(paralog::i18n::Locale::ZhCn);
    let project = cx.update(|cx| Project::open(fixture.path(), cx)).unwrap();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(project, window, cx));
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.log().read(cx).snapshot().is_some()
        })
    });
    workspace.update(cx, |workspace, cx| {
        workspace.log().update(cx, |log, cx| {
            let snapshot = log.snapshot().unwrap().clone();
            let row = (0..snapshot.len())
                .find(|row| {
                    snapshot.commit(*row).1.subject
                        == "fix: exit with an error code when the config is broken"
                })
                .unwrap();
            log.reveal_row(row, cx);
        })
    });
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            let details = workspace.log().read(cx).details().read(cx);
            !details.is_loading() && !details.files().is_empty()
        })
    });
    workspace.update(cx, |workspace, cx| {
        let details = workspace.log().read(cx).details().clone();
        details.update(cx, |details, cx| {
            let file = details
                .files()
                .iter()
                .position(|file| file.path == GO_SERVICE_PATH)
                .unwrap();
            let row = details.row_of_file(file).unwrap();
            details.open_row(row, cx);
        });
    });
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .active_diff()
                .is_some_and(|diff| diff.read(cx).text_diff().is_some())
        })
    });
    (workspace, cx)
}

#[gpui::test]
fn steps_through_differences_and_files(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_go_service_diff(&fixture, cx);
    let diff = workspace.read_with(cx, |workspace, _| workspace.active_diff().unwrap().clone());
    diff.read_with(cx, |diff, _| {
        let text = diff.text_diff().unwrap();
        assert_eq!(text.hunks.len(), 3);
        assert_eq!(diff.current_difference(), Some(0));
        assert_eq!(diff.request().unwrap().path, GO_SERVICE_PATH);
        assert!(
            diff.layout().segments.len() > 3,
            "unchanged code is folded around the changes"
        );
    });

    cx.simulate_keystrokes("f7");
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.current_difference()),
        Some(1)
    );
    cx.simulate_keystrokes("f7");
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.current_difference()),
        Some(2)
    );
    cx.simulate_keystrokes("shift-f7");
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.current_difference()),
        Some(1)
    );

    // Past the last change of the file the next file of the commit opens.
    cx.simulate_keystrokes("f7 f7");
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| diff.text_diff().is_some())
    });
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.request().unwrap().path.clone()),
        "src/main.rs"
    );
    cx.simulate_keystrokes("alt-left");
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| diff.text_diff().is_some())
    });
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.request().unwrap().path.clone()),
        GO_SERVICE_PATH
    );

    diff.update(cx, |diff, cx| diff.set_mode(DiffMode::Unified, cx));
    assert_eq!(diff.read_with(cx, |diff, _| diff.mode()), DiffMode::Unified);
}

#[gpui::test]
fn the_same_file_reuses_its_tab(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_go_service_diff(&fixture, cx);
    let first = workspace.read_with(cx, |workspace, _| workspace.active_diff().unwrap().clone());
    workspace.update(cx, |workspace, cx| {
        let details = workspace.log().read(cx).details().clone();
        details.update(cx, |details, cx| {
            let file = details
                .files()
                .iter()
                .position(|file| file.path == GO_SERVICE_PATH)
                .unwrap();
            let row = details.row_of_file(file).unwrap();
            details.open_row(row, cx);
        });
    });
    cx.run_until_parked();
    let second = workspace.read_with(cx, |workspace, _| workspace.active_diff().unwrap().clone());
    assert_eq!(first, second);
}
