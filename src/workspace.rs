use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Axis, Bounds, Context, Entity,
    FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding, KeyContext, Pixels, Render,
    SharedString, Subscription, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions,
    actions, div, point, prelude::*, pulsating_between, px, size,
};
use ui::{
    ActiveTheme, Appearance, Button, Icon, IconName, Modal, ThemeMode, ToastAction, ToastKind,
    Toasts,
};

use crate::changes::panel::{CommitPanel, CommitPanelEvent};
use crate::changes::rollback::RollbackDialog;
use crate::console::ConsoleView;
use crate::diff::view::{DiffViewEvent, title_of};
use crate::diff::{DiffRequest, DiffView};
use crate::i18n::{fill, t};
use crate::log::LogView;
use crate::log::view::LogViewEvent;
use crate::project::{Notice, Project, ProjectEvent};

pub const TITLE_BAR_HEIGHT: gpui::Pixels = px(40.);
const COMMIT_PANEL_WIDTH: Pixels = px(320.);

actions!(workspace, [ToggleCommitPanel, FocusCommitMessage, Refresh]);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Workspace");
    cx.bind_keys([
        KeyBinding::new("cmd-0", ToggleCommitPanel, context),
        KeyBinding::new("cmd-k", FocusCommitMessage, context),
        KeyBinding::new("cmd-r", Refresh, context),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Log,
    Console,
    /// Comparison number `n` of the open ones.
    Diff(usize),
}

struct DiffTab {
    view: Entity<DiffView>,
    title: SharedString,
    path: String,
    _subscription: Subscription,
}

/// The root of a window: the title bar, the tabs and the panel of the active tab.
pub struct Workspace {
    project: Entity<Project>,
    log: Entity<LogView>,
    console: Entity<ConsoleView>,
    commit_panel: Entity<CommitPanel>,
    commit_panel_open: bool,
    commit_panel_width: Pixels,
    resize_from: Pixels,
    diffs: Vec<DiffTab>,
    toasts: Entity<Toasts>,
    modal: Option<Modal>,
    active_tab: Tab,
    theme_mode: ThemeMode,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Workspace {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let log = cx.new(|cx| LogView::new(project.clone(), window, cx));
        let console = cx.new(|cx| ConsoleView::new(project.clone(), cx));
        let commit_panel = cx.new(|cx| CommitPanel::new(project.clone(), window, cx));
        let toasts = cx.new(|_| Toasts::new());
        let subscriptions =
            vec![
                cx.observe_window_appearance(window, |this, window, cx| {
                    this.apply_appearance(window, cx)
                }),
                cx.observe(&project, |_, _, cx| cx.notify()),
                cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
                    if let ProjectEvent::OperationFinished { title, result, .. } = event {
                        this.report(title, result, cx);
                    }
                }),
                cx.subscribe_in(&log, window, |this, _, event: &LogViewEvent, window, cx| {
                    match event {
                        LogViewEvent::OpenDiff { requests, index } => {
                            this.open_diff(requests.clone(), *index, window, cx)
                        }
                    }
                }),
                cx.subscribe_in(
                    &commit_panel,
                    window,
                    |this, _, event: &CommitPanelEvent, window, cx| match event {
                        CommitPanelEvent::OpenDiff { requests, index } => {
                            this.open_diff(requests.clone(), *index, window, cx)
                        }
                        CommitPanelEvent::Rollback(files) => {
                            this.confirm_rollback(files.clone(), window, cx)
                        }
                    },
                ),
            ];
        let mut workspace = Self {
            project,
            log,
            console,
            commit_panel,
            commit_panel_open: true,
            commit_panel_width: COMMIT_PANEL_WIDTH,
            resize_from: COMMIT_PANEL_WIDTH,
            diffs: Vec::new(),
            toasts,
            modal: None,
            active_tab: Tab::Log,
            theme_mode: ThemeMode::System,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        workspace.apply_appearance(window, cx);
        window.focus(&workspace.log.focus_handle(cx), cx);
        workspace
    }

    pub fn project(&self) -> &Entity<Project> {
        &self.project
    }

    pub fn log(&self) -> &Entity<LogView> {
        &self.log
    }

    pub fn console(&self) -> &Entity<ConsoleView> {
        &self.console
    }

    pub fn toasts(&self) -> &Entity<Toasts> {
        &self.toasts
    }

    pub fn commit_panel(&self) -> &Entity<CommitPanel> {
        &self.commit_panel
    }

    pub fn is_commit_panel_open(&self) -> bool {
        self.commit_panel_open
    }

    pub fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    pub fn toggle_commit_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_panel_open = !self.commit_panel_open;
        if !self.commit_panel_open {
            self.activate(self.active_tab, window, cx);
        }
        cx.notify();
    }

    /// Opens the commit panel with the cursor in the message, ready to write it.
    pub fn focus_commit_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_panel_open = true;
        let message = self.commit_panel.read(cx).message().clone();
        window.focus(&message.focus_handle(cx), cx);
        cx.notify();
    }

    fn confirm_rollback(
        &mut self,
        files: Vec<(usize, vcs::status::LocalChange)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project.clone();
        let dialog = cx.new(|cx| RollbackDialog::new(project, files, cx));
        self.modal = Some(Modal::open(
            dialog,
            |this: &mut Workspace| &mut this.modal,
            window,
            cx,
        ));
        cx.notify();
    }

    pub fn active_tab(&self) -> Tab {
        self.active_tab
    }

    /// The comparison shown in the active tab.
    pub fn active_diff(&self) -> Option<&Entity<DiffView>> {
        match self.active_tab {
            Tab::Diff(index) => self.diffs.get(index).map(|tab| &tab.view),
            Tab::Log | Tab::Console => None,
        }
    }

    /// Tells the user how an operation ended: a notice for what it reports and for every
    /// failure, with a way to the console where the commands and their output are.
    fn report(
        &mut self,
        title: &SharedString,
        result: &Result<Option<Notice>, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(None) => {}
            Ok(Some(notice)) => {
                let title = notice.title.clone();
                let detail = notice.detail.clone().map(SharedString::from);
                self.toasts.update(cx, |toasts, cx| {
                    toasts.show(ToastKind::Success, title, detail, Vec::new(), cx)
                });
            }
            Err(error) => {
                let workspace = cx.entity().downgrade();
                let show_console = ToastAction::new(t().show_details, move |window, cx| {
                    workspace
                        .update(cx, |this, cx| this.activate(Tab::Console, window, cx))
                        .ok();
                });
                let title = fill(t().operation_failed, &[("title", title)]);
                let detail = SharedString::from(error.clone());
                self.toasts.update(cx, |toasts, cx| {
                    toasts.show(
                        ToastKind::Error,
                        title,
                        Some(detail),
                        vec![show_console],
                        cx,
                    )
                });
            }
        }
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        self.apply_appearance(window, cx);
    }

    fn apply_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ui::set_appearance(
            Appearance::resolve(self.theme_mode, window.appearance()),
            cx,
        );
    }

    /// Shows file `index` of `requests` in a comparison tab, reusing the tab that shows the
    /// same file.
    pub fn open_diff(
        &mut self,
        requests: Vec<DiffRequest>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = requests.get(index).cloned() else {
            return;
        };
        let existing = self.diffs.iter().position(|tab| {
            tab.view
                .read(cx)
                .request()
                .is_some_and(|shown| *shown == request)
        });
        let position = match existing {
            Some(position) => position,
            None => {
                let view = crate::diff::view::open(&self.project, requests, index, cx);
                let subscription =
                    cx.subscribe(&view, |this, view, event: &DiffViewEvent, cx| match event {
                        DiffViewEvent::FileChanged(_) => {
                            let request = view.read(cx).request().cloned();
                            if let Some(request) = request
                                && let Some(tab) =
                                    this.diffs.iter_mut().find(|tab| tab.view == view)
                            {
                                tab.title = title_of(&request);
                                tab.path = request.path.clone();
                                cx.notify();
                            }
                        }
                        DiffViewEvent::Failed { title, error } => {
                            this.report(title, &Err(error.clone()), cx)
                        }
                    });
                self.diffs.push(DiffTab {
                    title: title_of(&request),
                    path: request.path.clone(),
                    view,
                    _subscription: subscription,
                });
                self.diffs.len() - 1
            }
        };
        self.activate(Tab::Diff(position), window, cx);
    }

    pub fn activate(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = tab;
        match tab {
            Tab::Log => window.focus(&self.log.focus_handle(cx), cx),
            Tab::Console => window.focus(&self.console.focus_handle(cx), cx),
            Tab::Diff(index) => {
                if let Some(diff) = self.diffs.get(index) {
                    window.focus(&diff.view.focus_handle(cx), cx);
                }
            }
        }
        cx.notify();
    }

    fn close_diff(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.diffs.len() {
            return;
        }
        self.diffs.remove(index);
        let next = match self.active_tab {
            Tab::Diff(active) if active == index => {
                if self.diffs.is_empty() {
                    Tab::Log
                } else {
                    Tab::Diff(index.min(self.diffs.len() - 1))
                }
            }
            Tab::Diff(active) if active > index => Tab::Diff(active - 1),
            other => other,
        };
        self.activate(next, window, cx);
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let project = self.project.read(cx);
        let repos = project.repos();
        let branch: SharedString = match repos {
            [single] => single
                .refs
                .head
                .branch()
                .map(str::to_owned)
                .unwrap_or_else(|| "HEAD".to_owned())
                .into(),
            many => fill(t().repository_count, &[("count", &many.len())]).into(),
        };
        let loading = project.loading();
        let running = project.running().cloned();
        let waiting = project.waiting();
        let project_for_refresh = self.project.clone();
        let panel_open = self.commit_panel_open;
        div()
            .id("title-bar")
            .flex()
            .flex_none()
            .items_center()
            .h(TITLE_BAR_HEIGHT)
            .pl(px(80.))
            .pr(px(10.))
            .gap(px(10.))
            .child(
                Button::new("toggle-commit-panel")
                    .ghost()
                    .small()
                    .icon(IconName::PanelLeft)
                    .selected(panel_open)
                    .tooltip(t().toggle_commit_panel)
                    .shortcut("⌘0")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.toggle_commit_panel(window, cx)),
                    ),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(project.name().to_owned()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_color(theme.text_secondary)
                    .child(Icon::new(IconName::GitBranch).size(px(14.)))
                    .child(branch),
            )
            .child(div().flex_1())
            .when_some(running, |this, title| {
                this.child(
                    div()
                        .id("running-operation")
                        .debug_selector(|| "running-operation".to_owned())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(theme.text_secondary)
                        .child(
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(theme.brand)
                                .with_animation(
                                    "running-pulse",
                                    Animation::new(Duration::from_millis(1400))
                                        .repeat()
                                        .with_easing(pulsating_between(0.3, 1.)),
                                    |dot, delta| dot.opacity(delta),
                                ),
                        )
                        .child(fill(t().operation_running, &[("title", &title)]))
                        .when(waiting > 0, |this| {
                            this.child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(fill(t().operations_waiting, &[("count", &waiting)])),
                            )
                        }),
                )
            })
            .when_some(loading, |this, count| {
                this.child(div().text_size(px(12.)).text_color(theme.text_muted).child(
                    if count > 0 {
                        fill(t().loading_history, &[("count", &count)])
                    } else {
                        t().loading.to_owned()
                    },
                ))
            })
            .child(
                Button::new("refresh")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .tooltip(t().refresh)
                    .shortcut("⌘R")
                    .on_click(move |_, _, cx| {
                        project_for_refresh.update(cx, |project, cx| {
                            project.reload(cx);
                            project.refresh_changes(cx);
                        })
                    }),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let mut tabs: Vec<AnyElement> = vec![
            Button::new("tab-log")
                .ghost()
                .small()
                .label(t().tab_log)
                .selected(self.active_tab == Tab::Log)
                .on_click(cx.listener(|this, _, window, cx| this.activate(Tab::Log, window, cx)))
                .into_any_element(),
            Button::new("tab-console")
                .ghost()
                .small()
                .label(t().tab_console)
                .selected(self.active_tab == Tab::Console)
                .on_click(
                    cx.listener(|this, _, window, cx| this.activate(Tab::Console, window, cx)),
                )
                .into_any_element(),
        ];
        for (index, tab) in self.diffs.iter().enumerate() {
            let active = self.active_tab == Tab::Diff(index);
            tabs.push(
                div()
                    .id(("tab-diff", index))
                    .debug_selector(move || format!("tab-diff-{index}"))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(22.))
                    .pl(px(8.))
                    .pr(px(3.))
                    .rounded(theme.radius)
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(active, |this| {
                        this.bg(theme.selected).text_color(theme.text)
                    })
                    .when(!active, |this| {
                        this.text_color(theme.text_secondary)
                            .hover(|style| style.bg(theme.hover))
                    })
                    .child(Icon::new(crate::file_icon::icon_for(&tab.path)).size(px(13.)))
                    .child(div().max_w(px(180.)).truncate().child(tab.title.clone()))
                    .child(
                        div()
                            .id(("tab-close", index))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .rounded(px(4.))
                            .hover(|style| style.bg(theme.control))
                            .child(Icon::new(IconName::X).size(px(11.)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_diff(index, window, cx)
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate(Tab::Diff(index), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(38.))
            .px(px(8.))
            .gap(px(2.))
            .border_b_1()
            .border_color(theme.border)
            .children(tabs)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let title_bar = self.render_title_bar(cx);
        let tabs = self.render_tabs(cx);
        let content: AnyElement = match self.active_tab {
            Tab::Log => self.log.clone().into_any_element(),
            Tab::Console => self.console.clone().into_any_element(),
            Tab::Diff(index) => match self.diffs.get(index) {
                Some(tab) => tab.view.clone().into_any_element(),
                None => self.log.clone().into_any_element(),
            },
        };
        let mut context = KeyContext::default();
        context.add("Workspace");
        let entity = cx.entity();
        let splitter = ui::splitter(
            "commit-panel-splitter",
            Axis::Horizontal,
            window,
            cx,
            {
                let entity = entity.clone();
                move |_, cx| {
                    entity.update(cx, |this, _| this.resize_from = this.commit_panel_width);
                }
            },
            move |delta, window, cx| {
                let limit = window.viewport_size().width * 0.6;
                entity.update(cx, |this, cx| {
                    this.commit_panel_width = (this.resize_from + delta).clamp(px(240.), limit);
                    cx.notify();
                });
            },
        );
        div()
            .id("workspace")
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ToggleCommitPanel, window, cx| {
                this.toggle_commit_panel(window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusCommitMessage, window, cx| {
                this.focus_commit_message(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| {
                this.project.update(cx, |project, cx| {
                    project.reload(cx);
                    project.refresh_changes(cx);
                })
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.page)
            .text_color(theme.text)
            .font_family(theme.font.clone())
            .text_size(px(13.))
            .child(title_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(self.commit_panel_open, |this| {
                        this.child(
                            div()
                                .relative()
                                .flex_none()
                                .w(self.commit_panel_width)
                                .h_full()
                                .pb(px(8.))
                                .child(self.commit_panel.clone()),
                        )
                        .child(div().relative().w(px(0.)).h_full().child(splitter))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pr(px(8.))
                            .pb(px(8.))
                            .when(!self.commit_panel_open, |this| this.pl(px(8.)))
                            .child(
                                div()
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .rounded(theme.radius_large)
                                    .bg(theme.panel)
                                    .border_1()
                                    .border_color(theme.border)
                                    .overflow_hidden()
                                    .child(tabs)
                                    .child(div().flex_1().min_h_0().child(content)),
                            ),
                    ),
            )
            .child(self.toasts.clone())
            .children(self.modal.as_ref().map(|modal| modal.render(cx)))
    }
}

/// Opens a window showing the project at `path`.
pub fn open_window(path: &Path, cx: &mut App) -> Result<WindowHandle<Workspace>> {
    let project = Project::open(path, cx)?;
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
    let bounds = Bounds::centered(None, window_size, cx);
    let window = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(t().app_name)),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(13.))),
            }),
            window_min_size: Some(size(px(720.), px(480.))),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| Workspace::new(project, window, cx)),
    )?;
    Ok(window)
}
