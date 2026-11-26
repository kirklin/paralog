mod colors_page;
mod confirm_page;
mod git_page;
mod log_page;

use std::path::PathBuf;
use std::rc::Rc;

use chrono::Utc;
use chrono_tz::Tz;
use gpui::{
    App, AppContext as _, Bounds, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, IntoElement, KeyContext, Pixels, Render, SharedString, Subscription,
    Task, Window, canvas, div, prelude::*, px,
};
use ui::{
    Accent, ActiveTheme, Appearance, Button, CODE_FONT_SIZES, CheckState, Checkbox, CodeTheme,
    ColorPicker, ColorPickerEvent, FileStatus, Icon, IconName, Look, MODAL_PRIORITY, Picker,
    PickerEvent, PickerOption, Popup, Radio, TextInput, TextInputEvent, Theme, ThemeMode,
};

use super::gpg::GpgSigning;
use super::{
    ChangelistSettings, CommitSettings, ConfirmSettings, EmptyChangelist, FileColors,
    FileHistorySettings, LogSettings, PushSettings, RemoteSettings, UpdateMethod, appearance,
};
use crate::branches::dialogs::ConfirmDialog;
use crate::i18n::{Locale, fill, t};
use crate::project::Project;
use crate::time_zone;

/// A group of settings, listed on the left of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Appearance,
    Code,
    System,
    Changelists,
    Confirmation,
    FileColors,
    Log,
    Git,
}

impl Category {
    /// The settings of the app itself.
    const GENERAL: [Category; 3] = [Category::Appearance, Category::Code, Category::System];
    /// The settings of how the app works with Git, listed under a heading of their own.
    const VERSION_CONTROL: [Category; 5] = [
        Category::Changelists,
        Category::Confirmation,
        Category::FileColors,
        Category::Log,
        Category::Git,
    ];

    fn label(self) -> &'static str {
        match self {
            Category::Appearance => t().appearance,
            Category::Code => t().code_settings,
            Category::System => t().system_settings,
            Category::Changelists => t().changelists_settings,
            Category::Confirmation => t().confirmation,
            Category::FileColors => t().file_colors,
            Category::Log => t().log_settings,
            Category::Git => t().git_settings,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Category::Appearance => "appearance",
            Category::Code => "code",
            Category::System => "system",
            Category::Changelists => "changelists",
            Category::Confirmation => "confirmation",
            Category::FileColors => "file-colors",
            Category::Log => "log",
            Category::Git => "git",
        }
    }
}

/// What testing the Git program found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitCheck {
    Untested,
    Testing,
    Found(String),
    Failed(String),
}

/// The settings were written; a new language shows only after a restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsApplied {
    pub language_changed: bool,
}

/// The settings of the app, and of the project the dialog was opened from, to change and
/// apply together.
pub struct SettingsDialog {
    /// The project whose own settings show beside the app's.
    project: Option<PathBuf>,
    /// How the project's repositories sign commits.
    gpg: Option<Entity<GpgSigning>>,
    category: Category,
    theme: ThemeMode,
    accent: Accent,
    code_theme: CodeTheme,
    code_font_size: f32,
    language: Option<Locale>,
    secondary_time_zone: Option<Tz>,
    /// Where the box that picks the secondary time zone is, for the list to open under it.
    time_zone_bounds: Bounds<Pixels>,
    reopen_projects: bool,
    commit: CommitSettings,
    push: PushSettings,
    remote: RemoteSettings,
    log: LogSettings,
    file_history: FileHistorySettings,
    file_colors: FileColors,
    confirm: ConfirmSettings,
    changelists: ChangelistSettings,
    empty_changelist: EmptyChangelist,
    /// The status whose color the colors page shows.
    color_status: FileStatus,
    color_picker: Entity<ColorPicker>,
    /// The Git program: the project's own while `git_for_project`, every project's otherwise.
    git: Entity<TextInput>,
    git_for_project: bool,
    /// The program every project shares, kept while the field holds the project's own.
    global_git: Option<PathBuf>,
    /// Asks what becomes of the project's own program when the box is cleared.
    asking_about_project_git: bool,
    /// Where `git` is found when no program is named, once it is looked up.
    detected: Option<Option<PathBuf>>,
    large_file_limit: Entity<TextInput>,
    protected: Entity<TextInput>,
    update: Option<UpdateMethod>,
    check: GitCheck,
    problem: Option<SharedString>,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _check_task: Option<Task<()>>,
    _detect_task: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for SettingsDialog {}
impl EventEmitter<SettingsApplied> for SettingsDialog {}

impl Focusable for SettingsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsDialog {
    pub fn new(
        project: Option<Entity<Project>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let gpg = project
            .clone()
            .map(|project| cx.new(|cx| GpgSigning::new(project, cx)));
        let project = project.map(|project| project.read(cx).root().to_path_buf());
        let settings = super::get(cx).clone();
        let state = project
            .as_ref()
            .and_then(|root| settings.project(root))
            .cloned()
            .unwrap_or_default();
        let project_git = project.as_ref().and(state.git.clone());
        let shown_git = project_git.clone().or(settings.git.clone());
        let git = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).with_placeholder(t().git_detecting);
            if let Some(path) = &shown_git {
                input.set_text(path.display().to_string(), cx);
            }
            input
        });
        let large_file_limit = cx.new(|cx| {
            TextInput::new(window, cx).with_text(settings.commit.large_file_limit.to_string())
        });
        let protected = cx.new(|cx| {
            TextInput::new(window, cx)
                .with_text(crate::protected::join(&crate::protected::patterns(&state)))
        });
        let first_color = Theme::new(settings.look(window.appearance()))
            .status_color(FileStatus::Modified)
            .to_rgb();
        let color_picker = cx.new(|cx| ColorPicker::new(first_color, window, cx));
        let forget_problem = |this: &mut Self,
                              _: Entity<TextInput>,
                              event: &TextInputEvent,
                              cx: &mut Context<Self>| {
            if let TextInputEvent::Changed = event {
                this.problem = None;
                cx.notify();
            }
        };
        let subscriptions = vec![
            cx.subscribe(&git, |this, _, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed = event {
                    this.check = GitCheck::Untested;
                    this.problem = None;
                    cx.notify();
                }
            }),
            cx.subscribe(&large_file_limit, forget_problem),
            cx.subscribe(&protected, forget_problem),
            cx.subscribe_in(
                &color_picker,
                window,
                |this, _, event: &ColorPickerEvent, window, cx| {
                    let ColorPickerEvent::Changed(color) = event;
                    this.set_status_color(*color, window, cx);
                },
            ),
        ];
        let detect = cx.background_spawn(async move { vcs::command::find_on_path() });
        let detect_task = cx.spawn(async move |this, cx| {
            let found = detect.await;
            this.update(cx, |this, cx| {
                let placeholder = match &found {
                    Some(path) => fill(t().git_detected, &[("path", &path.display())]),
                    None => fill(t().git_detected, &[("path", &"git")]),
                };
                this.git
                    .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
                this.detected = Some(found);
                cx.notify();
            })
            .ok();
        });
        Self {
            git_for_project: project_git.is_some(),
            global_git: settings.git.clone(),
            asking_about_project_git: false,
            project,
            gpg,
            category: Category::Appearance,
            theme: settings.theme,
            accent: settings.accent,
            code_theme: settings.code_theme,
            code_font_size: settings.code_font_size,
            language: settings.language,
            secondary_time_zone: settings.secondary_time_zone,
            time_zone_bounds: Bounds::default(),
            reopen_projects: settings.reopen_projects,
            commit: settings.commit,
            push: settings.push,
            remote: settings.remote,
            log: settings.log,
            file_history: settings.file_history,
            file_colors: settings.file_colors.clone(),
            confirm: settings.confirm,
            changelists: settings.changelists,
            empty_changelist: state.empty_changelist,
            color_status: FileStatus::Modified,
            color_picker,
            git,
            detected: None,
            large_file_limit,
            protected,
            update: state.update,
            check: GitCheck::Untested,
            problem: None,
            popup: None,
            focus_handle: cx.focus_handle(),
            _check_task: None,
            _detect_task: detect_task,
            _subscriptions: subscriptions,
        }
    }

    pub fn category(&self) -> Category {
        self.category
    }

    /// How the project's repositories sign commits, for a dialog opened from a project.
    pub fn gpg(&self) -> Option<&Entity<GpgSigning>> {
        self.gpg.as_ref()
    }

    pub fn select(&mut self, category: Category, cx: &mut Context<Self>) {
        self.category = category;
        self.popup = None;
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn set_accent(&mut self, accent: Accent, cx: &mut Context<Self>) {
        self.accent = accent;
        cx.notify();
    }

    pub fn set_code_theme(&mut self, code_theme: CodeTheme, cx: &mut Context<Self>) {
        self.code_theme = code_theme;
        cx.notify();
    }

    /// Draws code at `size`, kept within the sizes code can be drawn at.
    pub fn set_code_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.code_font_size = size.clamp(*CODE_FONT_SIZES.start(), *CODE_FONT_SIZES.end());
        cx.notify();
    }

    pub fn set_language(&mut self, language: Option<Locale>, cx: &mut Context<Self>) {
        self.language = language;
        cx.notify();
    }

    pub fn set_secondary_time_zone(&mut self, zone: Option<Tz>, cx: &mut Context<Self>) {
        self.secondary_time_zone = zone;
        cx.notify();
    }

    /// Lists the time zones under their box, to pick the secondary one or none.
    pub fn open_time_zones(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Utc::now();
        let options: Vec<PickerOption> = std::iter::once(PickerOption::new("", t().no_time_zone))
            .chain(time_zone::choices(now).into_iter().map(|zone| {
                PickerOption::new(zone.name(), time_zone::label(zone, now)).detail(zone.name())
            }))
            .collect();
        let chosen = vec![SharedString::from(
            self.secondary_time_zone.map_or("", |zone| zone.name()),
        )];
        let picker = cx.new(|cx| {
            Picker::new(
                options,
                chosen,
                false,
                t().search_time_zones,
                t().no_search_results,
                window,
                cx,
            )
            .width(px(460.))
        });
        let subscription = cx.subscribe(&picker, |this, _, event: &PickerEvent, cx| {
            let PickerEvent::Changed(values) = event;
            if let Some(value) = values.first() {
                let zone = (!value.is_empty()).then(|| {
                    value
                        .parse()
                        .expect("the time zones listed are in the IANA database")
                });
                this.set_secondary_time_zone(zone, cx);
            }
        });
        self.popup = Some(
            Popup::below(
                picker,
                self.time_zone_bounds,
                |this: &mut SettingsDialog| &mut this.popup,
                window,
                cx,
            )
            .keep(subscription),
        );
        cx.notify();
    }

    pub fn set_reopen_projects(&mut self, reopen: bool, cx: &mut Context<Self>) {
        self.reopen_projects = reopen;
        cx.notify();
    }

    pub fn set_update(&mut self, update: Option<UpdateMethod>, cx: &mut Context<Self>) {
        self.update = update;
        cx.notify();
    }

    /// Changes the settings the pages show as `change` does, and forgets the problem shown.
    pub fn change(&mut self, change: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        change(self);
        self.problem = None;
        cx.notify();
    }

    pub fn log_settings(&self) -> LogSettings {
        self.log
    }

    pub fn git_input(&self) -> &Entity<TextInput> {
        &self.git
    }

    pub fn is_git_for_project(&self) -> bool {
        self.git_for_project
    }

    pub fn check(&self) -> &GitCheck {
        &self.check
    }

    pub fn problem(&self) -> Option<&SharedString> {
        self.problem.as_ref()
    }

    /// The Git program the field names, `None` when it is empty.
    fn git_path(&self, cx: &App) -> Option<PathBuf> {
        let text = self.git.read(cx).text().trim().to_owned();
        (!text.is_empty()).then(|| PathBuf::from(text))
    }

    /// The size limit the field holds, when it is a whole number in range.
    fn size_limit(&self, cx: &App) -> Option<u32> {
        self.large_file_limit
            .read(cx)
            .text()
            .trim()
            .parse()
            .ok()
            .filter(|limit| (1..=100_000).contains(limit))
    }

    fn protected_patterns(&self, cx: &App) -> Vec<String> {
        crate::protected::parse(self.protected.read(cx).text())
    }

    /// The program each project uses after applying: every project's, and this project's
    /// own.
    fn chosen_programs(&self, cx: &App) -> (Option<PathBuf>, Option<PathBuf>) {
        let field = self.git_path(cx);
        if self.git_for_project && self.project.is_some() {
            (self.global_git.clone(), field)
        } else {
            (field, None)
        }
    }

    /// Whether anything differs from the settings in use.
    pub fn is_changed(&self, cx: &App) -> bool {
        let settings = super::get(cx);
        let state = self
            .project
            .as_ref()
            .and_then(|root| settings.project(root))
            .cloned()
            .unwrap_or_default();
        let (global, project_git) = self.chosen_programs(cx);
        let commit = CommitSettings {
            large_file_limit: self.size_limit(cx).unwrap_or(self.commit.large_file_limit),
            ..self.commit
        };
        let project_changed = self.project.is_some()
            && (self.update != state.update
                || project_git != state.git
                || self.protected_patterns(cx) != crate::protected::patterns(&state)
                || self.empty_changelist != state.empty_changelist);
        self.theme != settings.theme
            || self.accent != settings.accent
            || self.code_theme != settings.code_theme
            || self.code_font_size != settings.code_font_size
            || self.language != settings.language
            || self.secondary_time_zone != settings.secondary_time_zone
            || self.reopen_projects != settings.reopen_projects
            || global != settings.git
            || commit != settings.commit
            || self.size_limit(cx).is_none()
            || self.push != settings.push
            || self.remote != settings.remote
            || self.log != settings.log
            || self.file_history != settings.file_history
            || self.file_colors != settings.file_colors
            || self.confirm != settings.confirm
            || self.changelists != settings.changelists
            || project_changed
    }

    pub fn file_colors(&self) -> &FileColors {
        &self.file_colors
    }

    pub fn color_picker(&self) -> &Entity<ColorPicker> {
        &self.color_picker
    }

    /// Shows `problem` on the page of `category`.
    fn refuse(&mut self, category: Category, problem: String, cx: &mut Context<Self>) -> bool {
        self.category = category;
        self.problem = Some(problem.into());
        cx.notify();
        false
    }

    /// Writes the settings and puts them to use, unless something in them can't be used.
    /// Tells whether they were written.
    pub fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let git = self.git_path(cx);
        if let Some(path) = &git
            && !path.is_file()
        {
            let problem = fill(t().git_missing, &[("path", &path.display())]);
            return self.refuse(Category::Git, problem, cx);
        }
        let Some(limit) = self.size_limit(cx) else {
            return self.refuse(Category::Git, t().invalid_size_limit.to_owned(), cx);
        };
        let patterns = self.protected_patterns(cx);
        if let Some((pattern, error)) = crate::protected::invalid(&patterns) {
            let problem = fill(
                t().invalid_pattern,
                &[("pattern", &pattern), ("error", &error)],
            );
            return self.refuse(Category::Git, problem, cx);
        }
        self.commit.large_file_limit = limit;
        let language_changed = super::get(cx).language != self.language;
        let (global, project_git) = self.chosen_programs(cx);
        let theme = self.theme;
        let (accent, code_theme, code_font_size) =
            (self.accent, self.code_theme, self.code_font_size);
        let language = self.language;
        let secondary_time_zone = self.secondary_time_zone;
        let reopen = self.reopen_projects;
        let (commit, push, remote) = (self.commit, self.push, self.remote);
        let (log, file_history) = (self.log, self.file_history);
        let (confirm, changelists) = (self.confirm, self.changelists);
        let file_colors = self.file_colors.clone();
        let program = global.clone();
        super::update(cx, move |settings| {
            settings.theme = theme;
            settings.accent = accent;
            settings.code_theme = code_theme;
            settings.code_font_size = code_font_size;
            settings.language = language;
            settings.secondary_time_zone = secondary_time_zone;
            settings.reopen_projects = reopen;
            settings.git = program;
            settings.commit = commit;
            settings.push = push;
            settings.remote = remote;
            settings.log = log;
            settings.file_history = file_history;
            settings.file_colors = file_colors;
            settings.confirm = confirm;
            settings.changelists = changelists;
        });
        vcs::command::set_program(global.clone());
        self.global_git = global;
        if let Some(root) = self.project.clone() {
            let update = self.update;
            let empty_changelist = self.empty_changelist;
            let own = project_git.clone();
            let defaults = crate::protected::DEFAULT_PROTECTED
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>();
            let protected = (patterns != defaults).then_some(patterns);
            super::update_project(cx, &root, move |state| {
                state.update = update;
                state.git = own;
                state.protected_branches = protected;
                state.empty_changelist = empty_changelist;
            });
            vcs::command::set_project_program(&root, project_git);
        }
        cx.emit(SettingsApplied { language_changed });
        cx.notify();
        true
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.apply(cx) {
            cx.emit(DismissEvent);
        }
    }

    /// The look the choices in the dialog make, in `window`.
    fn look(&self, window: &Window) -> Look {
        let appearance = Appearance::resolve(self.theme, window.appearance());
        Look {
            appearance,
            accent: self.accent,
            code_theme: self.code_theme,
            code_font_size: self.code_font_size,
            status_colors: self.file_colors.of(appearance),
        }
    }

    fn render_code(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let entity = cx.entity().downgrade();
        let (pick_theme, pick_size) = (entity.clone(), entity);
        let row = |label: &'static str| {
            div().flex().items_center().gap(px(12.)).child(
                div()
                    .w(px(36.))
                    .text_color(theme.text_secondary)
                    .child(label),
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                row(t().code_font).child(
                    div()
                        .font_family(theme.mono_font.clone())
                        .child(ui::CODE_FONT),
                ),
            )
            .child(row(t().code_font_size).child(appearance::font_size_stepper(
                "settings-code-size",
                self.code_font_size,
                &theme,
                Rc::new(move |size, _, cx| {
                    pick_size
                        .update(cx, |this, cx| this.set_code_font_size(size, cx))
                        .ok();
                }),
            )))
            .child(div().h(px(2.)))
            .child(section_title(t().code_theme))
            .child(appearance::code_theme_picker(
                "settings-code-theme",
                self.code_theme,
                Rc::new(move |code_theme, _, cx| {
                    pick_theme
                        .update(cx, |this, cx| this.set_code_theme(code_theme, cx))
                        .ok();
                }),
            ))
            .child(appearance::code_preview(self.look(window), &theme))
    }

    fn render_appearance(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let entity = cx.entity().downgrade();
        let accents = appearance::accent_picker(
            "settings-accent",
            self.accent,
            self.look(window).appearance,
            &theme,
            Rc::new(move |accent, _, cx| {
                entity
                    .update(cx, |this, cx| this.set_accent(accent, cx))
                    .ok();
            }),
        );
        let theme_choice = |id: &'static str, label: &'static str, mode: ThemeMode| {
            Radio::new(id, self.theme == mode)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_theme(mode, cx)))
        };
        let language_choice = |id: &'static str, label: &'static str, language: Option<Locale>| {
            Radio::new(id, self.language == language)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_language(language, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section_title(t().theme))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(theme_choice(
                        "settings-theme-system",
                        t().follow_system,
                        ThemeMode::System,
                    ))
                    .child(theme_choice(
                        "settings-theme-light",
                        t().light_theme,
                        ThemeMode::Light,
                    ))
                    .child(theme_choice(
                        "settings-theme-dark",
                        t().dark_theme,
                        ThemeMode::Dark,
                    )),
            )
            .child(div().h(px(6.)))
            .child(section_title(t().accent_color))
            .child(accents)
            .child(div().h(px(6.)))
            .child(section_title(t().language))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(language_choice(
                        "settings-language-system",
                        t().follow_system,
                        None,
                    ))
                    .child(language_choice(
                        "settings-language-zh",
                        t().chinese,
                        Some(Locale::ZhCn),
                    ))
                    .child(language_choice(
                        "settings-language-en",
                        t().english,
                        Some(Locale::En),
                    )),
            )
            .child(hint(t().language_restart, cx))
    }

    /// The device's time zone, which the system decides, and the box to pick the secondary
    /// one from.
    fn render_time_zones(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let now = Utc::now();
        let field = || {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .w(px(420.))
                .h(px(28.))
                .px(px(8.))
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
        };
        let label = |text: &'static str| div().text_color(theme.text_secondary).child(text);
        let secondary = match self.secondary_time_zone {
            Some(zone) => time_zone::label(zone, now),
            None => t().no_time_zone.to_owned(),
        };
        let view = cx.entity();
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label(t().device_time_zone))
            .child(
                field()
                    .debug_selector(|| "settings-device-time-zone".to_owned())
                    .bg(theme.hover)
                    .text_color(theme.text_muted)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(time_zone::label(time_zone::device(), now)),
                    ),
            )
            .child(hint(t().device_time_zone_hint, cx))
            .child(div().h(px(4.)))
            .child(label(t().secondary_time_zone))
            .child(
                field()
                    .id("settings-secondary-time-zone")
                    .debug_selector(|| "settings-secondary-time-zone".to_owned())
                    .relative()
                    .bg(theme.field)
                    .cursor_pointer()
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                view.update(cx, |this, _| this.time_zone_bounds = bounds)
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(div().flex_1().truncate().child(secondary))
                    .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                    .on_click(cx.listener(|this, _, window, cx| this.open_time_zones(window, cx))),
            )
            .child(hint(t().secondary_time_zone_hint, cx))
    }

    fn render_system(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                Checkbox::new(
                    "settings-reopen-projects",
                    CheckState::from_bool(self.reopen_projects),
                )
                .label(t().reopen_projects)
                .on_click(cx.listener(|this, _, _, cx| {
                    let reopen = !this.reopen_projects;
                    this.set_reopen_projects(reopen, cx)
                })),
            )
            .child(group(t().time_zone, cx).child(self.render_time_zones(cx)))
    }

    /// A box that turns a setting on or off with `flip`.
    fn toggle(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        checked: bool,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self) + 'static,
    ) -> Checkbox {
        Checkbox::new(id, CheckState::from_bool(checked))
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| this.change(&flip, cx)))
    }
}

/// Asks whether to restart the app so that a new language shows.
pub fn restart_question(cx: &mut App) -> Entity<ConfirmDialog> {
    cx.new(|cx| {
        ConfirmDialog::new(
            t().restart_title,
            t().restart_detail,
            t().restart,
            |_, cx| crate::windows::restart(cx),
            cx,
        )
        .harmless()
    })
}

fn section_title(text: &'static str) -> impl IntoElement {
    div().font_weight(FontWeight::SEMIBOLD).child(text)
}

/// A titled part of a page: its title with a rule after it, then its settings.
fn group(title: &'static str, cx: &App) -> Div {
    div().flex().flex_col().gap(px(10.)).pt(px(4.)).child(
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().flex_1().h(px(1.)).bg(cx.theme().border)),
    )
}

/// Settings that belong to the one above them, set in from the left.
fn indented() -> Div {
    div().flex().flex_col().gap(px(10.)).pl(px(20.))
}

fn hint(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().text_muted)
        .child(text.into())
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let category_row = |category: Category, cx: &mut Context<Self>| {
            let selected = self.category == category;
            div()
                .id(category.id())
                .debug_selector(move || format!("settings-category-{}", category.id()))
                .flex()
                .items_center()
                .h(px(28.))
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
                .child(category.label())
                .on_click(cx.listener(move |this, _, _, cx| this.select(category, cx)))
        };
        let general: Vec<_> = Category::GENERAL
            .into_iter()
            .map(|category| category_row(category, cx))
            .collect();
        let version_control: Vec<_> = Category::VERSION_CONTROL
            .into_iter()
            .map(|category| category_row(category, cx))
            .collect();
        let content = match self.category {
            Category::Appearance => self.render_appearance(window, cx).into_any_element(),
            Category::Code => self.render_code(window, cx).into_any_element(),
            Category::System => self.render_system(cx).into_any_element(),
            Category::Changelists => self.render_changelists(cx).into_any_element(),
            Category::Confirmation => self.render_confirmation(cx).into_any_element(),
            Category::FileColors => self.render_colors(window, cx).into_any_element(),
            Category::Log => self.render_log(cx).into_any_element(),
            Category::Git => self.render_git(cx).into_any_element(),
        };
        let changed = self.is_changed(cx);
        ui::dialog_panel(t().settings_title, px(760.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                div()
                    .flex()
                    .h(px(480.))
                    .px(px(20.))
                    .pt(px(4.))
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(150.))
                            .gap(px(2.))
                            .children(general)
                            .child(
                                div()
                                    .pt(px(10.))
                                    .pb(px(4.))
                                    .px(px(10.))
                                    .text_size(px(12.))
                                    .text_color(theme.text_muted)
                                    .child(t().version_control),
                            )
                            .children(version_control),
                    )
                    .child(div().w(px(1.)).h_full().bg(theme.border))
                    .child(
                        div()
                            .id("settings-content")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .pr(px(6.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.category.label()),
                            )
                            .child(content)
                            .child(div().h(px(8.))),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("settings-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("settings-apply")
                            .label(t().apply)
                            .disabled(!changed)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.apply(cx);
                            })),
                    )
                    .child(
                        Button::new("settings-confirm")
                            .primary()
                            .label(t().ok)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
            .children(
                self.popup
                    .as_ref()
                    .map(|popup| popup.render_above(MODAL_PRIORITY)),
            )
    }
}
