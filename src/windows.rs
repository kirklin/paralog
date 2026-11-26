use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Bounds, Global, KeyBinding, PathPromptOptions,
    Pixels, SharedString, TitlebarOptions, WindowBounds, WindowHandle, WindowId, WindowOptions,
    point, px, size,
};

use crate::about::About;
use crate::i18n::t;
use crate::project::Project;
use crate::settings;
use crate::welcome::{Listed, Welcome};
use crate::workspace::Workspace;

gpui::actions!(
    paralog,
    [
        /// Asks for a folder and opens its project.
        OpenFolder,
        OpenSettings
    ]
);

/// The windows the app has open: one for each project, and the welcome window while no
/// project is open.
#[derive(Default)]
pub struct Windows {
    projects: Vec<ProjectWindow>,
    welcome: Option<WindowHandle<Welcome>>,
    about: Option<WindowHandle<About>>,
    quitting: bool,
}

/// The window of a project, and what the system lists it as.
struct ProjectWindow {
    root: PathBuf,
    handle: WindowHandle<Workspace>,
    title: String,
}

impl Global for Windows {}

impl Windows {
    /// The folders of the open projects, in the order their windows opened.
    pub fn projects(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .map(|project| project.root.clone())
            .collect()
    }

    pub fn project_window(&self, root: &Path) -> Option<WindowHandle<Workspace>> {
        self.projects
            .iter()
            .find(|project| project.root == root)
            .map(|project| project.handle)
    }

    /// What the window of the project in `root` is called, in the Window menu and wherever
    /// else the system lists windows.
    pub fn project_title(&self, root: &Path) -> Option<&str> {
        self.projects
            .iter()
            .find(|project| project.root == root)
            .map(|project| project.title.as_str())
    }

    pub fn welcome(&self) -> Option<WindowHandle<Welcome>> {
        self.welcome
    }

    pub fn about(&self) -> Option<WindowHandle<About>> {
        self.about
    }
}

/// Keeps track of the windows: the welcome window comes back when the last project closes,
/// the app quits when the welcome window closes, and quitting keeps the projects that were
/// open for the next start.
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.bind_keys([KeyBinding::new("cmd-o", OpenFolder, None)]);
    cx.on_action(|_: &OpenFolder, cx| choose_folder(cx));
    cx.on_window_closed(closed).detach();
    cx.on_app_quit(|cx| {
        quitting(cx);
        async {}
    })
    .detach();
}

/// Opens the folders the app was started with; without any, the projects open when it last
/// quit, as the settings ask. The welcome window shows when no project opens, telling why a
/// folder asked for could not be opened.
pub fn start(folders: Vec<PathBuf>, cx: &mut App) {
    let folders = if folders.is_empty() {
        let settings = settings::get(cx);
        if settings.reopen_projects || settings.reopen_once {
            settings
                .open_projects
                .iter()
                .filter(|path| path.is_dir())
                .cloned()
                .collect()
        } else {
            Vec::new()
        }
    } else {
        folders
    };
    settings::update(cx, |settings| settings.reopen_once = false);
    for folder in folders {
        open_or_explain(folder, cx);
    }
    if cx.global::<Windows>().projects.is_empty() {
        show_welcome(cx);
    }
}

/// Opens the project in `folder` in a window of its own, where it was last time, or brings
/// its window to the front when it is open already. The welcome window closes.
pub fn open_project(folder: &Path, cx: &mut App) -> Result<WindowHandle<Workspace>> {
    let root = folder
        .canonicalize()
        .with_context(|| format!("{} can be found", folder.display()))?;
    if let Some(handle) = cx.global::<Windows>().project_window(&root) {
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        });
        close_welcome(cx);
        return Ok(handle);
    }
    let project = Project::open(&root, cx)?;
    settings::update(cx, |settings| settings.opened(&root, settings::now()));
    let bounds = match settings::project(cx, &root).window {
        Some(saved) if is_on_screen(saved.area(), cx) => saved.bounds(),
        _ => WindowBounds::Windowed(default_bounds(cx)),
    };
    let title = project.read(cx).name().to_owned();
    let handle = cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(title.clone())),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(13.))),
            }),
            window_min_size: Some(size(px(720.), px(480.))),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Workspace::new(project, window, cx)),
    )?;
    cx.update_global(|windows: &mut Windows, _| {
        windows.projects.push(ProjectWindow {
            root,
            handle,
            title,
        })
    });
    name_project_windows(cx);
    close_welcome(cx);
    Ok(handle)
}

/// What the projects in `paths` are called where they are listed together: the name of each
/// one's folder, followed by where the folder is when another of them has the same name.
pub fn project_names(paths: &[PathBuf], home: Option<&Path>) -> Vec<String> {
    let listed: Vec<Listed> = paths.iter().map(|path| Listed::new(path, home)).collect();
    listed
        .iter()
        .map(|project| {
            let shared = listed
                .iter()
                .filter(|other| other.name == project.name)
                .count()
                > 1;
            if shared {
                format!("{} — {}", project.name, project.location)
            } else {
                project.name.to_string()
            }
        })
        .collect()
}

/// Names every project window by [`project_names`] of the open projects, once the window
/// that asked is done, as opening or closing a project may add or remove a name another
/// open project shares.
fn name_project_windows(cx: &mut App) {
    cx.defer(|cx| {
        let roots = cx.global::<Windows>().projects();
        let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
        let titles = project_names(&roots, home.as_deref());
        let projects: Vec<(WindowHandle<Workspace>, String)> =
            cx.update_global(|windows: &mut Windows, _| {
                windows
                    .projects
                    .iter_mut()
                    .zip(titles)
                    .filter(|(project, title)| project.title != *title)
                    .map(|(project, title)| {
                        project.title = title.clone();
                        (project.handle, title)
                    })
                    .collect()
            });
        for (handle, title) in projects {
            handle
                .update(cx, |_, window, _| window.set_window_title(&title))
                .expect("the project window is open");
        }
    });
}

/// Asks the system for a folder and opens its project. When it can't be opened, the welcome
/// window tells why, offering to create a repository in a folder without one.
pub fn choose_folder(cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(t().open_project.into()),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = chosen.await else {
            return;
        };
        let Some(folder) = paths.into_iter().next() else {
            return;
        };
        cx.update(|cx| open_or_explain(folder, cx));
    })
    .detach();
}

/// Opens the project in `folder`, or shows in the welcome window why it can't.
pub fn open_or_explain(folder: PathBuf, cx: &mut App) {
    if let Err(error) = open_project(&folder, cx) {
        let welcome = show_welcome(cx);
        cx.defer(move |cx| {
            welcome
                .update(cx, |welcome, window, cx| {
                    welcome.show_open_error(folder, error, window, cx)
                })
                .expect("the welcome window is open");
        });
    }
}

/// Asks in the welcome window for a repository to clone.
pub fn clone_repository(cx: &mut App) {
    let welcome = show_welcome(cx);
    cx.defer(move |cx| {
        welcome
            .update(cx, |welcome, window, cx| {
                welcome.open_clone_dialog(window, cx)
            })
            .expect("the welcome window is open");
    });
}

/// Shows the welcome window, opening it when it is not open.
pub fn show_welcome(cx: &mut App) -> WindowHandle<Welcome> {
    if let Some(handle) = cx.global::<Windows>().welcome {
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        });
        return handle;
    }
    let bounds = Bounds::centered(None, size(px(820.), px(560.)), cx);
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from(t().welcome_title)),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(13.))),
                }),
                window_min_size: Some(size(px(640.), px(420.))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Welcome::new(window, cx)),
        )
        .expect("the welcome window opens");
    cx.update_global(|windows: &mut Windows, _| windows.welcome = Some(handle));
    handle
}

/// Shows the window with the versions of the app and of Git, bringing it to the front when
/// it is open.
pub fn show_about(cx: &mut App) {
    if let Some(handle) = cx.global::<Windows>().about {
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        });
        return;
    }
    let bounds = Bounds::centered(None, size(px(340.), px(300.)), cx);
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from(t().about_title)),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(13.))),
                }),
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| About::new(window, cx)),
        )
        .expect("the about window opens");
    cx.update_global(|windows: &mut Windows, _| windows.about = Some(handle));
}

/// Shows the welcome window when the app has no window, as when its icon is clicked after
/// every window closed.
pub fn reopen(cx: &mut App) {
    if cx.windows().is_empty() {
        show_welcome(cx);
    }
}

/// Quits and starts the app again with the same projects open.
pub fn restart(cx: &mut App) {
    settings::update(cx, |settings| settings.reopen_once = true);
    cx.restart();
}

fn close_welcome(cx: &mut App) {
    let welcome = cx.update_global(|windows: &mut Windows, _| windows.welcome.take());
    if let Some(handle) = welcome {
        // The welcome window may be the one asking for the project, busy until it returns.
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        });
    }
}

fn closed(cx: &mut App, id: WindowId) {
    let (project_closed, welcome_closed, none_left) =
        cx.update_global(|windows: &mut Windows, _| {
            let before = windows.projects.len();
            windows
                .projects
                .retain(|project| project.handle.window_id() != id);
            let welcome_closed = windows
                .welcome
                .is_some_and(|handle| handle.window_id() == id);
            if welcome_closed {
                windows.welcome = None;
            }
            if windows.about.is_some_and(|handle| handle.window_id() == id) {
                windows.about = None;
            }
            (
                windows.projects.len() < before,
                welcome_closed,
                windows.projects.is_empty() && windows.welcome.is_none() && !windows.quitting,
            )
        });
    if !none_left {
        if project_closed {
            name_project_windows(cx);
        }
        return;
    }
    if project_closed {
        cx.defer(|cx| {
            show_welcome(cx);
        });
    } else if welcome_closed {
        cx.quit();
    }
}

fn quitting(cx: &mut App) {
    let open = cx.update_global(|windows: &mut Windows, _| {
        windows.quitting = true;
        windows.projects()
    });
    settings::update(cx, |settings| settings.open_projects = open);
}

/// Whether enough of `area` is on one of the screens to grab its title bar.
fn is_on_screen(area: Bounds<Pixels>, cx: &App) -> bool {
    cx.displays().iter().any(|display| {
        let shared = display.bounds().intersect(&area);
        shared.size.width >= px(160.) && shared.size.height >= px(60.)
    })
}

/// A window as large as the log likes, within the screen, in its middle.
fn default_bounds(cx: &App) -> Bounds<Pixels> {
    let wanted = size(px(1440.), px(900.));
    let window_size = match cx.primary_display() {
        Some(display) => {
            let screen = display.bounds().size;
            size(
                wanted.width.min(screen.width * 0.92),
                wanted.height.min(screen.height * 0.9),
            )
        }
        None => wanted,
    };
    Bounds::centered(None, window_size, cx)
}
