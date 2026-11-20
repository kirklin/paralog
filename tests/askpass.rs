mod support;

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::remote::askpass;
use paralog::remote::dialogs::CredentialsDialog;
use paralog::workspace::Workspace;
use support::{Fixture, open_workspace};
use vcs::command::{Console, GitCommand};

/// Prompts wait in one queue for the whole process, so tests take turns: otherwise one
/// test's window could answer the other's git.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Waits for a prompt other than `previous`, letting the window check for prompts as time
/// passes.
fn next_prompt(
    workspace: &Entity<Workspace>,
    previous: Option<&Entity<CredentialsDialog>>,
    cx: &mut VisualTestContext,
) -> Entity<CredentialsDialog> {
    for _ in 0..500 {
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        let dialog = workspace.read_with(cx, |workspace, _| {
            workspace.modal_view::<CredentialsDialog>()
        });
        if let Some(dialog) = dialog.filter(|dialog| Some(dialog) != previous) {
            return dialog;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("git never asked");
}

#[gpui::test]
fn git_asks_the_window_and_gets_what_the_user_typed(cx: &mut TestAppContext) {
    let _turn = ONE_AT_A_TIME.lock().unwrap();
    let fixture = Fixture::empty();
    let (workspace, cx) = open_workspace(&fixture, cx);
    askpass::start(Path::new(env!("CARGO_BIN_EXE_paralog"))).expect("prompts can be served");

    let folder = fixture.path().to_owned();
    let git = std::thread::spawn(move || {
        let command = GitCommand::new(&folder)
            .args(["credential", "fill"])
            .stdin("protocol=https\nhost=git.example.com\n\n");
        vcs::command::run(&command, "fixture", &Console::default())
            .expect("git runs")
            .stdout
    });

    let user = next_prompt(&workspace, None, cx);
    user.read_with(cx, |dialog, cx| {
        assert_eq!(dialog.prompt().as_ref(), "https://git.example.com 的用户名");
        assert!(!dialog.input().read(cx).is_masked());
    });
    cx.simulate_input("kirk");
    cx.simulate_keystrokes("enter");

    let password = next_prompt(&workspace, Some(&user), cx);
    password.read_with(cx, |dialog, cx| {
        assert_eq!(
            dialog.prompt().as_ref(),
            "https://kirk@git.example.com 的密码"
        );
        assert!(dialog.input().read(cx).is_masked());
    });
    cx.simulate_input("test-password");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace
                .modal_view::<CredentialsDialog>())
            .is_none()
    );

    let filled = git.join().expect("git ends");
    assert!(filled.contains("username=kirk\n"), "{filled}");
    assert!(filled.contains("password=test-password\n"), "{filled}");
}

#[gpui::test]
fn closing_the_prompt_turns_git_down(cx: &mut TestAppContext) {
    let _turn = ONE_AT_A_TIME.lock().unwrap();
    let fixture = Fixture::empty();
    let (workspace, cx) = open_workspace(&fixture, cx);
    askpass::start(Path::new(env!("CARGO_BIN_EXE_paralog"))).expect("prompts can be served");

    let folder = fixture.path().to_owned();
    let git = std::thread::spawn(move || {
        let command = GitCommand::new(&folder)
            .args(["credential", "fill"])
            .stdin("protocol=https\nhost=git.example.org\n\n");
        vcs::command::run(&command, "fixture", &Console::default()).expect("git runs")
    });

    next_prompt(&workspace, None, cx);
    cx.simulate_keystrokes("escape");
    let output = git.join().expect("git ends");
    assert!(!output.success());
    assert!(!output.stdout.contains("username="), "{}", output.stdout);
}
