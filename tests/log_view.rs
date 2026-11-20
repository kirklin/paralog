mod support;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use paralog::project::Project;
use paralog::workspace::Workspace;
use support::Fixture;

fn open<'a>(
    fixture: &Fixture,
    cx: &'a mut TestAppContext,
) -> (gpui::Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(paralog::init);
    let project = cx
        .update(|cx| Project::open(fixture.path(), cx))
        .expect("the fixture opens");
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(project, window, cx));
    for _ in 0..200 {
        cx.run_until_parked();
        if workspace.read_with(cx, |workspace, cx| workspace.log().read(cx).snapshot().is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    (workspace, cx)
}

fn selected_subjects(workspace: &gpui::Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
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
