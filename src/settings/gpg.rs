use gpui::{
    App, ClickEvent, Context, Entity, FontWeight, IntoElement, Render, SharedString, Task, Window,
    div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox, IconName, MODAL_PRIORITY, Menu, Popup};
use vcs::command::Console;
use vcs::gpg::{SigningConfig, SigningKey};

use crate::i18n::{fill, t};
use crate::project::Project;

/// What was read about signing commits: the configuration of each repository and the keys
/// GnuPG can sign with.
struct Reading {
    configs: Vec<SigningConfig>,
    /// The keys, or why GnuPG couldn't list them.
    keys: Result<Vec<SigningKey>, String>,
}

/// How a repository is to sign its commits once the change is applied.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Draft {
    sign: bool,
    key: Option<String>,
}

impl Draft {
    fn of(config: &SigningConfig) -> Self {
        Self {
            sign: config.sign,
            key: config.key.clone(),
        }
    }
}

/// How the repositories of a project sign their commits, with a way to change it.
pub struct GpgSigning {
    project: Entity<Project>,
    /// What was read, or why the configuration couldn't be read; `None` while it is read.
    reading: Option<Result<Reading, String>>,
    /// The change being made, one draft per repository; `None` while nothing changes.
    drafts: Option<Vec<Draft>>,
    /// The repository whose signing the controls change.
    chosen: usize,
    /// Why applying the change failed.
    problem: Option<String>,
    popup: Option<Popup>,
    _task: Option<Task<()>>,
}

impl GpgSigning {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let mut signing = Self {
            project,
            reading: None,
            drafts: None,
            chosen: 0,
            problem: None,
            popup: None,
            _task: None,
        };
        signing.read(cx);
        signing
    }

    /// The root and the name of each repository, with the console their commands go to.
    fn repositories(&self, cx: &App) -> (Vec<(std::path::PathBuf, String)>, Console) {
        let project = self.project.read(cx);
        let repos = project
            .repos()
            .iter()
            .map(|state| {
                (
                    state.repo.root().to_path_buf(),
                    state.repo.name().to_owned(),
                )
            })
            .collect();
        (repos, project.console().clone())
    }

    /// Reads the configuration of every repository and the keys GnuPG has.
    fn read(&mut self, cx: &mut Context<Self>) {
        let (repos, console) = self.repositories(cx);
        let read = cx.background_spawn(async move {
            let configs = repos
                .iter()
                .map(|(root, name)| vcs::gpg::signing_config(root, name, &console))
                .collect::<anyhow::Result<Vec<_>>>()?;
            let program = configs
                .first()
                .map_or_else(|| "gpg".to_owned(), |config| config.program.clone());
            let keys = vcs::gpg::signing_keys(&program).map_err(|error| format!("{error:#}"));
            anyhow::Ok(Reading { configs, keys })
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let reading = read.await;
            this.update(cx, |this, cx| {
                this.reading = Some(reading.map_err(|error| format!("{error:#}")));
                cx.notify();
            })
            .ok();
        }));
    }

    fn read_so_far(&self) -> Option<&Reading> {
        self.reading
            .as_ref()
            .and_then(|reading| reading.as_ref().ok())
    }

    /// The key `id` as people tell it apart: its user and its id.
    fn key_name(&self, id: &str) -> String {
        let user = self
            .read_so_far()
            .and_then(|reading| reading.keys.as_ref().ok())
            .and_then(|keys| keys.iter().find(|key| key.id == id))
            .map(|key| key.user.clone());
        match user {
            Some(user) => format!("{user}（{id}）"),
            None => id.to_owned(),
        }
    }

    /// How the repositories sign their commits, in a few words, and what keeps signing from
    /// working when something does.
    pub fn status(&self) -> (String, Option<String>) {
        let reading = match &self.reading {
            None => return (t().gpg_reading.to_owned(), None),
            Some(Err(error)) => return (String::new(), Some(error.clone())),
            Some(Ok(reading)) => reading,
        };
        let total = reading.configs.len();
        let signing: Vec<&SigningConfig> = reading
            .configs
            .iter()
            .filter(|config| config.sign)
            .collect();
        let summary = if signing.is_empty() {
            t().gpg_not_configured.to_owned()
        } else if signing.len() < total {
            fill(
                t().gpg_some_repos,
                &[("count", &signing.len()), ("total", &total)],
            )
        } else if signing.iter().any(|config| config.key.is_none()) {
            t().gpg_no_key.to_owned()
        } else if signing.iter().any(|config| config.key != signing[0].key) {
            t().gpg_different_keys.to_owned()
        } else {
            let key = signing[0].key.as_deref().unwrap_or_default();
            fill(t().gpg_signed_with, &[("key", &self.key_name(key))])
        };
        let problem = match &reading.keys {
            _ if signing.is_empty() => None,
            Ok(keys) if keys.is_empty() => Some(t().gpg_no_private_keys.to_owned()),
            Ok(_) => None,
            Err(error) => Some(fill(t().gpg_cannot_run, &[("error", error)])),
        };
        (summary, problem)
    }

    pub fn is_editing(&self) -> bool {
        self.drafts.is_some()
    }

    /// Shows the controls that change how the repositories sign.
    pub fn edit(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = self.read_so_far() else {
            return;
        };
        self.drafts = Some(reading.configs.iter().map(Draft::of).collect());
        self.chosen = 0;
        self.problem = None;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.drafts = None;
        self.problem = None;
        self.popup = None;
        cx.notify();
    }

    /// Changes the signing of repository `repo` from now on.
    pub fn choose_repo(&mut self, repo: usize, cx: &mut Context<Self>) {
        self.chosen = repo;
        self.popup = None;
        cx.notify();
    }

    /// Turns signing on or off for the chosen repository; turned on, it signs with its key or
    /// the first key GnuPG has.
    pub fn toggle_signing(&mut self, cx: &mut Context<Self>) {
        let first_key = self
            .read_so_far()
            .and_then(|reading| reading.keys.as_ref().ok())
            .and_then(|keys| keys.first())
            .map(|key| key.id.clone());
        let chosen = self.chosen;
        if let Some(draft) = self
            .drafts
            .as_mut()
            .and_then(|drafts| drafts.get_mut(chosen))
        {
            draft.sign = !draft.sign;
            if draft.sign && draft.key.is_none() {
                draft.key = first_key;
            }
        }
        cx.notify();
    }

    /// Signs the commits of the chosen repository with key `id`.
    pub fn choose_key(&mut self, id: String, cx: &mut Context<Self>) {
        let chosen = self.chosen;
        if let Some(draft) = self
            .drafts
            .as_mut()
            .and_then(|drafts| drafts.get_mut(chosen))
        {
            draft.key = Some(id);
        }
        cx.notify();
    }

    /// The repositories whose signing the change makes different, each with the key it signs
    /// with from then on, `None` for not signing. A repository to sign without a key yet is
    /// left out.
    fn changes(&self) -> Vec<(usize, Option<String>)> {
        let (Some(reading), Some(drafts)) = (self.read_so_far(), &self.drafts) else {
            return Vec::new();
        };
        drafts
            .iter()
            .zip(&reading.configs)
            .enumerate()
            .filter_map(|(repo, (draft, config))| {
                if *draft == Draft::of(config) || (!draft.sign && !config.sign) {
                    return None;
                }
                match (draft.sign, &draft.key) {
                    (true, Some(key)) => Some((repo, Some(key.clone()))),
                    (true, None) => None,
                    (false, _) => Some((repo, None)),
                }
            })
            .collect()
    }

    /// Whether a repository is to sign without a key to sign with.
    fn lacks_key(&self) -> bool {
        self.drafts
            .as_ref()
            .is_some_and(|drafts| drafts.iter().any(|draft| draft.sign && draft.key.is_none()))
    }

    /// The commands applying the change runs, as they would be typed.
    pub fn commands(&self, cx: &App) -> Vec<String> {
        let many = self.project.read(cx).repos().len() > 1;
        let names = self.repositories(cx).0;
        self.changes()
            .into_iter()
            .flat_map(|(repo, key)| {
                let name = names[repo].1.clone();
                vcs::gpg::signing_commands(key.as_deref())
                    .into_iter()
                    .map(move |args| {
                        let command = format!("git {}", args.join(" "));
                        if many {
                            format!("{name}: {command}")
                        } else {
                            command
                        }
                    })
            })
            .collect()
    }

    /// Writes the change to the configuration of each repository it changes, then reads it
    /// again.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if self.lacks_key() {
            self.problem = Some(t().gpg_needs_key.to_owned());
            cx.notify();
            return;
        }
        let changes = self.changes();
        let (repos, console) = self.repositories(cx);
        let write = cx.background_spawn(async move {
            for (repo, key) in changes {
                let (root, name) = &repos[repo];
                vcs::gpg::set_signing(root, key.as_deref(), name, &console)?;
            }
            anyhow::Ok(())
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let written = write.await;
            this.update(cx, |this, cx| {
                match written {
                    Ok(()) => {
                        this.drafts = None;
                        this.problem = None;
                        this.read(cx);
                    }
                    Err(error) => this.problem = Some(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn open_keys(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keys) = self
            .read_so_far()
            .and_then(|reading| reading.keys.as_ref().ok())
            .cloned()
        else {
            return;
        };
        let chosen_key = self
            .drafts
            .as_ref()
            .and_then(|drafts| drafts.get(self.chosen))
            .and_then(|draft| draft.key.clone());
        let signing = cx.entity().downgrade();
        let menu = Menu::build(window, cx, |mut menu| {
            for key in keys {
                let signing = signing.clone();
                let checked = chosen_key.as_deref() == Some(key.id.as_str());
                let label = format!("{}（{}）", key.user, key.id);
                menu = menu.toggle(label, checked, move |_, cx| {
                    signing
                        .update(cx, |this, cx| this.choose_key(key.id.clone(), cx))
                        .ok();
                });
            }
            menu
        });
        self.popup = Some(Popup::at(
            menu,
            event.position(),
            |this: &mut GpgSigning| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_editor(&self, drafts: &[Draft], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let reading = self.read_so_far();
        let names = self.repositories(cx).0;
        let draft = drafts[self.chosen].clone();
        let keys = reading.map(|reading| reading.keys.clone());
        let commands = self.commands(cx);
        let draft_text = |draft: &Draft| -> String {
            match (&draft.sign, &draft.key) {
                (false, _) => t().gpg_unsigned.to_owned(),
                (true, Some(key)) => key.clone(),
                (true, None) => t().gpg_no_key.to_owned(),
            }
        };
        let repo_rows: Vec<_> = if drafts.len() > 1 {
            drafts
                .iter()
                .enumerate()
                .map(|(repo, draft)| {
                    let selected = repo == self.chosen;
                    div()
                        .id(("gpg-repo", repo))
                        .debug_selector(move || format!("gpg-repo-{repo}"))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .h(px(26.))
                        .px(px(8.))
                        .rounded(theme.radius)
                        .cursor_pointer()
                        .when(selected, |this| this.bg(theme.selected))
                        .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                        .child(names[repo].1.clone())
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.text_muted)
                                .child(draft_text(draft)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_repo(repo, cx)))
                })
                .collect()
        } else {
            Vec::new()
        };
        let key_control = match keys {
            Some(Err(error)) => div()
                .text_color(theme.danger_text)
                .child(fill(t().gpg_cannot_run, &[("error", &error)]))
                .into_any_element(),
            Some(Ok(keys)) if keys.is_empty() => div()
                .text_color(theme.danger_text)
                .child(t().gpg_no_private_keys)
                .into_any_element(),
            _ => {
                let label = draft
                    .key
                    .as_deref()
                    .map_or_else(|| t().gpg_choose_key.to_owned(), |key| self.key_name(key));
                Button::new("gpg-key")
                    .small()
                    .label(label)
                    .trailing_icon(IconName::ChevronDown)
                    .disabled(!draft.sign)
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.open_keys(event, window, cx)
                    }))
                    .into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(12.))
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .children(repo_rows)
            .child(
                Checkbox::new("gpg-sign", CheckState::from_bool(draft.sign))
                    .label(t().gpg_sign_commits)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_signing(cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(20.))
                    .child(t().gpg_key_label)
                    .child(key_control),
            )
            .when(!commands.is_empty(), |this| {
                this.child(
                    div()
                        .debug_selector(|| "gpg-commands".to_owned())
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .p(px(10.))
                        .rounded(theme.radius)
                        .bg(theme.code_background)
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.text_secondary)
                                .child(t().gpg_commands),
                        )
                        .children(commands.into_iter().map(|command| {
                            div()
                                .font_family(theme.mono_font.clone())
                                .text_size(px(12.))
                                .child(command)
                        })),
                )
            })
            .children(self.problem.clone().map(|problem| {
                div()
                    .debug_selector(|| "gpg-problem".to_owned())
                    .text_color(theme.danger_text)
                    .child(problem)
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        Button::new("gpg-cancel")
                            .small()
                            .label(t().cancel)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        Button::new("gpg-apply")
                            .small()
                            .primary()
                            .label(t().apply)
                            .disabled(self.changes().is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            )
    }
}

impl Render for GpgSigning {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (summary, problem) = self.status();
        let editor = self
            .drafts
            .clone()
            .map(|drafts| self.render_editor(&drafts, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        Button::new("gpg-configure")
                            .label(t().configure_gpg)
                            .disabled(self.read_so_far().is_none() || self.is_editing())
                            .on_click(cx.listener(|this, _, _, cx| this.edit(cx))),
                    )
                    .child(
                        div()
                            .debug_selector(|| "gpg-status".to_owned())
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.text_secondary)
                            .child(SharedString::from(summary)),
                    ),
            )
            .children(problem.map(|problem| {
                div()
                    .debug_selector(|| "gpg-status-problem".to_owned())
                    .text_color(theme.danger_text)
                    .font_weight(FontWeight::MEDIUM)
                    .child(problem)
            }))
            .children(editor)
            .children(
                self.popup
                    .as_ref()
                    .map(|popup| popup.render_above(MODAL_PRIORITY)),
            )
    }
}
