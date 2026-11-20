use std::path::PathBuf;

use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyContext, Render, SharedString, Task, Window, div, prelude::*, px,
};
use ui::{
    ActiveTheme, Button, CheckState, Checkbox, Icon, IconName, InputField, Radio, TextInput,
    TextInputEvent, ThemeMode,
};

use super::UpdateMethod;
use crate::branches::dialogs::ConfirmDialog;
use crate::i18n::{Locale, fill, t};

/// A group of settings, listed on the left of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Appearance,
    System,
    Git,
}

impl Category {
    const ALL: [Category; 3] = [Category::Appearance, Category::System, Category::Git];

    fn label(self) -> &'static str {
        match self {
            Category::Appearance => t().appearance,
            Category::System => t().system_settings,
            Category::Git => t().git_settings,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Category::Appearance => "appearance",
            Category::System => "system",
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
    category: Category,
    theme: ThemeMode,
    language: Option<Locale>,
    reopen_projects: bool,
    git: Entity<TextInput>,
    update: Option<UpdateMethod>,
    check: GitCheck,
    problem: Option<SharedString>,
    focus_handle: FocusHandle,
    _check_task: Option<Task<()>>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<DismissEvent> for SettingsDialog {}
impl EventEmitter<SettingsApplied> for SettingsDialog {}

impl Focusable for SettingsDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsDialog {
    pub fn new(project: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = super::get(cx).clone();
        let update = project
            .as_ref()
            .and_then(|root| settings.project(root))
            .and_then(|state| state.update);
        let git = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).with_placeholder(t().git_path_placeholder);
            if let Some(path) = &settings.git {
                input.set_text(path.display().to_string(), cx);
            }
            input
        });
        let subscription = cx.subscribe(&git, |this, _, event: &TextInputEvent, cx| {
            if let TextInputEvent::Changed = event {
                this.check = GitCheck::Untested;
                this.problem = None;
                cx.notify();
            }
        });
        Self {
            project,
            category: Category::Appearance,
            theme: settings.theme,
            language: settings.language,
            reopen_projects: settings.reopen_projects,
            git,
            update,
            check: GitCheck::Untested,
            problem: None,
            focus_handle: cx.focus_handle(),
            _check_task: None,
            _subscription: subscription,
        }
    }

    pub fn category(&self) -> Category {
        self.category
    }

    pub fn select(&mut self, category: Category, cx: &mut Context<Self>) {
        self.category = category;
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeMode, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn set_language(&mut self, language: Option<Locale>, cx: &mut Context<Self>) {
        self.language = language;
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

    pub fn git_input(&self) -> &Entity<TextInput> {
        &self.git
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

    /// Runs the Git program the field names and shows the version it reports.
    pub fn test_git(&mut self, cx: &mut Context<Self>) {
        let program = self.git_path(cx).unwrap_or_else(|| PathBuf::from("git"));
        self.check = GitCheck::Testing;
        let version = cx.background_spawn(async move { vcs::command::version(&program) });
        self._check_task = Some(cx.spawn(async move |this, cx| {
            let result = version.await;
            this.update(cx, |this, cx| {
                this.check = match result {
                    Ok(version) => GitCheck::Found(version),
                    Err(error) => GitCheck::Failed(format!("{error:#}")),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Whether anything differs from the settings in use.
    pub fn is_changed(&self, cx: &App) -> bool {
        let settings = super::get(cx);
        let update = self
            .project
            .as_ref()
            .and_then(|root| settings.project(root))
            .and_then(|state| state.update);
        self.theme != settings.theme
            || self.language != settings.language
            || self.reopen_projects != settings.reopen_projects
            || self.git_path(cx) != settings.git
            || self.update != update
    }

    /// Writes the settings and puts them to use, unless the Git program named can't be
    /// found. Tells whether they were written.
    pub fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        let git = self.git_path(cx);
        if let Some(path) = &git
            && !path.is_file()
        {
            self.category = Category::Git;
            self.problem = Some(fill(t().git_missing, &[("path", &path.display())]).into());
            cx.notify();
            return false;
        }
        let language_changed = super::get(cx).language != self.language;
        let theme = self.theme;
        let language = self.language;
        let reopen = self.reopen_projects;
        let program = git.clone();
        super::update(cx, move |settings| {
            settings.theme = theme;
            settings.language = language;
            settings.reopen_projects = reopen;
            settings.git = program;
        });
        vcs::command::set_program(git);
        if let Some(root) = self.project.clone() {
            let update = self.update;
            super::update_project(cx, &root, |state| state.update = update);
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

    fn render_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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

    fn render_system(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div().flex().flex_col().gap(px(10.)).child(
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
    }

    fn render_git(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let result = match &self.check {
            GitCheck::Untested => None,
            GitCheck::Testing => Some(
                div()
                    .text_color(theme.text_muted)
                    .child(t().testing_git)
                    .into_any_element(),
            ),
            GitCheck::Found(version) => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(theme.success_text)
                    .child(Icon::new(IconName::Check).size(px(14.)))
                    .child(fill(t().git_version, &[("version", version)]))
                    .into_any_element(),
            ),
            GitCheck::Failed(error) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(theme.danger_text)
                            .child(Icon::new(IconName::CircleAlert).size(px(14.)))
                            .child(t().git_failed),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(error.clone()),
                    )
                    .into_any_element(),
            ),
        };
        let update_choice =
            |id: &'static str, label: &'static str, update: Option<UpdateMethod>| {
                Radio::new(id, self.update == update)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_update(update, cx)))
            };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section_title(t().git_path))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(InputField::new(&self.git)))
                    .child(
                        Button::new("settings-test-git")
                            .label(t().test_git)
                            .disabled(self.check == GitCheck::Testing)
                            .on_click(cx.listener(|this, _, _, cx| this.test_git(cx))),
                    ),
            )
            .children(result)
            .children(self.problem.clone().map(|problem| {
                div()
                    .debug_selector(|| "settings-problem".to_owned())
                    .text_color(theme.danger_text)
                    .child(problem)
            }))
            .when(self.project.is_some(), |this| {
                this.child(div().h(px(6.)))
                    .child(section_title(t().update_method))
                    .child(
                        div()
                            .flex()
                            .gap(px(18.))
                            .child(update_choice(
                                "settings-update-ask",
                                t().ask_every_time,
                                None,
                            ))
                            .child(update_choice(
                                "settings-update-merge",
                                t().merge,
                                Some(UpdateMethod::Merge),
                            ))
                            .child(update_choice(
                                "settings-update-rebase",
                                t().rebase,
                                Some(UpdateMethod::Rebase),
                            )),
                    )
                    .child(hint(t().project_only, cx))
            })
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

fn hint(text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().text_muted)
        .child(text)
}

impl Render for SettingsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let categories = Category::ALL.map(|category| {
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
        });
        let content = match self.category {
            Category::Appearance => self.render_appearance(cx).into_any_element(),
            Category::System => self.render_system(cx).into_any_element(),
            Category::Git => self.render_git(cx).into_any_element(),
        };
        let changed = self.is_changed(cx);
        ui::dialog_panel(t().settings_title, px(640.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                div()
                    .flex()
                    .h(px(320.))
                    .px(px(20.))
                    .pt(px(4.))
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(140.))
                            .gap(px(2.))
                            .children(categories),
                    )
                    .child(div().w(px(1.)).h_full().bg(theme.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.category.label()),
                            )
                            .child(content),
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
    }
}
