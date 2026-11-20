use gpui::{
    App, AppContext as _, ClickEvent, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyContext, Pixels, Point, Render, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use ui::{
    ActiveTheme, Button, CheckState, Checkbox, IconName, InputField, MODAL_PRIORITY, Menu, Popup,
    Radio, TextInput, TextInputEvent,
};

use super::askpass::{self, Request};
use super::{PullSpec, PushSpec, RemoteCommand, operations};
use crate::i18n::{fill, t};
use crate::project::Project;

fn field_label(text: &str, cx: &App) -> gpui::Div {
    div()
        .w(px(64.))
        .flex_none()
        .text_size(px(12.))
        .text_color(cx.theme().text_secondary)
        .child(text.to_owned())
}

/// Says the remote turned a push down and offers to take its commits in first, or to push
/// over them.
pub struct PushRejectedDialog {
    project: Entity<Project>,
    pushes: Vec<PushSpec>,
    attempts: u8,
    /// Remember the way chosen and update without asking from now on.
    remember: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for PushRejectedDialog {}

impl Focusable for PushRejectedDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PushRejectedDialog {
    pub fn new(
        project: Entity<Project>,
        pushes: Vec<PushSpec>,
        attempts: u8,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            project,
            pushes,
            attempts,
            remember: false,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn set_remember(&mut self, remember: bool, cx: &mut Context<Self>) {
        self.remember = remember;
        cx.notify();
    }

    /// Whether the push can go over the remote's commits: one branch, not a protected one.
    fn can_force(&self, cx: &App) -> bool {
        let project = self.project.read(cx);
        let protected =
            crate::protected::ProtectedBranches::of(&crate::settings::project(cx, project.root()));
        matches!(self.pushes.as_slice(), [push] if !protected.matches(&push.target))
    }

    /// Pushes over the commits the remote has, keeping them only if nobody pushed since
    /// they were fetched.
    pub fn force(&mut self, cx: &mut Context<Self>) {
        if !self.can_force(cx) {
            return;
        }
        let pushes = std::mem::take(&mut self.pushes)
            .into_iter()
            .map(|push| PushSpec {
                force: true,
                ..push
            })
            .collect();
        let command = RemoteCommand::PushNow(pushes);
        self.project.update(cx, |project, cx| {
            project.run_operation(
                command.title(),
                move |context| operations::run(context, command),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }

    pub fn choose(&mut self, rebase: bool, cx: &mut Context<Self>) {
        if self.remember {
            let root = self.project.read(cx).root().to_path_buf();
            crate::settings::update(cx, |settings| settings.push.update_when_rejected = true);
            crate::settings::update_project(cx, &root, |state| {
                state.update = Some(crate::settings::UpdateMethod::from_rebase(rebase))
            });
        }
        let command = RemoteCommand::UpdateAndPush {
            pushes: std::mem::take(&mut self.pushes),
            rebase,
            attempts: self.attempts,
        };
        self.project.update(cx, |project, cx| {
            project.run_operation(
                command.title(),
                move |context| operations::run(context, command),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }
}

impl Render for PushRejectedDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let target = self
            .pushes
            .first()
            .map(|push| format!("{}/{}", push.remote, push.target))
            .unwrap_or_default();
        let can_force = self.can_force(cx);
        let several = self.pushes.len() > 1;
        ui::dialog_panel(t().push_rejected_title, px(500.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.choose(true, cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(cx.theme().text_secondary)
                            .child(fill(t().push_rejected_detail, &[("target", &target)])),
                    )
                    .when(!can_force && !several, |this| {
                        this.child(
                            div()
                                .text_size(px(12.))
                                .text_color(cx.theme().text_muted)
                                .child(fill(t().force_push_prohibited, &[("target", &target)])),
                        )
                    })
                    .child(
                        Checkbox::new(
                            "rejected-remember",
                            ui::CheckState::from_bool(self.remember),
                        )
                        .label(t().remember_update_method)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let remember = !this.remember;
                            this.set_remember(remember, cx)
                        })),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("rejected-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .when(can_force, |this| {
                        this.child(
                            Button::new("rejected-force")
                                .danger()
                                .label(t().force_push)
                                .on_click(cx.listener(|this, _, _, cx| this.force(cx))),
                        )
                    })
                    .child(
                        Button::new("rejected-merge")
                            .label(t().merge)
                            .on_click(cx.listener(|this, _, _, cx| this.choose(false, cx))),
                    )
                    .child(
                        Button::new("rejected-rebase")
                            .primary()
                            .label(t().rebase)
                            .on_click(cx.listener(|this, _, _, cx| this.choose(true, cx))),
                    ),
            )
    }
}

/// A choice in the pull dialog that changes how git pulls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullOption {
    Rebase,
    FfOnly,
    NoFf,
    Squash,
    NoCommit,
}

impl PullOption {
    pub const ALL: [PullOption; 5] = [
        Self::Rebase,
        Self::FfOnly,
        Self::NoFf,
        Self::Squash,
        Self::NoCommit,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Rebase => "pull-rebase",
            Self::FfOnly => "pull-ff-only",
            Self::NoFf => "pull-no-ff",
            Self::Squash => "pull-squash",
            Self::NoCommit => "pull-no-commit",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rebase => t().option_rebase,
            Self::FfOnly => t().option_ff_only,
            Self::NoFf => t().option_no_ff,
            Self::Squash => t().option_squash,
            Self::NoCommit => t().option_no_commit,
        }
    }

    /// The options git can't combine with this one.
    fn conflicts_with(self) -> &'static [PullOption] {
        match self {
            Self::Rebase => &[Self::FfOnly, Self::NoFf, Self::Squash, Self::NoCommit],
            Self::FfOnly => &[Self::Rebase, Self::NoFf],
            Self::NoFf => &[Self::Rebase, Self::FfOnly, Self::Squash],
            Self::Squash => &[Self::Rebase, Self::NoFf],
            Self::NoCommit => &[Self::Rebase],
        }
    }
}

/// Which remote branch to pull into the current branch, and how.
pub struct PullDialog {
    project: Entity<Project>,
    repos: Vec<usize>,
    current: String,
    remotes: Vec<String>,
    remote: String,
    branch: String,
    options: Vec<PullOption>,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for PullDialog {}

impl Focusable for PullDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PullDialog {
    pub fn new(project: Entity<Project>, repos: Vec<usize>, cx: &mut Context<Self>) -> Self {
        let state = project.read(cx).repos()[repos[0]].clone();
        let refs = &state.refs;
        let current = refs.head.branch().unwrap_or("HEAD").to_owned();
        let remotes: Vec<String> = refs
            .remotes
            .iter()
            .map(|remote| remote.name.clone())
            .collect();
        let upstream = refs
            .head
            .branch()
            .and_then(|name| refs.branch(name))
            .and_then(|branch| branch.upstream.clone())
            .and_then(|upstream| refs.remote_branch(&upstream).cloned());
        let remote = upstream
            .as_ref()
            .map(|branch| branch.remote.clone())
            .or_else(|| remotes.iter().find(|name| *name == "origin").cloned())
            .or_else(|| remotes.first().cloned())
            .unwrap_or_default();
        // The upstream, else the remote's branch of the same name, else its default branch.
        let on_remote: Vec<&str> = refs
            .remote_branches
            .iter()
            .filter(|branch| branch.remote == remote)
            .map(|branch| branch.name.as_str())
            .collect();
        let default = refs
            .remote_heads
            .iter()
            .find(|(name, _)| *name == remote)
            .map(|(_, branch)| branch.as_str());
        let branch = upstream
            .map(|branch| branch.name)
            .or_else(|| {
                on_remote
                    .contains(&current.as_str())
                    .then(|| current.clone())
            })
            .or_else(|| {
                default
                    .filter(|name| on_remote.contains(name))
                    .map(str::to_owned)
            })
            .or_else(|| on_remote.first().map(|name| (*name).to_owned()))
            .unwrap_or_default();
        Self {
            project,
            repos,
            current,
            remotes,
            remote,
            branch,
            options: Vec::new(),
            popup: None,
            focus_handle: cx.focus_handle(),
        }
    }

    /// The remote and the branch on it to pull.
    pub fn source(&self) -> (&str, &str) {
        (&self.remote, &self.branch)
    }

    pub fn is_chosen(&self, option: PullOption) -> bool {
        self.options.contains(&option)
    }

    /// Whether `option` goes with everything chosen so far.
    pub fn is_available(&self, option: PullOption) -> bool {
        !option
            .conflicts_with()
            .iter()
            .any(|other| self.is_chosen(*other))
    }

    pub fn toggle(&mut self, option: PullOption, cx: &mut Context<Self>) {
        if self.is_chosen(option) {
            self.options.retain(|chosen| *chosen != option);
        } else if self.is_available(option) {
            self.options.push(option);
        }
        cx.notify();
    }

    fn branches(&self, cx: &App) -> Vec<String> {
        let project = self.project.read(cx);
        let refs = &project.repos()[self.repos[0]].refs;
        refs.remote_branches
            .iter()
            .filter(|branch| branch.remote == self.remote)
            .map(|branch| branch.name.clone())
            .collect()
    }

    pub fn set_remote(&mut self, remote: String, cx: &mut Context<Self>) {
        self.remote = remote;
        let branches = self.branches(cx);
        if !branches.contains(&self.branch) {
            self.branch = branches.first().cloned().unwrap_or_default();
        }
        cx.notify();
    }

    fn open_choices(
        &mut self,
        choices: Vec<String>,
        chosen: String,
        remote: bool,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.entity().downgrade();
        let menu = Menu::build(window, cx, |mut menu| {
            for choice in choices {
                let dialog = dialog.clone();
                let checked = choice == chosen;
                let value = choice.clone();
                menu = menu.toggle(choice, checked, move |_, cx| {
                    let value = value.clone();
                    dialog
                        .update(cx, |this, cx| {
                            if remote {
                                this.set_remote(value, cx);
                            } else {
                                this.branch = value;
                                cx.notify();
                            }
                        })
                        .ok();
                });
            }
            menu
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut PullDialog| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.remote.is_empty() || self.branch.is_empty() {
            return;
        }
        let command = RemoteCommand::PullNow(PullSpec {
            repos: self.repos.clone(),
            remote: self.remote.clone(),
            branch: self.branch.clone(),
            rebase: self.is_chosen(PullOption::Rebase),
            ff_only: self.is_chosen(PullOption::FfOnly),
            no_ff: self.is_chosen(PullOption::NoFf),
            squash: self.is_chosen(PullOption::Squash),
            no_commit: self.is_chosen(PullOption::NoCommit),
        });
        self.project.update(cx, |project, cx| {
            project.run_operation(
                command.title(),
                move |context| operations::run(context, command),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }
}

impl Render for PullDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let remotes = self.remotes.clone();
        let remote = self.remote.clone();
        let branches = self.branches(cx);
        let branch = self.branch.clone();
        let options: Vec<Checkbox> = PullOption::ALL
            .into_iter()
            .map(|option| {
                Checkbox::new(option.id(), CheckState::from_bool(self.is_chosen(option)))
                    .label(option.label())
                    .disabled(!self.is_chosen(option) && !self.is_available(option))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(option, cx)))
            })
            .collect();
        ui::dialog_panel(
            fill(t().pull_dialog_title, &[("name", &self.current)]),
            px(460.),
            cx,
        )
        .key_context(context)
        .track_focus(&self.focus_handle)
        .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
        .child(
            ui::dialog_body()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(field_label(t().remote, cx))
                        .child(
                            Button::new("pull-remote")
                                .label(remote.clone())
                                .trailing_icon(IconName::ChevronDown)
                                .on_click(cx.listener(
                                    move |this, event: &ClickEvent, window, cx| {
                                        this.open_choices(
                                            remotes.clone(),
                                            remote.clone(),
                                            true,
                                            event.position(),
                                            window,
                                            cx,
                                        )
                                    },
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(field_label(t().filter_branch, cx))
                        .child(
                            Button::new("pull-branch")
                                .label(branch.clone())
                                .trailing_icon(IconName::ChevronDown)
                                .on_click(cx.listener(
                                    move |this, event: &ClickEvent, window, cx| {
                                        this.open_choices(
                                            branches.clone(),
                                            branch.clone(),
                                            false,
                                            event.position(),
                                            window,
                                            cx,
                                        )
                                    },
                                )),
                        ),
                )
                .children(options),
        )
        .child(
            ui::dialog_footer()
                .child(
                    Button::new("pull-cancel")
                        .label(t().cancel)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("pull-confirm")
                        .primary()
                        .label(t().pull)
                        .disabled(self.remote.is_empty() || self.branch.is_empty())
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

/// The way the user picked to bring remote commits into the current branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateChoice {
    pub rebase: bool,
    /// Use this way from now on without asking.
    pub remember: bool,
}

/// Asks whether updating merges or rebases.
pub struct UpdateProjectDialog {
    rebase: bool,
    remember: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for UpdateProjectDialog {}
impl EventEmitter<UpdateChoice> for UpdateProjectDialog {}

impl Focusable for UpdateProjectDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl UpdateProjectDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            rebase: false,
            remember: false,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn set_rebase(&mut self, rebase: bool, cx: &mut Context<Self>) {
        self.rebase = rebase;
        cx.notify();
    }

    pub fn set_remember(&mut self, remember: bool, cx: &mut Context<Self>) {
        self.remember = remember;
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        cx.emit(UpdateChoice {
            rebase: self.rebase,
            remember: self.remember,
        });
        cx.emit(DismissEvent);
    }
}

impl Render for UpdateProjectDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        ui::dialog_panel(t().update_title, px(420.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(cx.theme().text_secondary)
                            .child(t().update_detail),
                    )
                    .child(
                        Radio::new("update-merge", !self.rebase)
                            .label(t().merge)
                            .on_click(cx.listener(|this, _, _, cx| this.set_rebase(false, cx))),
                    )
                    .child(
                        Radio::new("update-rebase", self.rebase)
                            .label(t().rebase)
                            .on_click(cx.listener(|this, _, _, cx| this.set_rebase(true, cx))),
                    )
                    .child(div().h(px(1.)).bg(cx.theme().border))
                    .child(
                        Checkbox::new("update-remember", CheckState::from_bool(self.remember))
                            .label(t().dont_ask_again)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let remember = !this.remember;
                                this.set_remember(remember, cx)
                            })),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("update-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("update-confirm")
                            .primary()
                            .label(t().update_branch)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// Asks the user for what git needs to reach a remote: a user name, a password or the
/// passphrase of a key.
pub struct CredentialsDialog {
    request: Option<Request>,
    prompt: SharedString,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for CredentialsDialog {}

impl Focusable for CredentialsDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl CredentialsDialog {
    pub fn new(request: Request, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let secret = askpass::is_secret(&request.prompt);
        let input = cx.new(|cx| {
            let input = TextInput::new(window, cx);
            if secret { input.masked() } else { input }
        });
        let subscription = cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Submitted {
                this.confirm(cx);
            }
        });
        Self {
            prompt: askpass::describe(&request.prompt).into(),
            request: Some(request),
            input,
            _subscription: subscription,
        }
    }

    pub fn prompt(&self) -> &SharedString {
        &self.prompt
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.request.take() {
            request.answer(Some(self.input.read(cx).text().to_string()));
        }
        cx.emit(DismissEvent);
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.request.take() {
            request.answer(None);
        }
        cx.emit(DismissEvent);
    }
}

impl Render for CredentialsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        ui::dialog_panel(t().auth_title, px(440.), cx)
            .key_context(context)
            .on_action(cx.listener(|this, _: &ui::Cancel, _, cx| this.cancel(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(cx.theme().text_secondary)
                            .child(self.prompt.clone()),
                    )
                    .child(InputField::new(&self.input)),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("credentials-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        Button::new("credentials-confirm")
                            .primary()
                            .label(t().ok)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}
