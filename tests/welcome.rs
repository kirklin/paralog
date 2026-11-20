mod support;

use std::path::PathBuf;

use gpui::{Entity, TestAppContext, VisualTestContext, WindowHandle, px};
use paralog::settings::{Settings, SettingsStore};
use paralog::welcome::{Checkout, Page, Welcome};
use paralog::windows::{self, Windows};
use support::{Fixture, click, hermetic_git, named_projects, wait};
use tempfile::TempDir;
use ui::{Accent, ActiveTheme as _, Appearance, CodeTheme, Menu, ThemeMode};

/// An app keeping its settings in a folder of its own, with Chinese text.
struct App {
    settings: TempDir,
}

impl App {
    fn start(cx: &mut TestAppContext) -> Self {
        let app = Self {
            settings: tempfile::tempdir().expect("a temporary folder can be created"),
        };
        app.init(cx);
        app
    }

    /// Starts `cx` as the app on the same settings, as after quitting and starting again.
    fn init(&self, cx: &mut TestAppContext) {
        hermetic_git();
        let file = self.file();
        cx.update(|cx| paralog::init(cx, file));
        paralog::i18n::set_locale(paralog::i18n::Locale::ZhCn);
    }

    fn file(&self) -> PathBuf {
        self.settings.path().join("settings.json")
    }

    fn written(&self) -> Settings {
        SettingsStore::load(self.file())
            .expect("the settings file can be read")
            .settings()
            .clone()
    }
}

/// Lists `projects` as opened in that order, the first most recently.
fn remember(projects: &[PathBuf], cx: &mut TestAppContext) {
    cx.update(|cx| {
        paralog::settings::update(cx, |settings| {
            for (index, path) in projects.iter().enumerate().rev() {
                settings.opened(path, 1_000 + (projects.len() - index) as i64);
            }
        })
    });
}

fn welcome_window(cx: &mut TestAppContext) -> WindowHandle<Welcome> {
    cx.read(|cx| cx.global::<Windows>().welcome())
        .expect("the welcome window is open")
}

/// The welcome window, with the branches of the listed projects read.
fn show_welcome(cx: &mut TestAppContext) -> (Entity<Welcome>, VisualTestContext) {
    let handle = cx.update(windows::show_welcome);
    let welcome = handle
        .update(cx, |_, _, cx| cx.entity())
        .expect("the welcome window is open");
    let mut window = VisualTestContext::from_window(handle.into(), cx);
    wait(&mut window, |cx| {
        welcome.read_with(cx, |welcome, _| {
            welcome
                .shown()
                .iter()
                .filter(|listed| listed.exists)
                .all(|listed| welcome.checkout(&listed.path).is_some())
        })
    });
    (welcome, window)
}

fn names(welcome: &Entity<Welcome>, cx: &mut VisualTestContext) -> Vec<String> {
    welcome.read_with(cx, |welcome, _| {
        welcome
            .shown()
            .iter()
            .map(|listed| listed.name.to_string())
            .collect()
    })
}

fn open_projects(cx: &mut TestAppContext) -> Vec<PathBuf> {
    cx.read(|cx| cx.global::<Windows>().projects())
}

fn has_welcome(cx: &mut TestAppContext) -> bool {
    cx.read(|cx| cx.global::<Windows>().welcome().is_some())
}

fn search(welcome: &Entity<Welcome>, text: &str, cx: &mut VisualTestContext) {
    let input = welcome.read_with(cx, |welcome, _| welcome.search().clone());
    input.update_in(cx, |input, window, cx| input.replace(text, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn lists_the_recent_projects_with_their_branches(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let parent = tempfile::tempdir().unwrap();
    let projects = named_projects(parent.path());
    remember(&projects, cx);
    let (welcome, mut window) = show_welcome(cx);
    let window = &mut window;
    assert_eq!(
        names(&welcome, window),
        [
            "payments-service",
            "mobile-app",
            "官网改版",
            "design-tokens",
            "services",
            "old-prototype"
        ]
    );
    welcome.read_with(window, |welcome, _| {
        let checkout = |index: usize| welcome.checkout(&projects[index]).cloned();
        assert_eq!(
            checkout(1),
            Some(Checkout::Branch("feat/onboarding".into()))
        );
        assert_eq!(
            checkout(3),
            Some(Checkout::Branch("fix/dark-colors".into()))
        );
        assert_eq!(
            checkout(4),
            Some(Checkout::Nothing),
            "two repositories inside"
        );
        assert_eq!(checkout(5), None, "the folder is gone");
        assert!(!welcome.shown()[5].exists);
    });

    search(&welcome, "TOKENS", window);
    assert_eq!(names(&welcome, window), ["design-tokens"]);
    search(&welcome, "官网", window);
    assert_eq!(names(&welcome, window), ["官网改版"]);
    search(&welcome, "nothing like it", window);
    assert!(names(&welcome, window).is_empty());

    search(&welcome, "", window);
    window.simulate_keystrokes("down down");
    assert_eq!(
        welcome.read_with(window, |welcome, _| welcome.selected()),
        Some(2)
    );
    window.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(open_projects(cx), [projects[2].clone()]);
    assert!(!has_welcome(cx), "the welcome window closes");
    assert_eq!(
        app.written().projects[0].path,
        projects[2],
        "listed first now"
    );
}

#[gpui::test]
fn takes_projects_off_the_list_after_asking(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let parent = tempfile::tempdir().unwrap();
    let projects = named_projects(parent.path());
    remember(&projects, cx);
    let (welcome, mut window) = show_welcome(cx);
    let window = &mut window;

    click("welcome-project-5", window);
    let asked = welcome.read_with(window, |welcome, _| {
        welcome
            .modal_view::<paralog::branches::dialogs::ConfirmDialog>()
            .is_some()
    });
    assert!(asked, "a folder that is gone can only be removed");
    click("button-confirm-accept", window);
    assert_eq!(names(&welcome, window).len(), 5);
    assert!(app.written().project(&projects[5]).is_none());

    welcome.update_in(window, |welcome, window, cx| {
        welcome.open_menu(1, gpui::point(gpui::px(300.), gpui::px(120.)), window, cx)
    });
    let menu = welcome
        .read_with(window, |welcome, _| welcome.popup_view::<Menu>())
        .expect("the menu opens");
    menu.update_in(window, |menu, window, cx| menu.pick("复制路径", window, cx));
    assert_eq!(
        window.read_from_clipboard().and_then(|item| item.text()),
        Some(projects[1].display().to_string())
    );

    welcome.update_in(window, |welcome, window, cx| {
        welcome.open_menu(1, gpui::point(gpui::px(300.), gpui::px(120.)), window, cx)
    });
    let menu = welcome
        .read_with(window, |welcome, _| welcome.popup_view::<Menu>())
        .expect("the menu opens");
    menu.update_in(window, |menu, window, cx| {
        menu.pick("从列表中移除...", window, cx)
    });
    window.run_until_parked();
    click("button-confirm-accept", window);
    assert_eq!(
        names(&welcome, window),
        ["payments-service", "官网改版", "design-tokens", "services"]
    );
    assert!(projects[1].exists(), "the folder stays");
}

#[gpui::test]
fn a_folder_without_a_repository_gets_one(cx: &mut TestAppContext) {
    let _app = App::start(cx);
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().canonicalize().unwrap().join("notes");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("todo.md"), "- buy milk\n").unwrap();

    cx.update(windows::choose_folder);
    let chosen = folder.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    cx.run_until_parked();
    let handle = welcome_window(cx);
    let welcome = handle.update(cx, |_, _, cx| cx.entity()).unwrap();
    let mut window = VisualTestContext::from_window(handle.into(), cx);
    let asked = welcome.read_with(&window, |welcome, _| {
        welcome
            .modal_view::<paralog::branches::dialogs::ConfirmDialog>()
            .is_some()
    });
    assert!(asked, "offers to create a repository");
    click("button-confirm-accept", &mut window);
    wait(&mut window, |cx| {
        !cx.read(|cx| cx.global::<Windows>().projects()).is_empty()
    });
    assert!(folder.join(".git").is_dir());
    assert_eq!(open_projects(cx), [folder]);
}

#[gpui::test]
fn the_welcome_window_comes_back_and_quitting_keeps_the_open_projects(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let root = fixture.path().canonicalize().unwrap();

    cx.update(|cx| windows::start(vec![fixture.path().to_path_buf()], cx));
    cx.run_until_parked();
    assert_eq!(open_projects(cx), std::slice::from_ref(&root));
    assert!(!has_welcome(cx));

    let project = cx
        .read(|cx| cx.global::<Windows>().project_window(&root))
        .unwrap();
    project
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(open_projects(cx).is_empty());
    assert!(
        has_welcome(cx),
        "the welcome window shows when the last project closes"
    );

    cx.update(|cx| windows::open_project(&root, cx)).unwrap();
    cx.run_until_parked();
    assert!(!has_welcome(cx));
    cx.quit();
    assert_eq!(app.written().open_projects, std::slice::from_ref(&root));

    let mut started = cx.new_app();
    app.init(&mut started);
    started.update(|cx| windows::start(Vec::new(), cx));
    started.run_until_parked();
    assert_eq!(open_projects(&mut started), [root], "opened again");

    let mut without = started.new_app();
    started.quit();
    app.init(&mut without);
    without.update(|cx| paralog::settings::update(cx, |settings| settings.reopen_projects = false));
    without.update(|cx| windows::start(Vec::new(), cx));
    without.run_until_parked();
    assert!(open_projects(&mut without).is_empty());
    assert!(has_welcome(&mut without));
    without.quit();
}

#[gpui::test]
fn customize_changes_the_theme_at_once(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let (welcome, mut window) = show_welcome(cx);
    let window = &mut window;
    click("welcome-page-customize", window);
    assert_eq!(
        welcome.read_with(window, |welcome, _| welcome.page()),
        Page::Customize
    );
    click("radio-welcome-theme-dark", window);
    assert_eq!(app.written().theme, ThemeMode::Dark);
    assert_eq!(
        window.update(|_, cx| cx.theme().appearance),
        Appearance::Dark
    );
    click("radio-welcome-theme-light", window);
    assert_eq!(
        window.update(|_, cx| cx.theme().appearance),
        Appearance::Light
    );

    click("welcome-accent-5", window);
    click("radio-welcome-code-theme-2", window);
    click("button-welcome-code-size-smaller", window);
    let written = app.written();
    assert_eq!(
        (written.accent, written.code_theme, written.code_font_size),
        (Accent::Green, CodeTheme::One, 12.)
    );
    let theme = window.update(|_, cx| cx.theme().clone());
    assert_eq!(
        (
            theme.look.accent,
            theme.look.code_theme,
            theme.code_font_size
        ),
        (Accent::Green, CodeTheme::One, px(12.)),
        "at once"
    );
}

/// A repository named `shop.git` on a stand-in server, with one commit, and the folder clones
/// go into.
struct Server {
    _dir: TempDir,
    _fixture: Fixture,
    url: String,
    clones: PathBuf,
}

fn server() -> Server {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let bare = base.join("shop.git");
    fixture.git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
    fixture.git(&["push", "-q", bare.to_str().unwrap(), "main"]);
    let clones = base.join("clones");
    std::fs::create_dir(&clones).unwrap();
    Server {
        _dir: dir,
        _fixture: fixture,
        url: bare.display().to_string(),
        clones,
    }
}

fn clone_dialog(
    welcome: &Entity<Welcome>,
    cx: &mut VisualTestContext,
) -> Entity<paralog::clone::CloneDialog> {
    welcome.update_in(cx, |welcome, window, cx| {
        welcome.open_clone_dialog(window, cx)
    });
    welcome
        .read_with(cx, |welcome, _| {
            welcome.modal_view::<paralog::clone::CloneDialog>()
        })
        .expect("the clone dialog is open")
}

#[gpui::test]
fn clones_a_repository_into_a_folder_named_after_it_and_opens_it(cx: &mut TestAppContext) {
    let app = App::start(cx);
    let server = server();
    let clones = server.clones.clone();
    cx.update(|cx| paralog::settings::update(cx, |settings| settings.clone_folder = Some(clones)));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(server.url.clone()));
    let (welcome, mut window) = show_welcome(cx);
    let window = &mut window;

    let dialog = clone_dialog(&welcome, window);
    let (url, folder) = dialog.read_with(window, |dialog, cx| {
        (
            dialog.url().read(cx).text().to_string(),
            dialog.folder().read(cx).text().to_string(),
        )
    });
    assert_eq!(url, server.url, "the copied address comes in");
    let target = server.clones.join("shop");
    assert_eq!(PathBuf::from(folder), target);
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("note.txt"), "here first").unwrap();
    assert_eq!(
        dialog.read_with(window, |dialog, cx| dialog.problem(cx)),
        Some(format!("文件夹“{}”已存在且不是空的", target.display()).into())
    );
    std::fs::remove_dir_all(&target).unwrap();

    click("button-clone-confirm", window);
    cx.run_until_parked();
    assert!(target.join(".git").is_dir());
    assert_eq!(open_projects(cx), std::slice::from_ref(&target));
    assert!(
        !has_welcome(cx),
        "the welcome window gives way to the project"
    );
    assert_eq!(app.written().clone_folder, Some(server.clones.clone()));
}

#[gpui::test]
fn tells_when_a_clone_fails_and_stops_one_when_asked(cx: &mut TestAppContext) {
    let _app = App::start(cx);
    let server = server();
    let (welcome, mut window) = show_welcome(cx);
    let window = &mut window;

    let missing = server.clones.join("missing");
    welcome.update_in(window, |welcome, window, cx| {
        welcome.start_clone(
            "/nowhere/missing.git".to_owned(),
            missing.clone(),
            window,
            cx,
        )
    });
    window.run_until_parked();
    let titles = welcome.read_with(window, |welcome, cx| welcome.toasts().read(cx).titles());
    assert!(titles.contains(&"无法克隆 missing".into()));
    assert!(!missing.exists());

    let stopped = server.clones.join("stopped");
    welcome.update_in(window, |welcome, window, cx| {
        welcome.start_clone(server.url.clone(), stopped.clone(), window, cx);
        assert!(welcome.clone_progress().is_some());
        welcome.cancel_clone(cx);
    });
    window.run_until_parked();
    let titles = welcome.read_with(window, |welcome, cx| welcome.toasts().read(cx).titles());
    assert!(titles.contains(&"已取消克隆".into()));
    assert!(!stopped.exists(), "a stopped clone leaves no folder behind");
    assert!(welcome.read_with(window, |welcome, _| welcome.clone_progress().is_none()));
}
