use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyContext, Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox, InputField, TextInput, TextInputEvent};
use vcs::ObjectId;

use super::{StashCommand, StashSpec};
use crate::i18n::{fill, t};
use crate::project::Project;

fn run(project: &Entity<Project>, command: StashCommand, cx: &mut App) {
    project.update(cx, |project, cx| {
        project.run_operation(
            command.title(),
            move |context| super::run(context, command),
            cx,
        );
    });
}

/// Asks for a message, and whether to keep staged changes and take untracked files, before
/// putting local changes aside.
pub struct StashDialog {
    project: Entity<Project>,
    repos: Vec<usize>,
    message: Entity<TextInput>,
    keep_index: bool,
    untracked: bool,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for StashDialog {}

impl Focusable for StashDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.message.focus_handle(cx)
    }
}

impl StashDialog {
    pub fn new(
        project: Entity<Project>,
        repos: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().stash_message_placeholder));
        let subscription = cx.subscribe(&message, |this, _, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Submitted {
                this.confirm(cx);
            }
        });
        Self {
            project,
            repos,
            message,
            keep_index: false,
            untracked: false,
            _subscription: subscription,
        }
    }

    pub fn message(&self) -> &Entity<TextInput> {
        &self.message
    }

    pub fn set_options(&mut self, keep_index: bool, untracked: bool, cx: &mut Context<Self>) {
        self.keep_index = keep_index;
        self.untracked = untracked;
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let command = StashCommand::Save {
            repos: self.repos.clone(),
            spec: Some(StashSpec {
                message: self.message.read(cx).text().to_string(),
                keep_index: self.keep_index,
                untracked: self.untracked,
            }),
        };
        run(&self.project, command, cx);
        cx.emit(DismissEvent);
    }
}

impl Render for StashDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        ui::dialog_panel(t().stash_changes, px(460.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(cx.theme().text_secondary)
                            .child(t().stash_detail),
                    )
                    .child(InputField::new(&self.message))
                    .child(
                        Checkbox::new("stash-keep-index", CheckState::from_bool(self.keep_index))
                            .label(t().stash_keep_index)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let (keep, untracked) = (!this.keep_index, this.untracked);
                                this.set_options(keep, untracked, cx)
                            })),
                    )
                    .child(
                        Checkbox::new("stash-untracked", CheckState::from_bool(self.untracked))
                            .label(t().stash_untracked)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let (keep, untracked) = (this.keep_index, !this.untracked);
                                this.set_options(keep, untracked, cx)
                            })),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("stash-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("stash-confirm")
                            .primary()
                            .label(t().stash)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// Asks for the name of a branch to bring a stash back on, made where the stash was made.
pub struct StashBranchDialog {
    project: Entity<Project>,
    repo: usize,
    commit: ObjectId,
    name: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for StashBranchDialog {}

impl Focusable for StashBranchDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl StashBranchDialog {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        commit: ObjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| TextInput::new(window, cx));
        let subscriptions = vec![
            cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| {
                if *event == TextInputEvent::Submitted {
                    this.confirm(cx);
                }
            }),
            cx.observe(&name, |_, _, cx| cx.notify()),
        ];
        Self {
            project,
            repo,
            commit,
            name,
            _subscriptions: subscriptions,
        }
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    /// Why the typed name can't be used, if it can't.
    fn problem(&self, cx: &App) -> Option<SharedString> {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return None;
        }
        if !vcs::refs::is_valid_branch_name(&name) {
            return Some(t().invalid_branch_name.into());
        }
        let exists = self.project.read(cx).repos()[self.repo]
            .refs
            .branch(&name)
            .is_some();
        exists.then(|| fill(t().branch_exists, &[("name", &name)]).into())
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() || self.problem(cx).is_some() {
            return;
        }
        let command = StashCommand::Branch {
            repo: self.repo,
            commit: self.commit,
            name: Some(name),
        };
        run(&self.project, command, cx);
        cx.emit(DismissEvent);
    }
}

impl Render for StashBranchDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let problem = self.problem(cx);
        let empty = self.name.read(cx).text().trim().is_empty();
        ui::dialog_panel(t().unstash_as_branch, px(420.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(cx.theme().text_secondary)
                            .child(t().stash_branch_detail),
                    )
                    .child(InputField::new(&self.name))
                    .when_some(problem.clone(), |this, problem| {
                        this.child(
                            div()
                                .debug_selector(|| "dialog-problem".to_owned())
                                .text_size(px(12.))
                                .text_color(cx.theme().danger_text)
                                .child(problem),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("stash-branch-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("stash-branch-confirm")
                            .primary()
                            .label(t().create)
                            .disabled(empty || problem.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}
