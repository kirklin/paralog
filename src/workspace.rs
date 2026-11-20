use std::path::Path;

use anyhow::Result;
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    Render, SharedString, Subscription, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, div, point, prelude::*, px, size,
};
use ui::{ActiveTheme, Appearance, Button, Icon, IconName, ThemeMode};

use crate::i18n::{fill, t};
use crate::log::LogView;
use crate::project::Project;

pub const TITLE_BAR_HEIGHT: gpui::Pixels = px(40.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Log,
}

/// The root of a window: the title bar, the tabs and the panel of the active tab.
pub struct Workspace {
    project: Entity<Project>,
    log: Entity<LogView>,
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
        let subscriptions = vec![
            cx.observe_window_appearance(window, |this, window, cx| {
                this.apply_appearance(window, cx)
            }),
            cx.observe(&project, |_, _, cx| cx.notify()),
        ];
        let mut workspace = Self {
            project,
            log,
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
        let project_for_refresh = self.project.clone();
        div()
            .id("title-bar")
            .flex()
            .flex_none()
            .items_center()
            .h(TITLE_BAR_HEIGHT)
            .pl(px(84.))
            .pr(px(10.))
            .gap(px(10.))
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
                        project_for_refresh.update(cx, |project, cx| project.reload(cx))
                    }),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(38.))
            .px(px(8.))
            .gap(px(2.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("tab-log")
                    .ghost()
                    .small()
                    .label(t().tab_log)
                    .selected(self.active_tab == Tab::Log),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let title_bar = self.render_title_bar(cx);
        let tabs = self.render_tabs(cx);
        div()
            .id("workspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.page)
            .text_color(theme.text)
            .font_family(theme.font.clone())
            .text_size(px(13.))
            .child(title_bar)
            .child(
                div().flex_1().min_h_0().px(px(8.)).pb(px(8.)).child(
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
                        .child(div().flex_1().min_h_0().child(match self.active_tab {
                            Tab::Log => self.log.clone(),
                        })),
                ),
            )
    }
}

/// Opens a window showing the project at `path`.
pub fn open_window(path: &Path, cx: &mut App) -> Result<WindowHandle<Workspace>> {
    let project = Project::open(path, cx)?;
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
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
