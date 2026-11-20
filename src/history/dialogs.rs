use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyContext, Render, SharedString, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, InputField, Radio, TextInput};
use vcs::ObjectId;

use super::{HistoryCommand, ResetMode, operations};
use crate::format::short_hash;
use crate::i18n::{fill, t};
use crate::project::Project;

fn run(project: &Entity<Project>, command: HistoryCommand, cx: &mut App) {
    project.update(cx, |project, cx| {
        project.run_operation(
            command.title(),
            move |context| operations::run(context, command),
            cx,
        );
    });
}

fn mode_label(mode: ResetMode) -> &'static str {
    match mode {
        ResetMode::Soft => t().reset_soft,
        ResetMode::Mixed => t().reset_mixed,
        ResetMode::Hard => t().reset_hard,
        ResetMode::Keep => t().reset_keep,
    }
}

fn mode_detail(mode: ResetMode) -> &'static str {
    match mode {
        ResetMode::Soft => t().reset_soft_detail,
        ResetMode::Mixed => t().reset_mixed_detail,
        ResetMode::Hard => t().reset_hard_detail,
        ResetMode::Keep => t().reset_keep_detail,
    }
}

/// Asks how to move the current branch to a commit.
pub struct ResetDialog {
    project: Entity<Project>,
    repo: usize,
    commit: ObjectId,
    detail: SharedString,
    mode: ResetMode,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for ResetDialog {}

impl Focusable for ResetDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ResetDialog {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        commit: ObjectId,
        subject: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        let branch = project.read(cx).repos()[repo]
            .refs
            .head
            .branch()
            .unwrap_or("HEAD")
            .to_owned();
        let name = format!("{} {subject}", short_hash(&commit, 8));
        Self {
            project,
            repo,
            commit,
            detail: fill(t().reset_detail, &[("branch", &branch), ("name", &name)]).into(),
            mode: ResetMode::Mixed,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn mode(&self) -> ResetMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ResetMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let command = HistoryCommand::Reset {
            repo: self.repo,
            commit: self.commit,
            mode: Some(self.mode),
        };
        run(&self.project, command, cx);
        cx.emit(DismissEvent);
    }
}

impl Render for ResetDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let modes = ResetMode::ALL.into_iter().map(|mode| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    Radio::new(("reset-mode", mode as usize), self.mode == mode)
                        .label(format!("{}（{}）", mode_label(mode), mode.flag()))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx))),
                )
                .child(
                    div()
                        .pl(px(20.))
                        .text_size(px(12.))
                        .text_color(if mode == ResetMode::Hard {
                            theme.danger_text
                        } else {
                            theme.text_muted
                        })
                        .child(mode_detail(mode)),
                )
        });
        ui::dialog_panel(t().reset_title, px(480.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(self.detail.clone()),
                    )
                    .children(modes),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("reset-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("reset-confirm")
                            .when(self.mode == ResetMode::Hard, |button| button.danger())
                            .when(self.mode != ResetMode::Hard, |button| button.primary())
                            .label(t().reset)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// What the new message is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageFor {
    Reword {
        repo: usize,
        commit: ObjectId,
    },
    /// Commits, oldest first, that become one.
    Squash {
        repo: usize,
        commits: Vec<ObjectId>,
    },
}

/// Asks for the message of a reworded commit or of commits squashed into one.
pub struct MessageDialog {
    project: Entity<Project>,
    purpose: MessageFor,
    input: Entity<TextInput>,
    /// Says the commits are pushed already, so rewriting them needs a force push.
    pushed: bool,
}

impl EventEmitter<DismissEvent> for MessageDialog {}

impl Focusable for MessageDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl MessageDialog {
    pub fn new(
        project: Entity<Project>,
        purpose: MessageFor,
        message: String,
        pushed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).multiline().with_text(message));
        cx.observe(&input, |_, _, cx| cx.notify()).detach();
        Self {
            project,
            purpose,
            input,
            pushed,
        }
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    fn message(&self, cx: &App) -> String {
        self.input.read(cx).text().trim_end().to_owned()
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let message = self.message(cx);
        if message.trim().is_empty() {
            return;
        }
        let command = match self.purpose.clone() {
            MessageFor::Reword { repo, commit } => HistoryCommand::Reword {
                repo,
                commit,
                message: Some(message),
            },
            MessageFor::Squash { repo, commits } => HistoryCommand::Squash {
                repo,
                commits,
                message: Some(message),
            },
        };
        run(&self.project, command, cx);
        cx.emit(DismissEvent);
    }
}

impl Render for MessageDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let (title, detail, confirm_label) = match &self.purpose {
            MessageFor::Reword { commit, .. } => (
                t().reword,
                fill(t().reword_detail, &[("name", &short_hash(commit, 8))]),
                t().ok,
            ),
            MessageFor::Squash { commits, .. } => (
                t().squash_commits,
                fill(t().squash_detail, &[("count", &commits.len())]),
                t().squash,
            ),
        };
        let empty = self.message(cx).trim().is_empty();
        ui::dialog_panel(title, px(520.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .child(
                ui::dialog_body()
                    .child(div().text_color(theme.text_secondary).child(detail))
                    .child(InputField::new(&self.input).height(px(160.)))
                    .when(self.pushed, |this| {
                        this.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.warning_text)
                                .child(t().pushed_warning),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("message-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("message-confirm")
                            .primary()
                            .label(confirm_label)
                            .disabled(empty)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
            .on_action(cx.listener(|this, _: &ConfirmMessage, _, cx| this.confirm(cx)))
    }
}

gpui::actions!(history_dialogs, [ConfirmMessage]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([gpui::KeyBinding::new(
        "cmd-enter",
        ConfirmMessage,
        Some("Dialog"),
    )]);
}
