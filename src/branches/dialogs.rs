use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyContext, Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox, InputField, TextInput, TextInputEvent};

use super::operations;
use super::{BranchCommand, Mode, RefTarget};
use crate::file_icon::file_icon;
use crate::i18n::{fill, t};
use crate::project::Project;

/// Files listed by name before the rest are counted.
const LISTED: usize = 10;

fn field_label(text: &str, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.))
        .text_color(cx.theme().text_secondary)
        .child(text.to_owned())
}

fn problem_line(problem: Option<SharedString>, cx: &App) -> Option<gpui::Div> {
    problem.map(|problem| {
        div()
            .debug_selector(|| "dialog-problem".to_owned())
            .text_size(px(12.))
            .text_color(cx.theme().danger_text)
            .child(problem)
    })
}

fn branch_exists(project: &Project, repos: &[usize], name: &str) -> bool {
    repos.iter().any(|repo| {
        project
            .repos()
            .get(*repo)
            .is_some_and(|state| state.refs.branch(name).is_some())
    })
}

fn tag_exists(project: &Project, repos: &[usize], name: &str) -> bool {
    repos.iter().any(|repo| {
        project
            .repos()
            .get(*repo)
            .is_some_and(|state| state.refs.tags.iter().any(|tag| tag.name == name))
    })
}

/// Asks for the name of a new branch and whether to check it out.
pub struct NewBranchDialog {
    project: Entity<Project>,
    repos: Vec<usize>,
    start: Option<String>,
    name: Entity<TextInput>,
    checkout: bool,
    overwrite: bool,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for NewBranchDialog {}

impl Focusable for NewBranchDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl NewBranchDialog {
    pub fn new(
        project: Entity<Project>,
        repos: Vec<usize>,
        start: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new(window, cx));
        let subscription = cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Submitted => this.confirm(cx),
            _ => cx.notify(),
        });
        Self {
            project,
            repos,
            start,
            name,
            checkout: true,
            overwrite: false,
            _subscription: subscription,
        }
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    fn typed(&self, cx: &App) -> String {
        self.name.read(cx).text().trim().to_owned()
    }

    fn problem(&self, cx: &App) -> Option<SharedString> {
        let name = self.typed(cx);
        if name.is_empty() {
            None
        } else if !vcs::refs::is_valid_branch_name(&name) {
            Some(t().invalid_branch_name.into())
        } else if !self.overwrite && branch_exists(self.project.read(cx), &self.repos, &name) {
            Some(fill(t().branch_exists, &[("name", &name)]).into())
        } else {
            None
        }
    }

    fn can_confirm(&self, cx: &App) -> bool {
        !self.typed(cx).is_empty() && self.problem(cx).is_none()
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.can_confirm(cx) {
            return;
        }
        let name = self.typed(cx);
        let repos = self.repos.clone();
        let start = self.start.clone();
        let (checkout, overwrite) = (self.checkout, self.overwrite);
        self.project.update(cx, |project, cx| {
            project.run_operation(
                fill(t().creating_branch, &[("name", &name)]),
                move |context| {
                    operations::create_branch(
                        context,
                        &repos,
                        &name,
                        start.as_deref(),
                        checkout,
                        overwrite,
                    )
                },
                cx,
            );
        });
        cx.emit(DismissEvent);
    }
}

impl Render for NewBranchDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let title = match &self.start {
            Some(start) => fill(t().new_branch_from_title, &[("name", start)]),
            None => t().new_branch_title.to_owned(),
        };
        let typed = self.typed(cx);
        let exists = !typed.is_empty() && branch_exists(self.project.read(cx), &self.repos, &typed);
        let problem = problem_line(self.problem(cx), cx);
        let can_confirm = self.can_confirm(cx);
        ui::dialog_panel(title, px(420.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(field_label(t().name_label, cx))
                            .child(InputField::new(&self.name))
                            .children(problem),
                    )
                    .child(
                        Checkbox::new("new-branch-checkout", CheckState::from_bool(self.checkout))
                            .label(t().checkout_branch)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checkout = !this.checkout;
                                cx.notify();
                            })),
                    )
                    .when(exists, |this| {
                        this.child(
                            Checkbox::new(
                                "new-branch-overwrite",
                                CheckState::from_bool(self.overwrite),
                            )
                            .label(t().overwrite_branch)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overwrite = !this.overwrite;
                                cx.notify();
                            })),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("new-branch-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("new-branch-create")
                            .primary()
                            .label(t().create)
                            .disabled(!can_confirm)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// Asks for the new name of a local branch.
pub struct RenameDialog {
    project: Entity<Project>,
    target: RefTarget,
    name: Entity<TextInput>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for RenameDialog {}

impl Focusable for RenameDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl RenameDialog {
    pub fn new(
        project: Entity<Project>,
        target: RefTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let old = target.name.clone();
        let name = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).with_text(old.clone());
            input.select_all_text(cx);
            input
        });
        let subscription = cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Submitted => this.confirm(cx),
            _ => cx.notify(),
        });
        Self {
            project,
            target,
            name,
            _subscription: subscription,
        }
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    fn typed(&self, cx: &App) -> String {
        self.name.read(cx).text().trim().to_owned()
    }

    fn problem(&self, cx: &App) -> Option<SharedString> {
        let name = self.typed(cx);
        if name.is_empty() || name == self.target.name {
            None
        } else if !vcs::refs::is_valid_branch_name(&name) {
            Some(t().invalid_branch_name.into())
        } else if branch_exists(self.project.read(cx), &self.target.repos, &name) {
            Some(fill(t().branch_exists, &[("name", &name)]).into())
        } else {
            None
        }
    }

    fn can_confirm(&self, cx: &App) -> bool {
        let name = self.typed(cx);
        !name.is_empty() && name != self.target.name && self.problem(cx).is_none()
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.can_confirm(cx) {
            return;
        }
        let new = self.typed(cx);
        let old = self.target.name.clone();
        let repos = self.target.repos.clone();
        self.project.update(cx, |project, cx| {
            project.run_operation(
                fill(t().renaming_branch, &[("name", &old)]),
                move |context| operations::rename_branch(context, &repos, &old, &new),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }
}

impl Render for RenameDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let problem = problem_line(self.problem(cx), cx);
        let can_confirm = self.can_confirm(cx);
        ui::dialog_panel(
            fill(t().rename_title, &[("name", &self.target.name)]),
            px(420.),
            cx,
        )
        .key_context(context)
        .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
        .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
        .child(
            ui::dialog_body().child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_label(t().name_label, cx))
                    .child(InputField::new(&self.name))
                    .children(problem),
            ),
        )
        .child(
            ui::dialog_footer()
                .child(
                    Button::new("rename-cancel")
                        .label(t().cancel)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("rename-confirm")
                        .primary()
                        .label(t().rename)
                        .disabled(!can_confirm)
                        .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                ),
        )
    }
}

/// Asks for the name of a new tag and, for an annotated one, its message.
pub struct NewTagDialog {
    project: Entity<Project>,
    repos: Vec<usize>,
    target: Option<String>,
    name: Entity<TextInput>,
    message: Entity<TextInput>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for NewTagDialog {}

impl Focusable for NewTagDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl NewTagDialog {
    pub fn new(
        project: Entity<Project>,
        repos: Vec<usize>,
        target: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new(window, cx));
        let message = cx.new(|cx| {
            TextInput::new(window, cx)
                .multiline()
                .with_placeholder(t().tag_message)
        });
        let subscription = cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Submitted => this.confirm(cx),
            _ => cx.notify(),
        });
        Self {
            project,
            repos,
            target,
            name,
            message,
            _subscription: subscription,
        }
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    pub fn message(&self) -> &Entity<TextInput> {
        &self.message
    }

    fn typed(&self, cx: &App) -> String {
        self.name.read(cx).text().trim().to_owned()
    }

    fn problem(&self, cx: &App) -> Option<SharedString> {
        let name = self.typed(cx);
        if name.is_empty() {
            None
        } else if !vcs::refs::is_valid_branch_name(&name) {
            Some(t().invalid_tag_name.into())
        } else if tag_exists(self.project.read(cx), &self.repos, &name) {
            Some(fill(t().tag_exists, &[("name", &name)]).into())
        } else {
            None
        }
    }

    fn can_confirm(&self, cx: &App) -> bool {
        !self.typed(cx).is_empty() && self.problem(cx).is_none()
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.can_confirm(cx) {
            return;
        }
        let name = self.typed(cx);
        let message = self.message.read(cx).text().trim().to_owned();
        let message = (!message.is_empty()).then_some(message);
        let repos = self.repos.clone();
        let target = self.target.clone();
        self.project.update(cx, |project, cx| {
            project.run_operation(
                fill(t().creating_tag, &[("name", &name)]),
                move |context| {
                    operations::create_tag(
                        context,
                        &repos,
                        &name,
                        target.as_deref(),
                        message.as_deref(),
                    )
                },
                cx,
            );
        });
        cx.emit(DismissEvent);
    }
}

impl Render for NewTagDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let problem = problem_line(self.problem(cx), cx);
        let can_confirm = self.can_confirm(cx);
        let target = self.target.clone().unwrap_or_else(|| "HEAD".to_owned());
        ui::dialog_panel(t().new_tag_title, px(420.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(cx.theme().text_muted)
                            .child(fill(t().tag_target, &[("target", &target)])),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(field_label(t().name_label, cx))
                            .child(InputField::new(&self.name))
                            .children(problem),
                    )
                    .child(InputField::new(&self.message).height(px(72.))),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("new-tag-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("new-tag-create")
                            .primary()
                            .label(t().create)
                            .disabled(!can_confirm)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// Asks for a tag, branch or commit to check out with `HEAD` detached.
pub struct CheckoutRevisionDialog {
    project: Entity<Project>,
    repos: Vec<usize>,
    revision: Entity<TextInput>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for CheckoutRevisionDialog {}

impl Focusable for CheckoutRevisionDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.revision.focus_handle(cx)
    }
}

impl CheckoutRevisionDialog {
    pub fn new(
        project: Entity<Project>,
        repos: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let revision =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().revision_placeholder));
        let subscription = cx.subscribe(
            &revision,
            |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submitted => this.confirm(cx),
                _ => cx.notify(),
            },
        );
        Self {
            project,
            repos,
            revision,
            _subscription: subscription,
        }
    }

    pub fn revision(&self) -> &Entity<TextInput> {
        &self.revision
    }

    fn typed(&self, cx: &App) -> String {
        self.revision.read(cx).text().trim().to_owned()
    }

    fn resolves(&self, cx: &App) -> bool {
        let typed = self.typed(cx);
        let project = self.project.read(cx);
        self.repos.iter().all(|repo| {
            project
                .repos()
                .get(*repo)
                .is_some_and(|state| state.repo.gix().rev_parse_single(typed.as_str()).is_ok())
        })
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let revision = self.typed(cx);
        if revision.is_empty() || !self.resolves(cx) {
            return;
        }
        let command = BranchCommand::CheckoutRevision {
            repos: self.repos.clone(),
            revision: Some(revision),
            mode: Mode::Plain,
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

impl Render for CheckoutRevisionDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let typed = self.typed(cx);
        let resolves = !typed.is_empty() && self.resolves(cx);
        let problem = problem_line(
            (!typed.is_empty() && !resolves).then(|| t().unknown_revision.into()),
            cx,
        );
        ui::dialog_panel(t().checkout_revision_title, px(420.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(InputField::new(&self.revision))
                        .children(problem),
                ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("revision-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("revision-checkout")
                            .primary()
                            .label(t().checkout)
                            .disabled(!resolves)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// Explains which local changes stopped an operation and offers to put them aside for it,
/// or, for a checkout, to throw them away.
pub struct BlockedDialog {
    project: Entity<Project>,
    blocked: BranchCommand,
    files: Vec<String>,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for BlockedDialog {}

impl Focusable for BlockedDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BlockedDialog {
    pub fn new(
        project: Entity<Project>,
        blocked: BranchCommand,
        files: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Some refusals name no files; the changed files of the working trees stand in.
        let files = if files.is_empty() {
            let changes = project.read(cx).changes().read(cx);
            changes
                .statuses()
                .iter()
                .flat_map(|status| status.changes.iter().map(|change| change.path.clone()))
                .collect()
        } else {
            files
        };
        Self {
            project,
            blocked,
            files,
            focus_handle: cx.focus_handle(),
        }
    }

    fn is_checkout(&self) -> bool {
        matches!(
            self.blocked,
            BranchCommand::Checkout { .. } | BranchCommand::CheckoutRevision { .. }
        )
    }

    pub fn run(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let command = self.blocked.with_mode(mode);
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

impl Render for BlockedDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let count = self.files.len();
        let smart_label = match self.blocked {
            BranchCommand::Merge { .. } => t().smart_merge,
            BranchCommand::Rebase { .. } | BranchCommand::CheckoutAndRebase { .. } => {
                t().smart_rebase
            }
            _ => t().smart_checkout,
        };
        let listed = self.files.iter().take(LISTED).map(|path| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(22.))
                .child(file_icon(path, px(14.), &theme))
                .child(div().truncate().child(path.clone()))
        });
        ui::dialog_panel(t().blocked_title, px(480.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.run(Mode::Smart, cx)))
            .child(
                ui::dialog_body()
                    .child(div().text_color(theme.text_secondary).child(fill(
                        t().blocked_detail,
                        &[("operation", &self.blocked.title())],
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(theme.hover)
                            .children(listed)
                            .when(count > LISTED, |this| {
                                this.child(
                                    div()
                                        .h(px(22.))
                                        .text_color(theme.text_muted)
                                        .child(format!("… +{}", count - LISTED)),
                                )
                            }),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("blocked-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .when(self.is_checkout(), |this| {
                        this.child(
                            Button::new("blocked-force")
                                .danger()
                                .label(t().force_checkout)
                                .on_click(cx.listener(|this, _, _, cx| this.run(Mode::Force, cx))),
                        )
                    })
                    .child(
                        Button::new("blocked-smart")
                            .primary()
                            .label(smart_label)
                            .on_click(cx.listener(|this, _, _, cx| this.run(Mode::Smart, cx))),
                    ),
            )
    }
}

type ConfirmAction = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Keeps the answer of a question the user stopped being asked: whether they went ahead.
type RememberAnswer = Box<dyn FnOnce(bool, &mut App)>;

/// Asks before something that can't be undone from here, such as deleting a remote branch.
pub struct ConfirmDialog {
    title: SharedString,
    detail: SharedString,
    confirm_label: SharedString,
    cancel_label: SharedString,
    /// Whether the button that goes ahead warns that it destroys something.
    destructive: bool,
    action: Option<ConfirmAction>,
    /// Offers to stop asking; ticked, the answer goes here.
    remember: Option<RememberAnswer>,
    dont_ask: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for ConfirmDialog {}

impl Focusable for ConfirmDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ConfirmDialog {
    pub fn new(
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        confirm_label: impl Into<SharedString>,
        action: impl FnOnce(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            confirm_label: confirm_label.into(),
            cancel_label: t().cancel.into(),
            destructive: true,
            action: Some(Box::new(action)),
            remember: None,
            dont_ask: false,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Shows the button that goes ahead as the usual next step, for what destroys nothing.
    pub fn harmless(mut self) -> Self {
        self.destructive = false;
        self
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    pub fn detail(&self) -> &SharedString {
        &self.detail
    }

    /// Names the button that doesn't go ahead `label`, in place of "Cancel".
    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel_label = label.into();
        self
    }

    /// Offers a box that stops the question; when it is ticked, `remember` gets whether the
    /// user went ahead.
    pub fn dont_ask_again(mut self, remember: impl FnOnce(bool, &mut App) + 'static) -> Self {
        self.remember = Some(Box::new(remember));
        self
    }

    pub fn set_dont_ask(&mut self, dont_ask: bool, cx: &mut Context<Self>) {
        self.dont_ask = dont_ask;
        cx.notify();
    }

    fn keep_answer(&mut self, went_ahead: bool, cx: &mut App) {
        if let Some(remember) = self.remember.take()
            && self.dont_ask
        {
            remember(went_ahead, cx);
        }
    }

    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_answer(true, cx);
        cx.emit(DismissEvent);
        if let Some(action) = self.action.take() {
            action(window, cx);
        }
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.keep_answer(false, cx);
        cx.emit(DismissEvent);
    }
}

impl Render for ConfirmDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        ui::dialog_panel(self.title.clone(), px(420.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ui::Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &ui::Confirm, window, cx| this.confirm(window, cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(cx.theme().text_secondary)
                            .child(self.detail.clone()),
                    )
                    .when(self.remember.is_some(), |this| {
                        this.child(
                            Checkbox::new("confirm-dont-ask", CheckState::from_bool(self.dont_ask))
                                .label(t().dont_ask_again)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let dont_ask = !this.dont_ask;
                                    this.set_dont_ask(dont_ask, cx)
                                })),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("confirm-cancel")
                            .label(self.cancel_label.clone())
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        Button::new("confirm-accept")
                            .map(|button| {
                                if self.destructive {
                                    button.danger()
                                } else {
                                    button.primary()
                                }
                            })
                            .label(self.confirm_label.clone())
                            .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx))),
                    ),
            )
    }
}
