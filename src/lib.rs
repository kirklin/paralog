pub mod about;
pub mod annotate;
pub mod branches;
pub mod changes;
pub mod clone;
pub mod commands;
pub mod console;
pub mod diff;
pub mod editor;
pub mod file_history;
pub mod file_icon;
pub mod format;
pub mod history;
pub mod i18n;
pub mod log;
pub mod menus;
pub mod merge;
pub mod path_tree;
pub mod project;
pub mod protected;
pub mod remote;
pub mod revision;
pub mod settings;
pub mod stash;
pub mod text_selection;
pub mod time_zone;
pub mod welcome;
pub mod windows;
pub mod workspace;
pub mod worktrees;

use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use gpui::App;

/// Reads the settings kept in `settings_file`, then sets up fonts, colors, keys, the
/// interface language, the tracking of windows, the menu bar and the times windows show.
/// Call once before opening windows.
pub fn init(cx: &mut App, settings_file: PathBuf) {
    ui::init(cx);
    settings::init(settings_file, cx);
    about::bind_keys(cx);
    console::bind_keys(cx);
    diff::view::bind_keys(cx);
    editor::bind_keys(cx);
    changes::panel::bind_keys(cx);
    log::view::bind_keys(cx);
    history::dialogs::bind_keys(cx);
    history::rebase_dialog::bind_keys(cx);
    welcome::bind_keys(cx);
    workspace::bind_keys(cx);
    let language = settings::get(cx).language;
    i18n::set_locale(language.unwrap_or_else(i18n::system_locale));
    windows::init(cx);
    menus::init(cx);
    keep_times_current(cx);
}

/// Draws every window again as each minute begins, so that times such as "5 minutes ago"
/// move on, and every time follows the system once the computer arrives in another time
/// zone.
fn keep_times_current(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let into_minute = Utc::now().timestamp().rem_euclid(60) as u64;
            cx.background_executor()
                .timer(Duration::from_secs(60 - into_minute))
                .await;
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}
