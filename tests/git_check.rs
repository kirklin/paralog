mod support;

use gpui::{Modifiers, TestAppContext};
use paralog::i18n::Locale;
use paralog::settings::Settings;
use paralog::settings::dialog::{Category, SettingsDialog};
use support::{Fixture, open_workspace, wait};
use ui::ToastKind;
use vcs::command::{ConsoleLine, Stream};

// The Git program is chosen for the whole app, so this file holds the one test that picks a
// program that is not there.
#[gpui::test]
fn a_git_that_can_not_run_is_told_at_once_with_the_way_to_choose_another(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let settings = Settings {
        language: Some(Locale::ZhCn),
        git: Some("/nowhere/git".into()),
        ..Settings::default()
    };
    std::fs::write(
        fixture.settings_file(),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
    let (workspace, cx) = open_workspace(&fixture, cx);
    wait(cx, |cx| {
        workspace.read_with(cx, |workspace, cx| {
            !workspace.toasts().read(cx).shown().is_empty()
        })
    });

    let shown = workspace.read_with(cx, |workspace, cx| workspace.toasts().read(cx).shown());
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, ToastKind::Error);
    assert_eq!(shown[0].1.as_ref(), "无法运行 Git");
    assert!(
        shown[0]
            .2
            .as_ref()
            .is_some_and(|detail| detail.contains("/nowhere/git can be started")),
        "{shown:?}"
    );
    let lines = workspace.read_with(cx, |workspace, cx| {
        let console = workspace.project().read(cx).console();
        console.lines(0..console.len())
    });
    assert!(
        matches!(&lines[0].1, ConsoleLine::Command { text, .. } if text == "git version"),
        "{lines:?}"
    );
    assert!(
        matches!(&lines[1].1, ConsoleLine::Output { stream: Stream::Stderr, text } if text.contains("/nowhere/git")),
        "the console tells why: {lines:?}"
    );

    let settings = cx
        .debug_bounds("toast-action-Git 设置")
        .expect("the notice leads to the Git settings");
    cx.simulate_click(settings.center(), Modifiers::none());
    cx.run_until_parked();
    let category = workspace.read_with(cx, |workspace, cx| {
        workspace
            .modal_view::<SettingsDialog>()
            .map(|dialog| dialog.read(cx).category())
    });
    assert_eq!(category, Some(Category::Git));
}
