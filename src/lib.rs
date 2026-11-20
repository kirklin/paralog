pub mod branches;
pub mod changes;
pub mod commands;
pub mod console;
pub mod diff;
pub mod editor;
pub mod file_icon;
pub mod format;
pub mod history;
pub mod i18n;
pub mod log;
pub mod merge;
pub mod path_tree;
pub mod project;
pub mod remote;
pub mod stash;
pub mod workspace;

use gpui::App;

/// Sets up fonts, colors, keys and the interface language. Call once before opening windows.
pub fn init(cx: &mut App) {
    ui::init(cx);
    diff::view::bind_keys(cx);
    editor::bind_keys(cx);
    changes::panel::bind_keys(cx);
    log::view::bind_keys(cx);
    history::dialogs::bind_keys(cx);
    history::rebase_dialog::bind_keys(cx);
    workspace::bind_keys(cx);
    i18n::set_locale(i18n::system_locale());
}
