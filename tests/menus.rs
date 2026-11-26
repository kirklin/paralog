mod support;

use std::path::{Path, PathBuf};

use gpui::{Action, Focusable as _, OwnedMenu, OwnedMenuItem, TestAppContext, VisualTestContext};
use paralog::about::GitVersion;
use paralog::i18n::Locale;
use paralog::menus::{About, CloneRepository, CloseWindow, Find, RECENT_IN_MENU};
use paralog::settings::Settings;
use paralog::stash::dialogs::StashDialog;
use paralog::windows::{self, Windows};
use paralog::workspace::{
    CloseTab, Push, ShowConsole, ShowLocalChanges, ShowStashes, StashChanges, Tab,
};
use support::{Fixture, click, hermetic_git, named_projects, open_workspace, settle, wait};

/// Keeps Chinese as the language in the settings of `fixture`, for the menus the app builds
/// when it starts.
fn choose_chinese(fixture: &Fixture) {
    let settings = Settings {
        language: Some(Locale::ZhCn),
        ..Settings::default()
    };
    std::fs::write(
        fixture.settings_file(),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();
}

fn start(fixture: &Fixture, cx: &mut TestAppContext) {
    hermetic_git();
    choose_chinese(fixture);
    let file = fixture.settings_file();
    cx.update(|cx| paralog::init(cx, file));
}

fn menu_bar(cx: &mut TestAppContext) -> Vec<OwnedMenu> {
    cx.update(|cx| cx.get_menus())
        .expect("the app has a menu bar")
}

fn menu(name: &str, cx: &mut TestAppContext) -> OwnedMenu {
    menu_bar(cx)
        .into_iter()
        .find(|menu| menu.name == name)
        .unwrap_or_else(|| panic!("the menu bar has {name}"))
}

/// The recent projects the File menu offers.
fn recent(cx: &mut TestAppContext) -> OwnedMenu {
    menu("文件", cx)
        .items
        .into_iter()
        .find_map(|item| match item {
            OwnedMenuItem::Submenu(submenu) if submenu.name == "打开最近的项目" => {
                Some(submenu)
            }
            _ => None,
        })
        .expect("the File menu lists the recent projects")
}

/// The names of the items of `menu`, `-` standing for a separator.
fn labels(menu: &OwnedMenu) -> Vec<String> {
    menu.items
        .iter()
        .map(|item| match item {
            OwnedMenuItem::Separator => "-".to_owned(),
            OwnedMenuItem::Submenu(submenu) => submenu.name.to_string(),
            OwnedMenuItem::SystemMenu(system) => system.name.to_string(),
            OwnedMenuItem::Action { name, .. } => name.clone(),
        })
        .collect()
}

/// Chooses the item named `name` of `menu`, as clicking it does.
fn choose_item(menu: &OwnedMenu, name: &str, cx: &mut TestAppContext) {
    let action = menu
        .items
        .iter()
        .find_map(|item| match item {
            OwnedMenuItem::Action {
                name: item_name,
                action,
                ..
            } if item_name == name => Some(action.boxed_clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{} has {name}", menu.name));
    cx.update(|cx| cx.dispatch_action(action.as_ref()));
    cx.run_until_parked();
}

/// Chooses `action` in the menu bar, which goes to the window in front.
fn choose(action: impl Action, cx: &mut TestAppContext) {
    cx.update(|cx| cx.dispatch_action(&action));
    cx.run_until_parked();
}

fn is_enabled(action: impl Action, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.is_action_available(&action))
}

fn bring_to_front(window: impl Into<gpui::AnyWindowHandle>, cx: &mut TestAppContext) {
    window
        .into()
        .update(cx, |_, window, _| window.activate_window())
        .expect("the window is open");
    cx.run_until_parked();
}

fn open_projects(cx: &mut TestAppContext) -> Vec<PathBuf> {
    cx.read(|cx| cx.global::<Windows>().projects())
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

#[gpui::test]
fn the_menu_bar_reads_like_the_app(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    start(&fixture, cx);
    let names: Vec<String> = menu_bar(cx)
        .iter()
        .map(|menu| menu.name.to_string())
        .collect();
    assert_eq!(names, ["Paralog", "文件", "编辑", "视图", "Git", "窗口"]);
    assert_eq!(
        labels(&menu("Git", cx)),
        [
            "提交...",
            "推送...",
            "更新项目...",
            "拉取...",
            "提取",
            "-",
            "分支...",
            "新建分支...",
            "新建标记...",
            "签出标记或修订...",
            "-",
            "储藏更改...",
            "-",
            "管理远程仓库...",
            "克隆仓库...",
        ]
    );
    assert_eq!(labels(&recent(cx)), ["管理项目..."]);
}

#[gpui::test]
fn opens_the_recent_projects_and_closes_their_windows(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    start(&fixture, cx);
    let parent = tempfile::tempdir().unwrap();
    let projects = named_projects(parent.path());
    let (payments, mobile) = (&projects[0], &projects[1]);

    cx.update(|cx| windows::open_project(payments, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(
        labels(&recent(cx)),
        ["payments-service", "-", "管理项目..."]
    );
    cx.update(|cx| paralog::settings::update(cx, |settings| settings.opened(mobile, 1_000)));
    cx.run_until_parked();
    assert_eq!(
        labels(&recent(cx)),
        ["mobile-app", "payments-service", "-", "管理项目..."],
        "the menu follows the recent projects"
    );

    let payments_window = cx
        .read(|cx| cx.global::<Windows>().project_window(payments))
        .unwrap();
    bring_to_front(payments_window, cx);
    assert!(is_enabled(Push, cx), "the project in front can push");
    choose_item(&recent(cx), "mobile-app", cx);
    assert_eq!(open_projects(cx), [payments.clone(), mobile.clone()]);

    let mobile_window = cx
        .read(|cx| cx.global::<Windows>().project_window(mobile))
        .unwrap();
    bring_to_front(mobile_window, cx);
    choose(CloseWindow, cx);
    assert_eq!(open_projects(cx), std::slice::from_ref(payments));
    bring_to_front(payments_window, cx);
    choose(CloseWindow, cx);
    assert!(open_projects(cx).is_empty());
    let welcome = cx
        .read(|cx| cx.global::<Windows>().welcome())
        .expect("the welcome window shows when the last project closes");

    bring_to_front(welcome, cx);
    assert!(
        !is_enabled(Push, cx),
        "nothing to push without a project in front"
    );
    assert!(is_enabled(CloneRepository, cx));
}

#[gpui::test]
fn names_recent_projects_by_folder_and_place_when_they_share_a_name(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    start(&fixture, cx);
    let parent = tempfile::tempdir().unwrap();
    let parent = parent.path().canonicalize().unwrap();
    let first = parent.join("work").join("notes");
    let second = parent.join("home").join("notes");
    let others: Vec<PathBuf> = (0..RECENT_IN_MENU)
        .map(|index| parent.join(format!("project-{index}")))
        .collect();
    cx.update(|cx| {
        paralog::settings::update(cx, |settings| {
            for (index, path) in others.iter().enumerate() {
                settings.opened(path, index as i64);
            }
            settings.opened(&first, 100);
            settings.opened(&second, 200);
        })
    });
    cx.run_until_parked();
    let shown = labels(&recent(cx));
    assert_eq!(shown.len(), RECENT_IN_MENU + 2, "the most recent ones");
    assert_eq!(
        shown[0],
        format!("notes — {}", second.display()),
        "names alike tell where they are"
    );
    assert_eq!(shown[1], format!("notes — {}", first.display()));
    assert_eq!(shown[2], name_of(&others[RECENT_IN_MENU - 1]));
}

#[gpui::test]
fn project_windows_are_named_after_their_projects(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    start(&fixture, cx);
    let parent = tempfile::tempdir().unwrap();
    let projects = named_projects(parent.path());
    let (payments, mobile) = (&projects[0], &projects[1]);
    let elsewhere = parent.path().join("work");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let other_payments = &named_projects(&elsewhere)[0];
    let title = |path: &Path, cx: &mut TestAppContext| {
        cx.read(|cx| {
            cx.global::<Windows>()
                .project_title(path)
                .map(str::to_owned)
        })
        .expect("the project is open")
    };

    cx.update(|cx| windows::open_project(payments, cx)).unwrap();
    cx.update(|cx| windows::open_project(mobile, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(title(payments, cx), "payments-service");
    assert_eq!(title(mobile, cx), "mobile-app");

    cx.update(|cx| windows::open_project(other_payments, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        title(payments, cx),
        format!("payments-service — {}", payments.display()),
        "names alike tell where they are"
    );
    assert_eq!(
        title(other_payments, cx),
        format!("payments-service — {}", other_payments.display())
    );
    assert_eq!(title(mobile, cx), "mobile-app");

    let other_window = cx
        .read(|cx| cx.global::<Windows>().project_window(other_payments))
        .unwrap();
    bring_to_front(other_window, cx);
    choose(CloseWindow, cx);
    assert_eq!(
        title(payments, cx),
        "payments-service",
        "the name is its own again"
    );
}

#[gpui::test]
fn menu_commands_reach_the_project_in_front(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    fixture.commit("notes.txt", "second", "docs: add a line");
    fixture.write("notes.txt", "first\nsecond\nthird\n");
    choose_chinese(&fixture);
    let (workspace, cx) = open_workspace(&fixture, cx);
    let window = cx.update(|window, _| window.window_handle());
    bring_to_front(window, cx);

    choose(ShowConsole, cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Console
    );
    choose(ShowStashes, cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Stash
    );
    choose(ShowLocalChanges, cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Changes
    );

    choose(Find, cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Log
    );
    let filter = workspace.read_with(cx, |workspace, cx| {
        workspace.log().read(cx).text_filter().clone()
    });
    assert!(cx.update(|window, cx| filter.focus_handle(cx).is_focused(window)));

    assert!(!is_enabled(CloseTab, cx), "the log stays");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_file_history(0, "notes.txt".into(), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Page(0)
    );
    assert!(is_enabled(CloseTab, cx));
    choose(CloseTab, cx);
    assert_eq!(
        workspace.read_with(cx, |workspace, _| workspace.active_tab()),
        Tab::Log
    );

    choose(StashChanges, cx);
    assert!(
        workspace
            .read_with(cx, |workspace, _| workspace.modal_view::<StashDialog>())
            .is_some()
    );
    settle(&workspace, cx);
}

#[gpui::test]
fn tells_the_versions_of_the_app_and_of_git(cx: &mut TestAppContext) {
    let fixture = Fixture::empty();
    start(&fixture, cx);
    choose(About, cx);
    let handle = cx
        .read(|cx| cx.global::<Windows>().about())
        .expect("the about window opens");
    let about = handle.update(cx, |_, _, cx| cx.entity()).unwrap();
    let mut window = VisualTestContext::from_window(handle.into(), cx);
    wait(&mut window, |cx| {
        about.read_with(cx, |about, _| about.git() != &GitVersion::Reading)
    });
    let git = vcs::command::version(Path::new("git")).unwrap();
    assert_eq!(
        about.read_with(&window, |about, _| about.git().clone()),
        GitVersion::Found(git.clone())
    );

    click("button-about-copy", &mut window);
    assert_eq!(
        window.read_from_clipboard().and_then(|item| item.text()),
        Some(format!(
            "Paralog 版本 {}\nGit 版本 {git}",
            env!("CARGO_PKG_VERSION")
        ))
    );

    choose(About, cx);
    assert_eq!(
        cx.read(|cx| cx.global::<Windows>().about()),
        Some(handle),
        "one about window at a time"
    );
    bring_to_front(handle, cx);
    choose(CloseWindow, cx);
    assert!(cx.read(|cx| cx.global::<Windows>().about()).is_none());
}
