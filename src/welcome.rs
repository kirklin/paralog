use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, ClipboardItem, Context, Entity,
    FocusHandle, Focusable, FontWeight, Image, ImageFormat, IntoElement, KeyBinding, KeyContext,
    MouseButton, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription, Task,
    UniformListScrollHandle, Window, div, img, prelude::*, pulsating_between, px, uniform_list,
};
use rustc_hash::FxHashMap;
use ui::{
    ActiveTheme, Button, Icon, IconName, InputField, Menu, Modal, Popup, Radio, TextInput,
    TextInputEvent, Theme, ThemeMode, ToastKind, Toasts,
};
use vcs::command::{Console, GitCommand};
use vcs::refs::Head;

use crate::branches::dialogs::ConfirmDialog;
use crate::clone::{CloneDialog, CloneRequested};
use crate::i18n::{self, Locale, fill, t};
use crate::menus::{CloseWindow, Find};
use crate::project::NoRepository;
use crate::remote::dialogs::CredentialsDialog;
use crate::settings::dialog::{SettingsApplied, SettingsDialog, restart_question};
use crate::settings::{self, SettingsStore, appearance};
use crate::windows::OpenSettings;

const ROW_HEIGHT: Pixels = px(54.);
const SIDEBAR_WIDTH: Pixels = px(216.);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Welcome");
    cx.bind_keys([
        KeyBinding::new("up", ui::SelectPrevious, context),
        KeyBinding::new("down", ui::SelectNext, context),
        KeyBinding::new("cmd-,", OpenSettings, context),
        KeyBinding::new("cmd-f", Find, context),
        KeyBinding::new("cmd-w", CloseWindow, context),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The recent projects.
    Projects,
    /// The theme and the language.
    Customize,
}

/// A recent project as the welcome window lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    pub name: SharedString,
    /// The folder, with `~` for the home folder.
    pub location: SharedString,
    pub exists: bool,
}

impl Listed {
    pub fn new(path: &Path, home: Option<&Path>) -> Self {
        let location = match home.and_then(|home| path.strip_prefix(home).ok()) {
            Some(inside) if inside.as_os_str().is_empty() => "~".to_owned(),
            Some(inside) => format!("~/{}", inside.display()),
            None => path.display().to_string(),
        };
        Self {
            path: path.to_path_buf(),
            name: display_name(path).into(),
            location: location.into(),
            exists: path.is_dir(),
        }
    }
}

/// What a project's folder has checked out, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checkout {
    Branch(SharedString),
    /// A commit outside any branch.
    Commit(SharedString),
    /// The folder is not inside a repository, as a folder of several repositories is not.
    Nothing,
    /// Reading the repository failed.
    Failed(SharedString),
}

/// The window shown while no project is open: the recent projects to open again, a way to
/// open another folder, and the look of the app.
pub struct Welcome {
    page: Page,
    search: Entity<TextInput>,
    listed: Vec<Listed>,
    /// The projects matching the search, as positions in `listed`.
    shown: Vec<usize>,
    /// The selected project, as a position in `shown`.
    selected: Option<usize>,
    checkouts: FxHashMap<PathBuf, Checkout>,
    scroll: UniformListScrollHandle,
    toasts: Entity<Toasts>,
    modal: Option<Modal>,
    popup: Option<Popup>,
    /// The clone running now.
    cloning: Option<Cloning>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _read_checkouts: Option<Task<()>>,
    _create: Option<Task<()>>,
    _credentials: Task<()>,
}

/// A clone on its way: what it clones, how far it got, and the way to stop it.
struct Cloning {
    /// The name of the repository being cloned.
    name: String,
    /// The last progress line git printed, written by the thread reading its output.
    progress: Arc<Mutex<String>>,
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
    _refresh: Task<()>,
}

impl Focusable for Welcome {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Welcome {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().search_projects));
        let subscriptions = vec![
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &TextInputEvent, window, cx| match event {
                    TextInputEvent::Changed => this.filter(cx),
                    TextInputEvent::Submitted => {
                        if let Some(position) = this.selected {
                            this.open_at(position, window, cx)
                        }
                    }
                    TextInputEvent::Focused | TextInputEvent::Blurred => {}
                },
            ),
            cx.observe_global_in::<SettingsStore>(window, |this, window, cx| {
                settings::apply_theme(window, cx);
                this.relist(cx);
            }),
            cx.observe_window_appearance(window, |_, window, cx| settings::apply_theme(window, cx)),
        ];
        // Git asks for passwords from threads of its own, as when cloning; the prompts are
        // picked up here.
        let credentials = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let asked = this.update_in(cx, |this, window, cx| this.ask_credentials(window, cx));
                if asked.is_err() {
                    break;
                }
            }
        });
        let mut welcome = Self {
            page: Page::Projects,
            search,
            listed: Vec::new(),
            shown: Vec::new(),
            selected: None,
            checkouts: FxHashMap::default(),
            scroll: UniformListScrollHandle::new(),
            toasts: cx.new(|_| Toasts::new()),
            modal: None,
            popup: None,
            cloning: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
            _read_checkouts: None,
            _create: None,
            _credentials: credentials,
        };
        settings::apply_theme(window, cx);
        welcome.relist(cx);
        window.focus(&welcome.search.focus_handle(cx), cx);
        welcome
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn show_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.popup = None;
        match page {
            Page::Projects => window.focus(&self.search.focus_handle(cx), cx),
            Page::Customize => window.focus(&self.focus_handle, cx),
        }
        cx.notify();
    }

    pub fn search(&self) -> &Entity<TextInput> {
        &self.search
    }

    pub fn toasts(&self) -> &Entity<Toasts> {
        &self.toasts
    }

    pub fn modal_view<T: 'static>(&self) -> Option<Entity<T>> {
        self.modal.as_ref()?.view::<T>()
    }

    pub fn popup_view<T: 'static>(&self) -> Option<Entity<T>> {
        self.popup.as_ref()?.view::<T>()
    }

    /// The projects the list shows, top to bottom.
    pub fn shown(&self) -> Vec<&Listed> {
        self.shown
            .iter()
            .map(|&index| &self.listed[index])
            .collect()
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn checkout(&self, path: &Path) -> Option<&Checkout> {
        self.checkouts.get(path)
    }

    /// Lists the recent projects again from the settings, reading what the new ones have
    /// checked out.
    fn relist(&mut self, cx: &mut Context<Self>) {
        let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
        let listed: Vec<Listed> = settings::get(cx)
            .projects
            .iter()
            .map(|project| Listed::new(&project.path, home.as_deref()))
            .collect();
        if listed == self.listed {
            return;
        }
        self.listed = listed;
        let unread: Vec<PathBuf> = self
            .listed
            .iter()
            .filter(|listed| listed.exists && !self.checkouts.contains_key(&listed.path))
            .map(|listed| listed.path.clone())
            .collect();
        if !unread.is_empty() {
            let read = cx.background_spawn(async move {
                unread
                    .into_iter()
                    .map(|path| {
                        let checkout = checkout_of(&path);
                        (path, checkout)
                    })
                    .collect::<Vec<_>>()
            });
            self._read_checkouts = Some(cx.spawn(async move |this, cx| {
                let checkouts = read.await;
                this.update(cx, |this, cx| {
                    this.checkouts.extend(checkouts);
                    cx.notify();
                })
                .ok();
            }));
        }
        self.filter(cx);
    }

    /// Shows the projects whose name or folder holds the search text.
    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_lowercase();
        self.shown = self
            .listed
            .iter()
            .enumerate()
            .filter(|(_, listed)| {
                query.is_empty()
                    || listed.name.to_lowercase().contains(&query)
                    || listed.location.to_lowercase().contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = (!self.shown.is_empty()).then_some(0);
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    pub fn select(&mut self, position: usize, cx: &mut Context<Self>) {
        if self.shown.is_empty() {
            return;
        }
        let position = position.min(self.shown.len() - 1);
        self.selected = Some(position);
        self.scroll
            .scroll_to_item(position, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Opens the project shown at `position`, or offers to take it off the list when its
    /// folder is gone.
    pub fn open_at(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listed) = self
            .shown
            .get(position)
            .map(|&index| self.listed[index].clone())
        else {
            return;
        };
        self.selected = Some(position);
        if !listed.path.is_dir() {
            let path = listed.path.clone();
            let dialog = cx.new(|cx| {
                ConfirmDialog::new(
                    fill(t().cannot_open, &[("name", &listed.name)]),
                    t().folder_missing,
                    t().remove,
                    move |_, cx| settings::update(cx, |settings| settings.forget(&path)),
                    cx,
                )
            });
            self.open_modal(dialog, window, cx);
            return;
        }
        self.open_path(listed.path, window, cx);
    }

    /// Opens the project in `path`, telling why when it can't be opened.
    pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = crate::windows::open_project(&path, cx) {
            self.show_open_error(path, error, window, cx);
        }
    }

    /// Tells why the project in `path` could not be opened; for a folder without a
    /// repository, offers to create one.
    pub fn show_open_error(
        &mut self,
        path: PathBuf,
        error: anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = display_name(&path);
        if error.downcast_ref::<NoRepository>().is_some() {
            let welcome = cx.entity().downgrade();
            let dialog = cx.new(|cx| {
                ConfirmDialog::new(
                    fill(t().no_repository_title, &[("name", &name)]),
                    t().no_repository_detail,
                    t().create_repository,
                    move |window, cx| {
                        welcome
                            .update(cx, |this, cx| this.create_repository(path, window, cx))
                            .ok();
                    },
                    cx,
                )
                .harmless()
            });
            self.open_modal(dialog, window, cx);
            return;
        }
        let title = fill(t().cannot_open, &[("name", &name)]);
        let detail = SharedString::from(format!("{error:#}"));
        self.toasts.update(cx, |toasts, cx| {
            toasts.show(ToastKind::Error, title, Some(detail), Vec::new(), cx)
        });
    }

    /// Creates a repository in `path` and opens it.
    pub fn create_repository(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = path.clone();
        let created = cx.background_spawn(async move {
            let command = GitCommand::new(&folder).arg("init");
            vcs::command::run_checked(&command, &display_name(&folder), &Console::default())
        });
        self._create = Some(cx.spawn_in(window, async move |this, cx| {
            let result = created.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(_) => this.open_path(path, window, cx),
                Err(error) => this.show_open_error(path, error, window, cx),
            })
            .ok();
        }));
    }

    /// Asks before taking the project at `position` off the list.
    pub fn ask_to_remove(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(listed) = self
            .shown
            .get(position)
            .map(|&index| self.listed[index].clone())
        else {
            return;
        };
        let path = listed.path.clone();
        let dialog = cx.new(|cx| {
            ConfirmDialog::new(
                fill(t().remove_project_title, &[("name", &listed.name)]),
                t().remove_project_detail,
                t().remove,
                move |_, cx| settings::update(cx, |settings| settings.forget(&path)),
                cx,
            )
        });
        self.open_modal(dialog, window, cx);
    }

    /// Asks for what git needs to go on, such as a password, when it waits for it.
    fn ask_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let Some(request) = crate::remote::askpass::next_request() else {
            return;
        };
        let dialog = cx.new(|cx| CredentialsDialog::new(request, window, cx));
        self.open_modal(dialog, window, cx);
    }

    /// Asks for a repository to clone and the folder to clone it into.
    pub fn open_clone_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = crate::clone::default_parent(cx);
        let dialog = cx.new(|cx| CloneDialog::new(parent, window, cx));
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            |this, _, requested: &CloneRequested, window, cx| {
                this.start_clone(requested.url.clone(), requested.folder.clone(), window, cx)
            },
        );
        self.popup = None;
        self.modal = Some(
            Modal::open(dialog, |this: &mut Welcome| &mut this.modal, window, cx)
                .keep(subscription),
        );
        cx.notify();
    }

    /// Whether a clone runs, and the last progress line it printed.
    pub fn clone_progress(&self) -> Option<String> {
        let cloning = self.cloning.as_ref()?;
        Some(
            cloning
                .progress
                .lock()
                .expect("the progress of the clone is intact")
                .clone(),
        )
    }

    /// Clones the repository at `url` into `folder`, then opens it. The folder the clone
    /// goes into is kept for the next one.
    pub fn start_clone(
        &mut self,
        url: String,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = folder
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| folder.clone());
        let kept = parent.clone();
        settings::update(cx, move |settings| settings.clone_folder = Some(kept));
        let existed = folder.exists();
        let progress: Arc<Mutex<String>> = Arc::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let reported = progress.clone();
        let stop = cancel.clone();
        let (cloned_url, cloned_folder) = (url.clone(), folder.clone());
        let cloned = cx.background_spawn(async move {
            std::fs::create_dir_all(&parent)
                .with_context(|| format!("{} can be created", parent.display()))?;
            let command = GitCommand::new(&parent)
                .args(["clone", "--progress", "--", &cloned_url])
                .arg(&cloned_folder);
            let report: vcs::command::Progress = Arc::new(move |line: &str| {
                *reported
                    .lock()
                    .expect("the progress of the clone is intact") = line.to_owned()
            });
            let name = crate::clone::name_of(&cloned_url);
            vcs::command::run_with_progress(&command, &name, &Console::default(), report, &stop)
        });
        let name = crate::clone::name_of(&url);
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = cloned.await;
            this.update_in(cx, |this, window, cx| {
                this.cloning = None;
                this.clone_finished(&url, folder, existed, result, window, cx);
                cx.notify();
            })
            .ok();
        });
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.cloning = Some(Cloning {
            name,
            progress,
            cancel,
            _task: task,
            _refresh: refresh,
        });
        cx.notify();
    }

    /// Stops the clone that runs now.
    pub fn cancel_clone(&mut self, cx: &mut Context<Self>) {
        if let Some(cloning) = &self.cloning {
            cloning.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// Opens what a clone brought, or tells why it didn't come; a stopped clone takes away
    /// the folder it started.
    fn clone_finished(
        &mut self,
        url: &str,
        folder: PathBuf,
        existed: bool,
        result: anyhow::Result<Option<vcs::command::Output>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let failed = |detail: String, this: &mut Self, cx: &mut Context<Self>| {
            let title = fill(t().clone_failed, &[("name", &crate::clone::name_of(url))]);
            this.toasts.update(cx, |toasts, cx| {
                toasts.show(ToastKind::Error, title, Some(detail.into()), Vec::new(), cx)
            });
        };
        match result {
            Ok(Some(output)) if output.success() => self.open_path(folder, window, cx),
            Ok(Some(output)) => failed(output.stderr.trim().to_owned(), self, cx),
            Ok(None) => {
                if !existed && folder.exists() {
                    std::fs::remove_dir_all(&folder).unwrap_or_else(|error| {
                        panic!("{} can be removed: {error}", folder.display())
                    });
                }
                self.toasts.update(cx, |toasts, cx| {
                    toasts.show(ToastKind::Info, t().clone_cancelled, None, Vec::new(), cx)
                });
            }
            Err(error) => failed(format!("{error:#}"), self, cx),
        }
    }

    fn render_cloning(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cloning = self.cloning.as_ref()?;
        let theme = cx.theme().clone();
        let progress = self.clone_progress().unwrap_or_default();
        Some(
            div()
                .debug_selector(|| "welcome-cloning".to_owned())
                .mx(px(16.))
                .mb(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(9.))
                .rounded(theme.radius_large)
                .border_1()
                .border_color(theme.border)
                .bg(theme.page)
                .child(
                    div()
                        .flex_none()
                        .size(px(8.))
                        .rounded_full()
                        .bg(theme.brand)
                        .with_animation(
                            "clone-pulse",
                            Animation::new(Duration::from_millis(1400))
                                .repeat()
                                .with_easing(pulsating_between(0.3, 1.)),
                            |dot, delta| dot.opacity(delta),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(fill(t().cloning, &[("name", &cloning.name)])),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(theme.text_muted)
                                .child(if progress.is_empty() {
                                    t().connecting.to_owned()
                                } else {
                                    progress
                                }),
                        ),
                )
                .child(
                    Button::new("welcome-cancel-clone")
                        .small()
                        .label(t().cancel)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_clone(cx))),
                )
                .into_any_element(),
        )
    }

    /// Opens the settings, offering to restart when the language changes.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.new(|cx| SettingsDialog::new(None, window, cx));
        let subscription = cx.subscribe_in(
            &dialog,
            window,
            |_, _, applied: &SettingsApplied, window, cx| {
                if applied.language_changed {
                    cx.defer_in(window, |this, window, cx| {
                        let question = restart_question(cx);
                        this.open_modal(question, window, cx);
                    });
                }
            },
        );
        self.popup = None;
        self.modal = Some(
            Modal::open(dialog, |this: &mut Welcome| &mut this.modal, window, cx)
                .keep(subscription),
        );
        cx.notify();
    }

    fn open_modal<T>(&mut self, dialog: Entity<T>, window: &mut Window, cx: &mut Context<Self>)
    where
        T: Render + Focusable + gpui::EventEmitter<gpui::DismissEvent>,
    {
        self.popup = None;
        self.modal = Some(Modal::open(
            dialog,
            |this: &mut Welcome| &mut this.modal,
            window,
            cx,
        ));
        cx.notify();
    }

    /// Opens the menu of the project at `position`: open it, find its folder, copy its path
    /// or take it off the list.
    pub fn open_menu(
        &mut self,
        position: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(listed) = self
            .shown
            .get(position)
            .map(|&index| self.listed[index].clone())
        else {
            return;
        };
        self.selected = Some(position);
        let welcome = cx.entity().downgrade();
        let menu = Menu::build(window, cx, |menu| {
            let open = welcome.clone();
            let remove = welcome.clone();
            let reveal = listed.path.clone();
            let copied = listed.path.display().to_string();
            menu.entry(t().open_project, move |window, cx| {
                open.update(cx, |this, cx| this.open_at(position, window, cx))
                    .ok();
            })
            .entry_with(
                t().reveal_in_finder,
                None,
                None,
                !listed.exists,
                move |_, cx| cx.reveal_path(&reveal),
            )
            .entry(t().copy_path, move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
            })
            .separator()
            .entry(t().remove_from_list, move |window, cx| {
                remove
                    .update(cx, |this, cx| this.ask_to_remove(position, window, cx))
                    .ok();
            })
        });
        self.popup = Some(Popup::at(
            menu,
            at,
            |this: &mut Welcome| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        range
            .filter(|position| *position < self.shown.len())
            .map(|position| self.render_row(position, &theme, cx))
            .collect()
    }

    fn render_row(&self, position: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let listed = &self.listed[self.shown[position]];
        let selected = self.selected == Some(position);
        let checkout = self.checkouts.get(&listed.path).map(|checkout| {
            let (icon, text, color) = match checkout {
                Checkout::Branch(name) => (IconName::GitBranch, name.clone(), theme.text_muted),
                Checkout::Commit(hash) => (
                    IconName::GitCommitHorizontal,
                    hash.clone(),
                    theme.text_muted,
                ),
                Checkout::Nothing => return None,
                Checkout::Failed(error) => {
                    (IconName::CircleAlert, error.clone(), theme.danger_text)
                }
            };
            Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(3.))
                    .max_w(px(200.))
                    .text_size(px(12.))
                    .text_color(color)
                    .child(Icon::new(icon).size(px(12.)))
                    .child(div().truncate().child(text)),
            )
        });
        let badge_color = theme.lane(name_hash(&listed.name));
        let more = div()
            .id(("welcome-project-more", position))
            .debug_selector(move || format!("welcome-project-more-{position}"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.))
            .rounded(theme.radius)
            .text_color(theme.text_muted)
            .invisible()
            .group_hover("welcome-project", |style| style.visible())
            .hover(|style| style.bg(theme.control))
            .child(Icon::new(IconName::Ellipsis).size(px(14.)))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(position, event.position(), window, cx)
                }),
            );
        div()
            .h(ROW_HEIGHT)
            .w_full()
            .px(px(8.))
            .child(
                div()
                    .id(("welcome-project", position))
                    .debug_selector(move || format!("welcome-project-{position}"))
                    .group("welcome-project")
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(10.))
                    .rounded(theme.radius_large)
                    .cursor_pointer()
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .when(!listed.exists, |this| this.opacity(0.55))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded(px(8.))
                            .bg(badge_color)
                            .text_color(gpui::white())
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(initials(&listed.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(listed.name.clone()),
                                    )
                                    .children(checkout.flatten()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme.text_muted)
                                    .child(listed.location.clone()),
                            ),
                    )
                    .child(more)
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_menu(position, event.position, window, cx)
                        }),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_at(position, window, cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let item = |page: Page, icon: IconName, label: &'static str, cx: &mut Context<Self>| {
            let selected = self.page == page;
            let id = match page {
                Page::Projects => "projects",
                Page::Customize => "customize",
            };
            div()
                .id(id)
                .debug_selector(move || format!("welcome-page-{id}"))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(30.))
                .px(px(10.))
                .rounded(theme.radius)
                .cursor_pointer()
                .when(selected, |this| {
                    this.bg(theme.selected).text_color(theme.text)
                })
                .when(!selected, |this| {
                    this.text_color(theme.text_secondary)
                        .hover(|style| style.bg(theme.hover))
                })
                .child(Icon::new(icon).size(px(15.)))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| this.show_page(page, window, cx)))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .px(px(12.))
            .pb(px(12.))
            .gap(px(2.))
            .child(
                ui::title_bar_space()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pt(px(52.))
                    .px(px(6.))
                    .pb(px(18.))
                    .child(logo(px(34.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(14.))
                                    .child(t().app_name),
                            )
                            .child(div().text_size(px(12.)).text_color(theme.text_muted).child(
                                fill(t().version, &[("version", &env!("CARGO_PKG_VERSION"))]),
                            )),
                    ),
            )
            .child(item(Page::Projects, IconName::FolderGit2, t().projects, cx))
            .child(item(Page::Customize, IconName::Palette, t().customize, cx))
            .child(div().flex_1())
            .child(
                div().px(px(2.)).child(
                    Button::new("welcome-settings")
                        .ghost()
                        .small()
                        .icon(IconName::Settings)
                        .tooltip(t().settings_title)
                        .shortcut("⌘,")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                        ),
                ),
            )
    }

    fn render_projects(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let cloning = self.render_cloning(cx);
        if self.listed.is_empty() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(logo(px(56.)))
                        .child(
                            div()
                                .pt(px(6.))
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t().welcome_title),
                        )
                        .child(
                            div()
                                .text_color(theme.text_secondary)
                                .child(t().welcome_detail),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .pt(px(10.))
                                .child(
                                    Button::new("welcome-open")
                                        .primary()
                                        .icon(IconName::FolderOpen)
                                        .label(t().open_project)
                                        .shortcut("⌘O")
                                        .on_click(|_, _, cx| crate::windows::choose_folder(cx)),
                                )
                                .child(
                                    Button::new("welcome-clone")
                                        .icon(IconName::GitPullRequestArrow)
                                        .label(t().clone)
                                        .disabled(self.cloning.is_some())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_clone_dialog(window, cx)
                                        })),
                                ),
                        ),
                )
                .children(cloning)
                .into_any_element();
        }
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let list: AnyElement = if self.shown.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.text_muted)
                .child(t().no_search_results)
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "welcome-projects",
                        self.shown.len(),
                        cx.processor(Self::render_rows),
                    )
                    .track_scroll(&self.scroll)
                    .size_full()
                    .pb(px(8.)),
                )
                .child(ui::vertical_scrollbar(
                    "welcome-scrollbar",
                    &scroll_handle,
                    window,
                    cx,
                ))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(56.))
                    .px(px(16.))
                    .child(
                        div().flex_1().child(
                            InputField::new(&self.search)
                                .icon(IconName::Search)
                                .height(px(28.)),
                        ),
                    )
                    .child(
                        Button::new("welcome-open")
                            .icon(IconName::FolderOpen)
                            .label(t().open_project)
                            .tooltip(t().open_project_tooltip)
                            .shortcut("⌘O")
                            .on_click(|_, _, cx| crate::windows::choose_folder(cx)),
                    )
                    .child(
                        Button::new("welcome-clone")
                            .icon(IconName::GitPullRequestArrow)
                            .label(t().clone)
                            .tooltip(t().clone_tooltip)
                            .disabled(self.cloning.is_some())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_clone_dialog(window, cx)
                            })),
                    ),
            )
            .children(cloning)
            .child(list)
            .into_any_element()
    }

    fn render_customize(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let settings = settings::get(cx);
        let look = settings.look(window.appearance());
        let current_theme = settings.theme;
        let current_language = settings.language;
        let restart_needed = current_language.unwrap_or_else(i18n::system_locale) != i18n::locale();
        let theme_choice = |id: &'static str, label: &'static str, mode: ThemeMode| {
            Radio::new(id, current_theme == mode)
                .label(label)
                .on_click(move |_, _, cx| settings::update(cx, |settings| settings.theme = mode))
        };
        let language_choice = |id: &'static str, label: &'static str, language: Option<Locale>| {
            Radio::new(id, current_language == language)
                .label(label)
                .on_click(move |_, _, cx| {
                    settings::update(cx, |settings| settings.language = language)
                })
        };
        let section = |title: &'static str| {
            div()
                .pt(px(8.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
        };
        let accents = appearance::accent_picker(
            "welcome-accent",
            look.accent,
            look.appearance,
            &theme,
            Rc::new(|accent, _, cx| settings::update(cx, |settings| settings.accent = accent)),
        );
        let code_themes = appearance::code_theme_picker(
            "welcome-code-theme",
            look.code_theme,
            Rc::new(|code_theme, _, cx| {
                settings::update(cx, |settings| settings.code_theme = code_theme)
            }),
        );
        let sizes = appearance::font_size_stepper(
            "welcome-code-size",
            look.code_font_size,
            &theme,
            Rc::new(|size, _, cx| settings::update(cx, |settings| settings.code_font_size = size)),
        );
        div()
            .id("welcome-customize")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.))
            .px(px(28.))
            .pb(px(28.))
            .child(
                ui::title_bar_space()
                    .w_full()
                    .pt(px(52.))
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t().customize),
            )
            .child(section(t().theme))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(theme_choice(
                        "welcome-theme-system",
                        t().follow_system,
                        ThemeMode::System,
                    ))
                    .child(theme_choice(
                        "welcome-theme-light",
                        t().light_theme,
                        ThemeMode::Light,
                    ))
                    .child(theme_choice(
                        "welcome-theme-dark",
                        t().dark_theme,
                        ThemeMode::Dark,
                    )),
            )
            .child(section(t().accent_color))
            .child(accents)
            .child(section(t().code_theme))
            .child(code_themes)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(t().code_font_size),
                    )
                    .child(sizes),
            )
            .child(div().w_full().child(appearance::code_preview(look, &theme)))
            .child(section(t().language))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(language_choice(
                        "welcome-language-system",
                        t().follow_system,
                        None,
                    ))
                    .child(language_choice(
                        "welcome-language-zh",
                        t().chinese,
                        Some(Locale::ZhCn),
                    ))
                    .child(language_choice(
                        "welcome-language-en",
                        t().english,
                        Some(Locale::En),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(28.))
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(t().language_restart)
                    .when(restart_needed, |this| {
                        this.child(
                            Button::new("welcome-restart")
                                .small()
                                .label(t().restart_now)
                                .on_click(|_, _, cx| crate::windows::restart(cx)),
                        )
                    }),
            )
            .child(
                div().pt(px(12.)).child(
                    Button::new("welcome-all-settings")
                        .label(t().all_settings)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                        ),
                ),
            )
            .into_any_element()
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Welcome");
        let sidebar = self.render_sidebar(cx);
        let content = match self.page {
            Page::Projects => self.render_projects(window, cx),
            Page::Customize => self.render_customize(window, cx),
        };
        div()
            .id("welcome")
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                let next = this.selected.map_or(0, |position| position + 1);
                this.select(next, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                let previous = this
                    .selected
                    .map_or(0, |position| position.saturating_sub(1));
                this.select(previous, cx)
            }))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.show_page(Page::Projects, window, cx);
                this.search
                    .update(cx, |search, cx| search.select_all_text(cx));
            }))
            .relative()
            .size_full()
            .flex()
            .bg(theme.page)
            .text_color(theme.text)
            .font_family(theme.font.clone())
            .text_size(px(13.))
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(theme.panel)
                    .border_l_1()
                    .border_color(theme.border)
                    .child(content),
            )
            .child(self.toasts.clone())
            .children(self.popup.as_ref().map(|popup| popup.render()))
            .children(self.modal.as_ref().map(|modal| modal.render(cx)))
    }
}

/// The name a folder goes by: its last part.
fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// What the folder `path` has checked out.
fn checkout_of(path: &Path) -> Checkout {
    match vcs::refs::head_of(path) {
        Ok(Some(Head::Branch { name, .. } | Head::Unborn { name })) => {
            Checkout::Branch(name.into())
        }
        Ok(Some(Head::Detached { target })) => {
            Checkout::Commit(crate::format::short_hash(&target, 8).into())
        }
        Ok(None) => Checkout::Nothing,
        Err(error) => Checkout::Failed(format!("{error:#}").into()),
    }
}

/// One or two letters that stand for a project: the first letters of its first two words,
/// or the first two letters of a name of one word.
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let letters: String = match words.as_slice() {
        [] => name.chars().take(1).collect(),
        [only] => only.chars().take(2).collect(),
        [first, second, ..] => first
            .chars()
            .take(1)
            .chain(second.chars().take(1))
            .collect(),
    };
    letters.to_uppercase()
}

/// A color for a project that stays the same as long as its name does.
fn name_hash(name: &str) -> u16 {
    let hash = name.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte as u32)
    });
    (hash % 8) as u16
}

/// The mark of the app in a square `size` wide: a main line between two commits, and a branch
/// that bends out from under it to a third.
pub fn logo(size: Pixels) -> impl IntoElement {
    static MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/logo.svg").to_vec(),
        ))
    });
    img(MARK.clone()).flex_none().size(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stands_for_a_project_with_one_or_two_letters() {
        assert_eq!(initials("paralog"), "PA");
        assert_eq!(initials("boot-gpui"), "BG");
        assert_eq!(initials("my_great app"), "MG");
        assert_eq!(initials("x"), "X");
        assert_eq!(initials("星际访客"), "星际");
        assert_eq!(initials("..."), ".");
    }

    #[test]
    fn writes_the_home_folder_as_a_tilde() {
        let home = Path::new("/Users/someone");
        let inside = Listed::new(Path::new("/Users/someone/Code/paralog"), Some(home));
        assert_eq!(inside.location.as_ref(), "~/Code/paralog");
        assert_eq!(inside.name.as_ref(), "paralog");
        let outside = Listed::new(Path::new("/opt/work"), Some(home));
        assert_eq!(outside.location.as_ref(), "/opt/work");
    }
}
