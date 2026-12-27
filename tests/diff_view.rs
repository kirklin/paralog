mod support;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, TestAppContext, TextRun, VisualTestContext, point, px,
};
use paralog::diff::paint::DiffMode;
use paralog::diff::selection::Pane;
use paralog::diff::{DiffRequest, DiffView, Source};
use paralog::workspace::Workspace;
use support::{Fixture, GO_SERVICE_PATH, open_workspace, wait};
use ui::ActiveTheme as _;

fn open_go_service_diff<'a>(
    fixture: &Fixture,
    cx: &'a mut TestAppContext,
) -> (gpui::Entity<Workspace>, &'a mut VisualTestContext) {
    let (workspace, cx) = open_workspace(fixture, cx);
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

/// How wide a character of the code font is.
fn character_width(cx: &mut VisualTestContext) -> Pixels {
    cx.update(|window, cx| {
        let run = TextRun {
            len: 1,
            font: gpui::font(cx.theme().mono_font.clone()),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line("m".into(), cx.theme().code_font_size, &[run], None)
            .width
    })
}

fn press(position: Point<Pixels>, clicks: usize, modifiers: Modifiers, cx: &mut VisualTestContext) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: clicks,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: clicks,
    });
}

fn drag(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

fn copied(cx: &mut VisualTestContext) -> String {
    cx.dispatch_action(ui::Copy);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .expect("the selection is copied")
}

/// A file whose second line changed and that gained a third, committed with two lines.
fn notes() -> Fixture {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    fixture.commit("notes.txt", "second", "docs: add a line");
    fixture.write("notes.txt", "first\nsecond changed\nthird\n");
    fixture
}

/// Compares `notes.txt` in the working tree with `HEAD`.
fn open_notes_diff(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<DiffView> {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_diff(
            vec![DiffRequest {
                repo: 0,
                path: "notes.txt".into(),
                old_path: "notes.txt".into(),
                old: Source::Head,
                new: Source::Worktree,
                old_label: "HEAD".into(),
                new_label: "本地".into(),
            }],
            0,
            window,
            cx,
        )
    });
    let diff = workspace.read_with(cx, |workspace, _| workspace.active_diff().unwrap().clone());
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| diff.text_diff().is_some())
    });
    cx.run_until_parked();
    diff
}

#[gpui::test]
fn selects_text_at_a_larger_code_size(cx: &mut TestAppContext) {
    let fixture = notes();
    let (workspace, cx) = open_workspace(&fixture, cx);
    cx.update(|_, cx| paralog::settings::update(cx, |settings| settings.code_font_size = 18.));
    cx.run_until_parked();
    let line = cx.update(|_, cx| cx.theme().code_line_height);
    assert_eq!(line, px(28.));
    let diff = open_notes_diff(&workspace, cx);
    let width = character_width(cx);
    let bounds = diff.read_with(cx, |diff, _| diff.body_bounds());
    let new_left = diff
        .update_in(cx, |diff, window, cx| diff.text_left(Pane::New, window, cx))
        .unwrap();
    let at = |column: f32, row: u32| {
        point(
            new_left + width * column,
            bounds.top() + line * row as f32 + line / 2.,
        )
    };
    press(at(9.5, 1), 2, Modifiers::none(), cx);
    assert_eq!(copied(cx), "changed");
    press(at(3.2, 2), 3, Modifiers::none(), cx);
    assert_eq!(copied(cx), "third");
}

#[gpui::test]
fn selects_text_with_the_mouse_and_copies_it(cx: &mut TestAppContext) {
    let fixture = notes();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let diff = open_notes_diff(&workspace, cx);
    let width = character_width(cx);
    let bounds = diff.read_with(cx, |diff, _| diff.body_bounds());
    let left_of = |pane: Pane, cx: &mut VisualTestContext| {
        diff.update_in(cx, |diff, window, cx| diff.text_left(pane, window, cx))
            .unwrap()
    };
    let (old_left, new_left) = (left_of(Pane::Old, cx), left_of(Pane::New, cx));
    let line = cx.update(|_, cx| cx.theme().code_line_height);
    let row = |row: u32| bounds.top() + line * row as f32 + line / 2.;
    let at = |left: Pixels, column: f32, line: u32| point(left + width * column, row(line));
    let middle = bounds.left() + bounds.size.width / 2.;

    press(at(new_left, 9.5, 1), 2, Modifiers::none(), cx);
    assert_eq!(copied(cx), "changed", "a double click takes the word");

    drag(at(old_left, 0.2, 0), point(middle - px(40.), row(1)), cx);
    assert_eq!(copied(cx), "first\nsecond");
    assert_eq!(
        diff.read_with(cx, |diff, _| diff.selection().unwrap().pane),
        Pane::Old
    );

    press(at(new_left, 2.5, 0), 3, Modifiers::none(), cx);
    assert_eq!(copied(cx), "first\n", "a triple click takes the line");
    press(at(new_left, 3.2, 2), 3, Modifiers::none(), cx);
    assert_eq!(copied(cx), "third");

    press(at(new_left, 3.2, 0), 1, Modifiers::none(), cx);
    press(at(new_left, 3.2, 1), 1, Modifiers::shift(), cx);
    assert_eq!(copied(cx), "st\nsec", "shift stretches the selection");

    drag(
        at(new_left, 0.2, 1),
        point(bounds.right() - px(20.), bounds.bottom() + px(30.)),
        cx,
    );
    assert_eq!(
        copied(cx),
        "second changed\nthird",
        "dragging past the bottom takes the rest"
    );

    press(at(old_left, 1.2, 0), 1, Modifiers::none(), cx);
    cx.dispatch_action(ui::SelectAll);
    assert_eq!(
        copied(cx),
        "first\nsecond",
        "everything on the side clicked"
    );

    diff.update(cx, |diff, cx| diff.set_mode(DiffMode::Unified, cx));
    cx.run_until_parked();
    assert!(diff.read_with(cx, |diff, _| diff.selection().is_none()));
    cx.dispatch_action(ui::SelectAll);
    assert_eq!(copied(cx), "first\nsecond\nsecond changed\nthird");
}

/// Turns the wheel over `position` until the lines can't move further left (`end`) or right.
fn scroll_sideways(position: Point<Pixels>, end: bool, cx: &mut VisualTestContext) {
    let distance = if end { px(-100_000.) } else { px(100_000.) };
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(distance, px(0.))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn scrolls_sideways_to_the_end_of_the_longest_line(cx: &mut TestAppContext) {
    let fixture = notes();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let diff = open_notes_diff(&workspace, cx);
    let width = character_width(cx);
    let bounds = diff.read_with(cx, |diff, _| diff.body_bounds());
    let left_of = |pane: Pane, cx: &mut VisualTestContext| {
        diff.update_in(cx, |diff, window, cx| diff.text_left(pane, window, cx))
            .unwrap()
    };
    let old_left = left_of(Pane::Old, cx);
    let new_left = left_of(Pane::New, cx);
    let fitting = ((bounds.right() - new_left) / width) as usize;

    // Too long for its side, though the whole view is wide enough for it. The tabs take four
    // columns each.
    let columns = fitting + 20;
    let long = format!("\t\t{}", "x".repeat(columns - 8));
    fixture.write("notes.txt", &format!("first\n{long}\n"));
    diff.update(cx, |diff, cx| diff.reload(cx));
    wait(cx, |cx| {
        diff.read_with(cx, |diff, _| {
            diff.text_diff()
                .is_some_and(|text| text.new.text.contains(&long))
        })
    });
    cx.run_until_parked();

    let over = |x: Pixels| point(x + px(30.), bounds.top() + px(30.));
    for hovered in [old_left, new_left] {
        scroll_sideways(over(hovered), true, cx);
        let end = left_of(Pane::New, cx) + width * columns as f32;
        assert!(
            end <= bounds.right() && end > bounds.right() - px(40.),
            "the line ends at {end:?}, the view at {:?}",
            bounds.right()
        );
        assert_eq!(
            old_left - left_of(Pane::Old, cx),
            new_left - left_of(Pane::New, cx),
            "both sides move together"
        );
        scroll_sideways(over(hovered), false, cx);
        assert_eq!(left_of(Pane::New, cx), new_left);
    }

    // In one column the same line fits, and nothing moves.
    diff.update(cx, |diff, cx| diff.set_mode(DiffMode::Unified, cx));
    cx.run_until_parked();
    let unified_left = left_of(Pane::Unified, cx);
    scroll_sideways(over(unified_left), true, cx);
    assert_eq!(left_of(Pane::Unified, cx), unified_left);
}
