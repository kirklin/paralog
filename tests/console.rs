mod support;

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, TextRun,
    VisualTestContext, point, px,
};
use paralog::project::{Notice, Report};
use paralog::workspace::Tab;
use support::{Fixture, click, open_workspace, wait};
use ui::{ActiveTheme as _, ToastKind};
use vcs::command::ConsoleLine;

const LONG_MESSAGE: &str = "release notes: the console keeps every command on one line, \
    so a message this long only fits when the list scrolls sideways like a terminal does, \
    and the scrollbar along the bottom edge shows how much of the line is out of view";

#[gpui::test]
fn operations_run_in_order_and_report_in_notices_and_the_console(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    project.update(cx, |project, cx| {
        project.run_operation(
            "新建标记",
            |context| {
                context.git(0, |git| {
                    git.args(["tag", "-a", "v9.9.9", "-m", LONG_MESSAGE])
                })?;
                Ok(Notice::new("已新建标记 v9.9.9").into())
            },
            cx,
        );
        project.run_operation(
            "删除分支",
            |context| {
                context.git(0, |git| git.args(["branch", "-d", "no-such-branch"]))?;
                Ok(Report::default())
            },
            cx,
        );
        project.run_operation(
            "新建分支",
            |context| {
                context.git(0, |git| git.args(["branch", "topic"]))?;
                Ok(Report::default())
            },
            cx,
        );
        assert_eq!(
            project.running().map(|title| title.to_string()),
            Some("新建标记".to_owned())
        );
    });
    wait(cx, |cx| {
        project.read_with(cx, |project, _| {
            project.running().is_none() && project.loading().is_none()
        })
    });

    project.read_with(cx, |project, _| {
        let refs = &project.repos()[0].refs;
        assert!(refs.tags.iter().any(|tag| tag.name == "v9.9.9"));
        assert!(refs.branches.iter().any(|branch| branch.name == "topic"));
        let console = project.console();
        let lines = console.lines(0..console.len());
        let commands: Vec<&str> = lines
            .iter()
            .filter_map(|(_, line)| match line {
                ConsoleLine::Command { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            commands,
            [
                "git version",
                format!("git tag -a v9.9.9 -m '{LONG_MESSAGE}'").as_str(),
                "git branch -d no-such-branch",
                "git branch topic"
            ],
            "the window checks Git as it opens"
        );
        assert!(
            lines
                .iter()
                .any(|(_, line)| matches!(line, ConsoleLine::Finished { code: 1, .. }))
        );
    });

    let shown = workspace.read_with(cx, |workspace, cx| workspace.toasts().read(cx).shown());
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].0, ToastKind::Success);
    assert_eq!(shown[0].1.as_ref(), "已新建标记 v9.9.9");
    assert_eq!(shown[1].0, ToastKind::Error);
    assert_eq!(shown[1].1.as_ref(), "删除分支失败");
    assert!(
        shown[1]
            .2
            .as_ref()
            .is_some_and(|detail| detail.contains("branch 'no-such-branch' not found"))
    );
    // The Git check with the version it printed, three commands, what the failing one
    // printed, and the line saying it failed; the commands that succeeded show no closing
    // line.
    let shown_lines = workspace.read_with(cx, |workspace, cx| {
        workspace.console().read(cx).line_count()
    });
    assert_eq!(shown_lines, 7);

    let details = cx
        .debug_bounds("toast-action-查看详情")
        .expect("the failure notice links to the details");
    cx.simulate_click(details.center(), Modifiers::none());
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.active_tab(), Tab::Console);
        assert_eq!(workspace.toasts().read(cx).titles(), ["已新建标记 v9.9.9"]);
    });

    cx.run_until_parked();
    let overflow = workspace.read_with(cx, |workspace, cx| {
        workspace.console().read(cx).scroll_handle().max_offset()
    });
    assert!(
        overflow.x > gpui::px(0.),
        "the long command scrolls sideways"
    );
    let clear = cx
        .debug_bounds("button-clear-console")
        .expect("the console shows its clear button");
    cx.simulate_click(clear.center(), Modifiers::none());
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.console().read(cx).line_count(), 0);
        assert!(workspace.project().read(cx).console().is_empty());
    });
}

#[gpui::test]
fn notices_leave_by_themselves_except_failures(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    project.update(cx, |project, cx| {
        project.run_operation(
            "新建标记",
            |context| {
                context.git(0, |git| git.args(["tag", "v1"]))?;
                Ok(Notice::new("已新建标记 v1").into())
            },
            cx,
        );
        project.run_operation(
            "签出",
            |context| {
                context.git(0, |git| git.args(["switch", "no-such-branch"]))?;
                Ok(Report::default())
            },
            cx,
        );
    });
    wait(cx, |cx| {
        project.read_with(cx, |project, _| {
            project.running().is_none() && project.loading().is_none()
        })
    });
    let titles = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| workspace.toasts().read(cx).titles())
    };
    assert_eq!(titles(cx), ["已新建标记 v1", "签出失败"]);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(7));
    cx.run_until_parked();
    assert_eq!(titles(cx), ["签出失败"]);
}

fn copied(cx: &mut VisualTestContext) -> String {
    cx.dispatch_action(ui::Copy);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .expect("the selection is copied")
}

#[gpui::test]
fn selects_lines_with_the_mouse_and_copies_them(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    project.update(cx, |project, cx| {
        project.run_operation(
            "新建分支",
            |context| {
                context.git(0, |git| git.args(["branch", "topic"]))?;
                context.git(0, |git| git.args(["branch", "second"]))?;
                Ok(Report::default())
            },
            cx,
        );
    });
    wait(cx, |cx| {
        project.read_with(cx, |project, _| {
            project.running().is_none() && project.loading().is_none()
        })
    });
    click("button-tab-console", cx);
    let console = workspace.read_with(cx, |workspace, _| workspace.console().clone());
    let bounds = console.read_with(cx, |console, _| console.scroll_handle().bounds());
    let (line, size) = cx.update(|_, cx| (cx.theme().code_line_height, cx.theme().code_font_size));
    let row = |row: u32| bounds.top() + px(6.) + line * row as f32 + line / 2.;

    cx.dispatch_action(ui::SelectAll);
    let all = copied(cx);
    let lines: Vec<&str> = all.lines().collect();
    assert_eq!(lines.len(), 4, "{all}");
    assert!(lines[0].ends_with("] git version"), "{all}");
    assert!(lines[1].starts_with("git version "), "{all}");
    assert!(lines[2].ends_with("] git branch topic"), "{all}");
    assert!(lines[3].ends_with("] git branch second"), "{all}");

    let start = point(bounds.left() + px(2.), row(0));
    let end = point(bounds.right() - px(40.), row(3));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert_eq!(copied(cx), all, "dragging takes whole lines");

    let width = cx.update(|window, cx| {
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
            .shape_line("m".into(), size, &[run], None)
            .width
    });
    let column = lines[3].find("second").unwrap() as f32 + 2.5;
    let word = point(bounds.left() + px(12.) + width * column, row(3));
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: word,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: word,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    assert_eq!(copied(cx), "second", "a double click takes the word");

    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: point(bounds.left() + px(2.), row(0)),
        modifiers: Modifiers::none(),
        click_count: 3,
        first_mouse: false,
    });
    assert_eq!(
        copied(cx),
        format!("{}\n", lines[0]),
        "a triple click takes the line"
    );
}
