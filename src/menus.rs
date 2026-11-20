use std::path::PathBuf;

use gpui::{App, Global, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, Window};

use crate::i18n::t;
use crate::settings::{self, SettingsStore};
use crate::welcome::Listed;
use crate::windows::{self, OpenFolder, OpenSettings};
use crate::workspace::{
    CheckoutRevision, CloseTab, Fetch, FocusCommitMessage, ManageRemotes, NewBranch, NewTag, Pull,
    Push, Refresh, ShowBranches, ShowConsole, ShowLog, ShowStashes, ShowWorktrees, StashChanges,
    ToggleCommitPanel, UpdateProject,
};

gpui::actions!(
    paralog,
    [
        /// Shows the versions of the app and of Git.
        About,
        Quit,
        Hide,
        HideOthers,
        ShowAll,
        /// Asks for a repository to clone.
        CloneRepository,
        /// Shows the welcome window with the recent projects.
        ManageProjects,
        CloseWindow,
        Minimize,
        Zoom,
        /// Puts the cursor in the search field of the window.
        Find
    ]
);

/// Opens a project from the recent ones.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = paralog, no_json)]
pub struct OpenRecent {
    pub path: PathBuf,
}

/// How many recent projects the File menu offers.
pub const RECENT_IN_MENU: usize = 15;

/// The recent projects the menu bar offers, to build it again only when they change.
#[derive(Default)]
struct MenuBar {
    recent: Option<Vec<PathBuf>>,
}

impl Global for MenuBar {}

/// Sets up the menu bar and what its items do that no window does, building it again when
/// the recent projects change. Call after the keys are bound, for the menus to show them.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-shift-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.on_action(|_: &About, cx| windows::show_about(cx));
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &CloneRepository, cx| windows::clone_repository(cx));
    cx.on_action(|_: &ManageProjects, cx| {
        windows::show_welcome(cx);
    });
    cx.on_action(|action: &OpenRecent, cx| windows::open_or_explain(action.path.clone(), cx));
    cx.on_action(|_: &CloseWindow, cx| change_active_window(cx, Window::remove_window));
    cx.on_action(|_: &Minimize, cx| change_active_window(cx, |window| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx| change_active_window(cx, |window| window.zoom_window()));
    cx.set_global(MenuBar::default());
    rebuild(cx);
    cx.observe_global::<SettingsStore>(rebuild).detach();
}

/// Changes the window in front once the action that asked is done with it.
fn change_active_window(cx: &mut App, change: impl FnOnce(&mut Window) + 'static) {
    let Some(handle) = cx.active_window() else {
        return;
    };
    cx.defer(move |cx| {
        // The window may have closed in the meantime, leaving nothing to change.
        handle.update(cx, |_, window, _| change(window)).ok();
    });
}

/// The recent projects in the order the File menu lists them.
fn recent_projects(cx: &App) -> Vec<PathBuf> {
    settings::get(cx)
        .projects
        .iter()
        .take(RECENT_IN_MENU)
        .map(|project| project.path.clone())
        .collect()
}

fn rebuild(cx: &mut App) {
    let recent = recent_projects(cx);
    if cx.global::<MenuBar>().recent.as_ref() == Some(&recent) {
        return;
    }
    cx.set_menus(menus(&recent));
    cx.global_mut::<MenuBar>().recent = Some(recent);
}

/// The menus of the menu bar, with `recent` as the projects to open again.
fn menus(recent: &[PathBuf]) -> Vec<Menu> {
    let strings = t();
    vec![
        Menu::new(strings.app_name).items([
            MenuItem::action(strings.about_title, About),
            MenuItem::separator(),
            MenuItem::action(strings.menu_settings, OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(strings.menu_services, SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(strings.menu_hide, Hide),
            MenuItem::action(strings.menu_hide_others, HideOthers),
            MenuItem::action(strings.menu_show_all, ShowAll),
            MenuItem::separator(),
            MenuItem::action(strings.menu_quit, Quit),
        ]),
        Menu::new(strings.menu_file).items([
            MenuItem::action(strings.menu_open, OpenFolder),
            MenuItem::submenu(Menu::new(strings.menu_open_recent).items(recent_items(recent))),
            MenuItem::action(strings.menu_clone, CloneRepository),
            MenuItem::separator(),
            MenuItem::action(strings.menu_close_tab, CloseTab),
            MenuItem::action(strings.menu_close_window, CloseWindow),
        ]),
        Menu::new(strings.menu_edit).items([
            MenuItem::os_action(strings.menu_undo, ui::Undo, OsAction::Undo),
            MenuItem::os_action(strings.menu_redo, ui::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(strings.menu_cut, ui::Cut, OsAction::Cut),
            MenuItem::os_action(strings.copy, ui::Copy, OsAction::Copy),
            MenuItem::os_action(strings.menu_paste, ui::Paste, OsAction::Paste),
            MenuItem::os_action(strings.menu_select_all, ui::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action(strings.menu_find, Find),
        ]),
        Menu::new(strings.menu_view).items([
            MenuItem::action(strings.menu_commit_panel, ToggleCommitPanel),
            MenuItem::action(strings.menu_stashes, ShowStashes),
            MenuItem::separator(),
            MenuItem::action(strings.tab_log, ShowLog),
            MenuItem::action(strings.tab_console, ShowConsole),
            MenuItem::action(strings.worktrees_tab, ShowWorktrees),
            MenuItem::separator(),
            MenuItem::action(strings.refresh, Refresh),
        ]),
        Menu::new(strings.menu_git).items([
            MenuItem::action(strings.menu_commit, FocusCommitMessage),
            MenuItem::action(strings.menu_push, Push),
            MenuItem::action(strings.menu_update_project, UpdateProject),
            MenuItem::action(strings.pull_action, Pull),
            MenuItem::action(strings.fetch_action, Fetch),
            MenuItem::separator(),
            MenuItem::action(strings.menu_branches, ShowBranches),
            MenuItem::action(strings.new_branch_action, NewBranch),
            MenuItem::action(strings.new_tag_action, NewTag),
            MenuItem::action(strings.checkout_revision_action, CheckoutRevision),
            MenuItem::separator(),
            MenuItem::action(strings.stash_changes_action, StashChanges),
            MenuItem::separator(),
            MenuItem::action(strings.manage_remotes_action, ManageRemotes),
            MenuItem::action(strings.menu_clone, CloneRepository),
        ]),
        Menu::new(strings.menu_window).items([
            MenuItem::action(strings.menu_minimize, Minimize),
            MenuItem::action(strings.menu_zoom, Zoom),
        ]),
    ]
}

/// One item for each recent project, named after its folder, with where it is when another
/// project has the same name; then a way to see them all.
fn recent_items(recent: &[PathBuf]) -> Vec<MenuItem> {
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    let listed: Vec<Listed> = recent
        .iter()
        .map(|path| Listed::new(path, home.as_deref()))
        .collect();
    let mut items: Vec<MenuItem> = listed
        .iter()
        .map(|project| {
            let shared = listed
                .iter()
                .filter(|other| other.name == project.name)
                .count()
                > 1;
            let name = if shared {
                format!("{} — {}", project.name, project.location)
            } else {
                project.name.to_string()
            };
            MenuItem::action(
                name,
                OpenRecent {
                    path: project.path.clone(),
                },
            )
        })
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(MenuItem::action(t().menu_manage_projects, ManageProjects));
    items
}
