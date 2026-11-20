use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, IntoElement, KeyContext,
    Render, SharedString, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox};

use super::checks::{CommitProblem, recommended_autocrlf};
use crate::i18n::{fill, t};

/// What the user decided about a problem before committing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitDecision {
    /// Commit anyway; `false` gives the commit up.
    pub proceed: bool,
    /// Set `core.autocrlf` for every repository of the user before committing.
    pub fix_crlf: bool,
    /// Stop warning about this kind of problem.
    pub stop_warning: bool,
}

/// Tells about one problem with the commit about to be made and asks whether to go on.
pub struct CommitCheckDialog {
    problem: CommitProblem,
    stop_warning: bool,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for CommitCheckDialog {}
impl EventEmitter<CommitDecision> for CommitCheckDialog {}

impl Focusable for CommitCheckDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CommitCheckDialog {
    pub fn new(problem: CommitProblem, cx: &mut Context<Self>) -> Self {
        Self {
            problem,
            stop_warning: false,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn problem(&self) -> &CommitProblem {
        &self.problem
    }

    /// Whether the dialog offers to stop warning about the problem.
    fn offers_to_stop(&self) -> bool {
        matches!(
            self.problem,
            CommitProblem::Crlf { .. }
                | CommitProblem::DetachedHead { .. }
                | CommitProblem::Rebasing { .. }
        )
    }

    pub fn set_stop_warning(&mut self, stop: bool, cx: &mut Context<Self>) {
        self.stop_warning = stop;
        cx.notify();
    }

    pub fn decide(&mut self, proceed: bool, fix_crlf: bool, cx: &mut Context<Self>) {
        cx.emit(CommitDecision {
            proceed,
            fix_crlf,
            // Only committing as it is turns the line separator warning off.
            stop_warning: proceed && !fix_crlf && self.stop_warning,
        });
        cx.emit(DismissEvent);
    }

    fn texts(&self) -> (&'static str, Vec<String>) {
        match &self.problem {
            CommitProblem::Crlf { .. } => (
                t().crlf_title,
                vec![
                    fill(t().crlf_detail, &[("value", &recommended_autocrlf())]),
                    fill(t().crlf_choices, &[("value", &recommended_autocrlf())]),
                ],
            ),
            CommitProblem::DetachedHead { repo } => (
                t().detached_commit_title,
                vec![fill(t().detached_commit_detail, &[("repo", repo)])],
            ),
            CommitProblem::Rebasing { repo } => (
                t().rebasing_commit_title,
                vec![fill(t().rebasing_commit_detail, &[("repo", repo)])],
            ),
            CommitProblem::LargeFiles { count, bytes } => (
                t().large_files_title,
                vec![fill(
                    t().large_files_detail,
                    &[("count", count), ("size", &(bytes / (1024 * 1024)))],
                )],
            ),
            CommitProblem::ReservedName { name } => (
                t().bad_name_title,
                vec![fill(t().reserved_name_detail, &[("name", name)])],
            ),
            CommitProblem::InvalidCharacters { name } => (
                t().bad_name_title,
                vec![fill(t().invalid_characters_detail, &[("name", name)])],
            ),
        }
    }
}

impl Render for CommitCheckDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let (title, paragraphs) = self.texts();
        let crlf = matches!(self.problem, CommitProblem::Crlf { .. });
        let go_on: SharedString = match self.problem {
            CommitProblem::Crlf { .. } => t().commit_as_is.into(),
            CommitProblem::DetachedHead { .. } | CommitProblem::Rebasing { .. } => {
                t().commit.into()
            }
            _ => t().commit_anyway.into(),
        };
        ui::dialog_panel(title, px(500.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ui::Cancel, _, cx| this.decide(false, false, cx)))
            .child(
                ui::dialog_body()
                    .children(
                        paragraphs
                            .into_iter()
                            .map(|text| div().text_color(theme.text_secondary).child(text)),
                    )
                    .when(self.offers_to_stop(), |this| {
                        this.child(
                            Checkbox::new(
                                "commit-check-stop",
                                CheckState::from_bool(self.stop_warning),
                            )
                            .label(t().dont_warn_again)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let stop = !this.stop_warning;
                                this.set_stop_warning(stop, cx)
                            })),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("commit-check-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|this, _, _, cx| this.decide(false, false, cx))),
                    )
                    .child(
                        Button::new("commit-check-proceed")
                            .when(!crlf, |button| button.primary())
                            .label(go_on)
                            .on_click(cx.listener(|this, _, _, cx| this.decide(true, false, cx))),
                    )
                    .when(crlf, |this| {
                        this.child(
                            Button::new("commit-check-fix")
                                .primary()
                                .label(t().fix_and_commit)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.decide(true, true, cx)),
                                ),
                        )
                    }),
            )
    }
}
