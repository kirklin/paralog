mod support;

use std::sync::{Mutex, MutexGuard};

use gpui::{Entity, TestAppContext, VisualTestContext};
use paralog::settings::dialog::{Category, SettingsDialog};
use paralog::settings::gpg::GpgSigning;
use paralog::workspace::Workspace;
use support::{Fixture, Keyring, click, open_changes, settle, wait};

/// Held by each test with a keyring of its own: the app's commands find a keyring through
/// the environment every command shares.
static KEYRING_IN_USE: Mutex<()> = Mutex::new(());

fn use_keyring() -> (MutexGuard<'static, ()>, Keyring) {
    let guard = KEYRING_IN_USE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let keyring = Keyring::new();
    keyring.use_for_app();
    (guard, keyring)
}

/// Opens the settings on the Git page and waits until the signing settings are read.
fn signing(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<GpgSigning> {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_settings(window, cx)
    });
    let dialog = workspace
        .read_with(cx, |workspace, _| workspace.modal_view::<SettingsDialog>())
        .expect("the settings open");
    dialog.update(cx, |dialog, cx| dialog.select(Category::Git, cx));
    let gpg = dialog
        .read_with(cx, |dialog, _| dialog.gpg().cloned())
        .expect("the settings of a project sign commits");
    wait(cx, |cx| {
        gpg.read_with(cx, |gpg, _| gpg.status().0 != "正在读取签名设置...")
    });
    gpg
}

fn status(gpg: &Entity<GpgSigning>, cx: &mut VisualTestContext) -> (String, Option<String>) {
    gpg.read_with(cx, |gpg, _| gpg.status())
}

#[gpui::test]
fn signs_the_commits_of_the_project_with_the_chosen_key(cx: &mut TestAppContext) {
    let (_guard, keyring) = use_keyring();
    let id = keyring.key_id();
    let fixture = Fixture::project();
    let (workspace, cx) = open_changes(&fixture, cx);

    let gpg = signing(&workspace, cx);
    assert_eq!(status(&gpg, cx), ("未配置，提交不签名".to_owned(), None));
    gpg.update(cx, |gpg, cx| {
        gpg.edit(cx);
        gpg.toggle_signing(cx);
    });
    assert_eq!(
        gpg.read_with(cx, |gpg, cx| gpg.commands(cx)),
        [
            "git config commit.gpgSign true".to_owned(),
            format!("git config user.signingkey {id}"),
        ]
    );
    gpg.update(cx, |gpg, cx| gpg.apply(cx));
    wait(cx, |cx| {
        gpg.read_with(cx, |gpg, _| {
            !gpg.is_editing() && gpg.status().0 != "正在读取签名设置..."
        })
    });
    assert_eq!(
        fixture.git(&["config", "--local", "commit.gpgSign"]),
        "true"
    );
    assert_eq!(fixture.git(&["config", "--local", "user.signingkey"]), id);
    assert_eq!(
        status(&gpg, cx),
        (
            format!("使用这个 GPG 密钥签名：Signer <signer@example.com>（{id}）"),
            None
        )
    );

    cx.simulate_keystrokes("escape");
    fixture.write("README.md", "signed from the app\n");
    workspace.update(cx, |workspace, cx| {
        workspace
            .project()
            .update(cx, |project, cx| project.refresh_changes(cx))
    });
    settle(&workspace, cx);
    workspace.update(cx, |workspace, cx| {
        let message = workspace.commit_panel().read(cx).message().clone();
        message.update(cx, |input, cx| {
            input.set_text("docs: sign the readme".to_owned(), cx)
        });
    });
    click("button-commit", cx);
    settle(&workspace, cx);
    // Checked against the keyring that signed it.
    let checked = std::process::Command::new("git")
        .args(["log", "-1", "--format=%s %G?"])
        .current_dir(fixture.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GNUPGHOME", keyring.path())
        .output()
        .expect("git can be started");
    assert_eq!(
        String::from_utf8(checked.stdout).unwrap().trim(),
        "docs: sign the readme G"
    );

    let gpg = signing(&workspace, cx);
    gpg.update(cx, |gpg, cx| {
        gpg.edit(cx);
        gpg.toggle_signing(cx);
    });
    assert_eq!(
        gpg.read_with(cx, |gpg, cx| gpg.commands(cx)),
        ["git config commit.gpgSign false".to_owned()]
    );
    gpg.update(cx, |gpg, cx| gpg.apply(cx));
    wait(cx, |cx| {
        gpg.read_with(cx, |gpg, _| {
            !gpg.is_editing() && gpg.status().0 != "正在读取签名设置..."
        })
    });
    assert_eq!(
        fixture.git(&["config", "--local", "commit.gpgSign"]),
        "false"
    );
    assert_eq!(status(&gpg, cx), ("未配置，提交不签名".to_owned(), None));
}

#[gpui::test]
fn each_repository_of_a_project_signs_as_it_is_set_to(cx: &mut TestAppContext) {
    let (_guard, keyring) = use_keyring();
    let id = keyring.key_id();
    let fixture = Fixture::two_repositories();
    let (workspace, cx) = open_changes(&fixture, cx);

    let gpg = signing(&workspace, cx);
    assert_eq!(status(&gpg, cx), ("未配置，提交不签名".to_owned(), None));
    gpg.update(cx, |gpg, cx| {
        gpg.edit(cx);
        gpg.choose_repo(1, cx);
        gpg.toggle_signing(cx);
    });
    assert_eq!(
        gpg.read_with(cx, |gpg, cx| gpg.commands(cx)),
        [
            "web: git config commit.gpgSign true".to_owned(),
            format!("web: git config user.signingkey {id}"),
        ]
    );
    gpg.update(cx, |gpg, cx| gpg.apply(cx));
    wait(cx, |cx| {
        gpg.read_with(cx, |gpg, _| {
            !gpg.is_editing() && gpg.status().0 != "正在读取签名设置..."
        })
    });
    assert_eq!(
        fixture.git(&["-C", "web", "config", "--local", "commit.gpgSign"]),
        "true"
    );
    assert_eq!(
        fixture.git(&["-C", "api", "config", "--local", "commit.gpgSign"]),
        "false"
    );
    assert_eq!(
        status(&gpg, cx),
        ("2 个仓库中有 1 个给提交签名".to_owned(), None)
    );
}

#[gpui::test]
fn signing_without_gnupg_says_why_it_cant(cx: &mut TestAppContext) {
    let fixture = Fixture::project();
    fixture.git(&["config", "gpg.program", "/nowhere/gpg"]);
    fixture.git(&["config", "commit.gpgSign", "true"]);
    let (workspace, cx) = open_changes(&fixture, cx);

    let gpg = signing(&workspace, cx);
    let (summary, problem) = status(&gpg, cx);
    assert_eq!(summary, "已开启签名，没有选择密钥");
    assert!(
        problem
            .as_deref()
            .is_some_and(|problem| problem.starts_with("无法运行 GPG：/nowhere/gpg")),
        "{problem:?}"
    );
}
