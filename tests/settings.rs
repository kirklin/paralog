mod support;

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use gpui::{Entity, TestAppContext, VisualTestContext, px};
use paralog::branches::dialogs::ConfirmDialog;
use paralog::i18n::Locale;
use paralog::log::model::RefKind;
use paralog::remote::dialogs::UpdateProjectDialog;
use paralog::settings::dialog::{Category, GitCheck, SettingsDialog};
use paralog::settings::{
    AfterPatch, EmptyChangelist, QUIET_TIME, SavedTab, Settings, SettingsStore, UpdateMethod,
};
use paralog::workspace::{Tab, Workspace};
use support::{Fixture, click, open_changes, open_workspace, settle, wait};
use ui::{
    Accent, ActiveTheme as _, Appearance, CodeTheme, FileStatus, Menu, StatusColor, ThemeMode,
};
use vcs::graph::SortMode;

/// A repository with one commit, a branch beside `main` and a change to `notes.txt`.
fn changed() -> Fixture {
    let fixture = Fixture::empty();
    fixture.commit("notes.txt", "first", "docs: start the notes");
    fixture.git(&["branch", "topic"]);
    fixture.write("notes.txt", "first\nsecond\n");
    fixture
}

/// Held by each test that chooses the Git program, which every test of the app shares.
static GIT_PROGRAM: Mutex<()> = Mutex::new(());

fn choosing_the_git_program() -> MutexGuard<'static, ()> {
    GIT_PROGRAM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The settings as written to the fixture's settings file.
fn written(fixture: &Fixture) -> Settings {
    SettingsStore::load(fixture.settings_file())
        .expect("the settings file can be read")
        .settings()
        .clone()
}

fn root(fixture: &Fixture) -> PathBuf {
    fixture.path().canonicalize().expect("the fixture exists")
}

/// Lets the settings that wait for a quiet moment be written.
fn rest(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(QUIET_TIME);
    cx.run_until_parked();
}

fn modal<T: 'static>(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<T>> {
    workspace.read_with(cx, |workspace, _| workspace.modal_view::<T>())
}

#[gpui::test]
fn the_window_opens_the_way_it_was_left(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-tab-stash", cx);
    let state = written(&fixture).project(&root(&fixture)).cloned().unwrap();
    assert_eq!(state.layout.tab, SavedTab::Stash, "written at once");

    click("button-tab-log", cx);
    click("button-toggle-branches", cx);
    click("button-view-options", cx);
    let menu = workspace
        .read_with(cx, |workspace, cx| workspace.log().read(cx).context_menu())
        .expect("the view options are open");
    menu.update_in(cx, |menu: &mut Menu, window, cx| {
        menu.pick("按时间排序", window, cx)
    });
    cx.run_until_parked();
    let before = written(&fixture).project(&root(&fixture)).cloned().unwrap();
    assert!(before.layout.branches_open, "waits for a quiet moment");
    rest(cx);
    let state = written(&fixture).project(&root(&fixture)).cloned().unwrap();
    assert!(!state.layout.branches_open);
    assert_eq!(state.layout.sort, SortMode::Date);

    click("button-tab-changes", cx);
    click("button-changes-preview", cx);
    let state = written(&fixture).project(&root(&fixture)).cloned().unwrap();
    assert_eq!(state.layout.tab, SavedTab::Changes);
    assert!(!state.layout.diff_preview);

    let mut restarted = cx.new_app();
    let (workspace, cx) = open_workspace(&fixture, &mut restarted);
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(workspace.active_tab(), Tab::Changes);
        assert!(!workspace.commit_panel().read(cx).is_preview_open());
        let log = workspace.log().read(cx);
        assert!(!log.is_branches_open());
        assert_eq!(log.options().sort, SortMode::Date);
    });
}

#[gpui::test]
fn favorites_and_commit_messages_come_back(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_changes(&fixture, cx);
    workspace.update(cx, |workspace, cx| {
        workspace.project().update(cx, |project, cx| {
            project.toggle_favorite(RefKind::Local, "main", cx);
            project.toggle_favorite(RefKind::Local, "topic", cx);
        })
    });
    let message = workspace.read_with(cx, |workspace, cx| {
        workspace.commit_panel().read(cx).message().clone()
    });
    message.update(cx, |input, cx| {
        input.set_text("docs: add a second line", cx)
    });
    click("button-commit", cx);
    settle(&workspace, cx);
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%s"]),
        "docs: add a second line"
    );
    message.update(cx, |input, cx| input.set_text("wip: half a thought", cx));
    cx.run_until_parked();
    rest(cx);

    let state = written(&fixture).project(&root(&fixture)).cloned().unwrap();
    assert_eq!(state.messages, ["docs: add a second line"]);
    assert_eq!(state.draft, "wip: half a thought");

    let mut restarted = cx.new_app();
    let (workspace, cx) = open_workspace(&fixture, &mut restarted);
    workspace.read_with(cx, |workspace, cx| {
        let project = workspace.project().read(cx);
        assert!(project.is_favorite(RefKind::Local, "topic"));
        assert!(!project.is_favorite(RefKind::Local, "main"));
        let panel = workspace.commit_panel().read(cx);
        assert_eq!(panel.history(), ["docs: add a second line"]);
        assert_eq!(
            panel.message().read(cx).text().as_ref(),
            "wip: half a thought"
        );
    });
}

#[gpui::test]
fn the_window_keeps_where_it_was_moved(cx: &mut TestAppContext) {
    let fixture = changed();
    let (_workspace, cx) = open_workspace(&fixture, cx);
    let window = cx.windows()[0];
    cx.simulate_window_resize(window, gpui::size(gpui::px(1111.), gpui::px(777.)));
    cx.run_until_parked();
    rest(cx);
    let saved = written(&fixture)
        .project(&root(&fixture))
        .and_then(|state| state.window)
        .expect("the window was kept");
    assert_eq!((saved.width, saved.height), (1111., 777.));
}

#[gpui::test]
fn updating_the_project_remembers_the_way_for_the_project(cx: &mut TestAppContext) {
    let (fixture, _origin) = Fixture::with_origin();
    let (workspace, cx) = open_workspace(&fixture, cx);
    click("button-update-project", cx);
    let dialog = modal::<UpdateProjectDialog>(&workspace, cx).expect("updating asks how");
    dialog.update(cx, |dialog, cx| {
        dialog.set_rebase(true, cx);
        dialog.set_remember(true, cx);
    });
    click("button-update-confirm", cx);
    settle(&workspace, cx);
    let state = written(&fixture).project(&root(&fixture)).cloned().unwrap();
    assert_eq!(state.update, Some(UpdateMethod::Rebase));

    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");
    dialog.update(cx, |dialog, cx| {
        dialog.select(Category::Git, cx);
        dialog.set_update(None, cx);
    });
    click("button-settings-confirm", cx);
    assert!(modal::<SettingsDialog>(&workspace, cx).is_none());
    click("button-update-project", cx);
    assert!(
        modal::<UpdateProjectDialog>(&workspace, cx).is_some(),
        "asks again once the settings say so"
    );
}

#[gpui::test]
fn the_settings_apply_the_theme_and_check_the_git_program(cx: &mut TestAppContext) {
    let _program = choosing_the_git_program();
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");
    assert!(cx.update(|_, cx| !dialog.read(cx).is_changed(cx)));

    dialog.update(cx, |dialog, cx| dialog.set_theme(ThemeMode::Dark, cx));
    click("button-settings-apply", cx);
    assert_eq!(written(&fixture).theme, ThemeMode::Dark);
    assert_eq!(cx.update(|_, cx| cx.theme().appearance), Appearance::Dark);
    assert!(
        modal::<SettingsDialog>(&workspace, cx).is_some(),
        "stays open"
    );

    click("settings-category-git", cx);
    let input = dialog.read_with(cx, |dialog, _| dialog.git_input().clone());
    input.update(cx, |input, cx| input.set_text("/nowhere/git", cx));
    click("button-settings-test-git", cx);
    wait(cx, |cx| {
        dialog.read_with(cx, |dialog, _| {
            matches!(dialog.check(), GitCheck::Failed(_))
        })
    });
    click("button-settings-confirm", cx);
    assert_eq!(
        dialog.read_with(cx, |dialog, _| dialog.problem().cloned()),
        Some("找不到“/nowhere/git”".into())
    );
    assert_eq!(written(&fixture).git, None, "nothing written");

    let git = git_on_the_search_path();
    input.update(cx, |input, cx| {
        input.set_text(git.display().to_string(), cx)
    });
    click("button-settings-test-git", cx);
    wait(cx, |cx| {
        dialog.read_with(cx, |dialog, _| matches!(dialog.check(), GitCheck::Found(_)))
    });
    click("button-settings-confirm", cx);
    assert!(modal::<SettingsDialog>(&workspace, cx).is_none());
    assert_eq!(written(&fixture).git, Some(git.clone()));
    assert_eq!(vcs::command::program(), git);
    vcs::command::set_program(None);
}

#[gpui::test]
fn the_settings_pick_the_main_color_and_how_code_looks(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let standard = cx.update(|_, cx| cx.theme().clone());
    assert_eq!(standard.mono_font.as_ref(), "Kirk Mono");
    assert_eq!(standard.code_font_size, px(13.));

    cx.simulate_keystrokes("cmd-,");
    assert!(
        modal::<SettingsDialog>(&workspace, cx).is_some(),
        "the settings open"
    );
    click("settings-accent-1", cx);
    click("button-settings-cancel", cx);
    assert_eq!(
        written(&fixture).accent,
        Accent::Ink,
        "cancelling keeps the color"
    );
    assert_eq!(cx.update(|_, cx| cx.theme().primary), standard.primary);

    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open again");
    click("settings-accent-2", cx);
    click("settings-category-code", cx);
    click("radio-settings-code-theme-3", cx);
    click("button-settings-code-size-larger", cx);
    click("button-settings-code-size-larger", cx);
    assert!(cx.update(|_, cx| dialog.read(cx).is_changed(cx)));
    click("button-settings-apply", cx);

    let settings = written(&fixture);
    assert_eq!(
        (
            settings.accent,
            settings.code_theme,
            settings.code_font_size
        ),
        (Accent::Purple, CodeTheme::Solarized, 15.)
    );
    let theme = cx.update(|_, cx| cx.theme().clone());
    let solarized = CodeTheme::Solarized.palette(theme.appearance);
    assert_eq!(theme.look.accent, Accent::Purple);
    assert_ne!(
        theme.primary, standard.primary,
        "the main buttons take the color"
    );
    assert_eq!(theme.accent, theme.primary);
    assert_eq!(theme.code_background, solarized.background);
    assert_eq!(theme.syntax, solarized.syntax);
    assert_eq!(theme.code_font_size, px(15.));
    assert_eq!(theme.code_line_height, px(23.));
    assert_eq!(theme.panel, standard.panel, "the rest of the window stays");
}

#[gpui::test]
fn a_new_language_offers_a_restart_that_reopens_the_projects(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");
    dialog.update(cx, |dialog, cx| dialog.set_language(Some(Locale::En), cx));
    click("button-settings-confirm", cx);
    assert_eq!(written(&fixture).language, Some(Locale::En));
    assert!(
        modal::<ConfirmDialog>(&workspace, cx).is_some(),
        "asks whether to restart"
    );
    let mut restart = cx.expect_restart();
    click("button-confirm-accept", cx);
    assert!(written(&fixture).reopen_once);
    assert!(
        matches!(restart.try_recv(), Ok(Some(_))),
        "the app restarts"
    );
}

#[gpui::test]
fn file_statuses_take_the_colors_picked_for_them(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let standard = cx.update(|_, cx| cx.theme().clone());
    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");
    click("settings-category-file-colors", cx);
    click("settings-status-modified", cx);
    let picker = dialog.read_with(cx, |dialog, _| dialog.color_picker().clone());
    let code = picker.read_with(cx, |picker, _| picker.code().clone());
    code.update_in(cx, |input, window, cx| input.replace("#70AEFF", window, cx));
    cx.run_until_parked();
    let appearance = standard.appearance;
    let chosen = dialog.read_with(cx, |dialog, _| {
        dialog.file_colors().chosen(appearance).clone()
    });
    assert_eq!(
        chosen.get(&FileStatus::Modified),
        Some(&StatusColor::Custom(0x70aeff))
    );

    // Dragging on the square of shades picks a color too.
    click("settings-status-added", cx);
    let square = cx.debug_bounds("color-square").expect("the picker shows");
    cx.simulate_click(square.center(), gpui::Modifiers::none());
    let added = dialog.read_with(cx, |dialog, _| {
        dialog
            .file_colors()
            .chosen(appearance)
            .get(&FileStatus::Added)
            .copied()
    });
    assert!(matches!(added, Some(StatusColor::Custom(_))), "{added:?}");
    click("button-settings-status-restore", cx);

    click("settings-status-ignored", cx);
    click("checkbox-settings-status-colored", cx);
    click("button-settings-confirm", cx);

    let written = written(&fixture).file_colors;
    let chosen = written.chosen(appearance);
    assert_eq!(chosen.len(), 2, "{chosen:?}");
    assert_eq!(chosen.get(&FileStatus::Ignored), Some(&StatusColor::Plain));
    let theme = cx.update(|_, cx| cx.theme().clone());
    assert_eq!(theme.git_modified, gpui::rgb(0x70aeff).into());
    assert_eq!(theme.git_ignored, theme.text);
    assert_eq!(theme.git_added, standard.git_added, "restored");
}

#[gpui::test]
fn a_git_program_of_the_project_alone_asks_what_becomes_of_it_when_left(cx: &mut TestAppContext) {
    let _program = choosing_the_git_program();
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    let git = git_on_the_search_path();
    let root = root(&fixture);

    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");
    click("settings-category-git", cx);
    click("checkbox-settings-git-for-project", cx);
    let input = dialog.read_with(cx, |dialog, _| dialog.git_input().clone());
    input.update(cx, |input, cx| {
        input.set_text(git.display().to_string(), cx)
    });
    click("button-settings-confirm", cx);
    let settings = written(&fixture);
    assert_eq!(settings.git, None, "every other project keeps its program");
    assert_eq!(settings.project(&root).unwrap().git, Some(git.clone()));
    assert_eq!(vcs::command::program_for(&root), git);

    // Left, the program of the project asks whether every project takes it.
    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open again");
    click("settings-category-git", cx);
    assert!(dialog.read_with(cx, |dialog, _| dialog.is_git_for_project()));
    click("checkbox-settings-git-for-project", cx);
    assert!(cx.debug_bounds("settings-project-git-question").is_some());
    click("button-settings-project-git-global", cx);
    click("button-settings-confirm", cx);
    let settings = written(&fixture);
    assert_eq!(settings.git, Some(git.clone()));
    assert_eq!(settings.project(&root).unwrap().git, None);
    vcs::command::set_program(None);
}

#[gpui::test]
fn the_questions_follow_the_confirmation_page(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");

    click("settings-category-confirmation", cx);
    // Updating asks how by default; unticked, it merges.
    click("checkbox-settings-update-options", cx);
    click("checkbox-settings-confirm-drop", cx);
    click("radio-settings-patch-reveal", cx);
    assert!(cx.update(|_, cx| dialog.read(cx).is_changed(cx)));
    click("button-settings-confirm", cx);

    let written = written(&fixture);
    assert!(!written.confirm.drop_commits);
    assert_eq!(written.confirm.after_patch, AfterPatch::Reveal);
    let state = written.project(&root(&fixture)).cloned().unwrap();
    assert_eq!(state.update, Some(UpdateMethod::Merge));
}

#[gpui::test]
fn the_changelists_follow_their_page(cx: &mut TestAppContext) {
    let fixture = changed();
    let (workspace, cx) = open_workspace(&fixture, cx);
    cx.simulate_keystrokes("cmd-,");
    let dialog = modal::<SettingsDialog>(&workspace, cx).expect("the settings open");

    click("settings-category-changelists", cx);
    click("checkbox-settings-auto-changelists", cx);
    click("radio-settings-empty-remove", cx);
    assert!(cx.update(|_, cx| dialog.read(cx).is_changed(cx)));
    click("button-settings-confirm", cx);

    let written = written(&fixture);
    assert!(written.changelists.create_automatically);
    let state = written.project(&root(&fixture)).cloned().unwrap();
    assert_eq!(state.empty_changelist, EmptyChangelist::Remove);
}

/// Where `git` is found on the search path.
fn git_on_the_search_path() -> PathBuf {
    let output = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("the shell runs");
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
}
