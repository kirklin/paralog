use std::path::PathBuf;

use gpui::{ClickEvent, Context, IntoElement, Window, div, prelude::*, px};
use ui::{
    ActiveTheme, Button, CheckState, Checkbox, Icon, IconName, InputField, Menu, Popup, Radio,
};

use super::{GitCheck, SettingsDialog, group, hint, indented};
use crate::i18n::{fill, t};
use crate::settings::{FetchTags, IncomingCheck, StashDiff, UpdateMethod};

/// The name and the description of each way of fetching tags.
fn fetch_tags_text(mode: FetchTags) -> (&'static str, &'static str) {
    match mode {
        FetchTags::Auto => (t().fetch_tags_auto, t().fetch_tags_auto_detail),
        FetchTags::Sync => (t().fetch_tags_sync, "--prune-tags"),
        FetchTags::Always => (t().fetch_tags_always, "--tags"),
        FetchTags::Never => (t().fetch_tags_never, "--no-tags"),
    }
}

impl SettingsDialog {
    /// Runs the Git program the field names, or the one found on the search path, and shows
    /// the version it reports.
    pub fn test_git(&mut self, cx: &mut Context<Self>) {
        let program = self
            .git_path(cx)
            .or_else(|| self.detected.clone().flatten())
            .unwrap_or_else(|| PathBuf::from("git"));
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

    /// Uses the program in the field for the current project alone, or for every project.
    /// Leaving a program of the project's own asks what becomes of it when it differs from
    /// every project's.
    pub fn set_git_for_project(&mut self, for_project: bool, cx: &mut Context<Self>) {
        if for_project {
            self.global_git = self.git_path(cx);
            self.git_for_project = true;
        } else if self.git_path(cx) != self.global_git {
            self.asking_about_project_git = true;
        } else {
            self.git_for_project = false;
        }
        cx.notify();
    }

    /// Answers what becomes of the project's own program: every project takes it when
    /// `make_global`, or the field goes back to every project's.
    pub fn leave_project_git(&mut self, make_global: bool, cx: &mut Context<Self>) {
        if !make_global {
            let global = self
                .global_git
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            self.git.update(cx, |input, cx| input.set_text(global, cx));
        }
        self.git_for_project = false;
        self.asking_about_project_git = false;
        cx.notify();
    }

    pub fn keep_project_git(&mut self, cx: &mut Context<Self>) {
        self.asking_about_project_git = false;
        cx.notify();
    }

    fn open_fetch_tags(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.entity().downgrade();
        let chosen = self.remote.fetch_tags;
        let menu = Menu::build(window, cx, |mut menu| {
            for mode in FetchTags::ALL {
                let (name, detail) = fetch_tags_text(mode);
                let dialog = dialog.clone();
                menu = menu.toggle(format!("{name}  {detail}"), mode == chosen, move |_, cx| {
                    dialog
                        .update(cx, |this, cx| {
                            this.change(|this| this.remote.fetch_tags = mode, cx)
                        })
                        .ok();
                });
            }
            menu
        });
        self.popup = Some(Popup::at(
            menu,
            event.position(),
            |this: &mut SettingsDialog| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    pub(super) fn render_git(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
        let has_project = self.project.is_some();
        let commit = self.commit;
        let push = self.push;
        let remote = self.remote;
        let chosen_update = self.update;
        let update_choice = |id: &'static str,
                             label: &'static str,
                             update: Option<UpdateMethod>,
                             cx: &mut Context<Self>| {
            Radio::new(id, chosen_update == update)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| this.set_update(update, cx)))
        };
        let stash_choice =
            |id: &'static str, label: &'static str, diff: StashDiff, cx: &mut Context<Self>| {
                Radio::new(id, remote.stash_diff == diff)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(|this| this.remote.stash_diff = diff, cx)
                    }))
            };
        let (tags_name, tags_detail) = fetch_tags_text(remote.fetch_tags);
        let program = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(super::section_title(t().git_path))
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
            .when(has_project, |this| {
                this.child(
                    Checkbox::new(
                        "settings-git-for-project",
                        CheckState::from_bool(self.git_for_project),
                    )
                    .label(t().git_for_project)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let for_project = !this.git_for_project;
                        this.set_git_for_project(for_project, cx)
                    })),
                )
            })
            .when(self.asking_about_project_git, |this| {
                this.child(
                    div()
                        .debug_selector(|| "settings-project-git-question".to_owned())
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(theme.radius)
                        .bg(theme.warning_soft)
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(t().project_git_title),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.text_secondary)
                                .child(t().project_git_detail),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    Button::new("settings-project-git-global")
                                        .label(t().set_as_global)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.leave_project_git(true, cx)
                                        })),
                                )
                                .child(
                                    Button::new("settings-project-git-revert")
                                        .label(t().revert)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.leave_project_git(false, cx)
                                        })),
                                )
                                .child(
                                    Button::new("settings-project-git-cancel")
                                        .ghost()
                                        .label(t().cancel)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.keep_project_git(cx)),
                                        ),
                                ),
                        ),
                )
            })
            .children(result);
        let commits = group(t().commit_group, cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(self.toggle(
                        "settings-staging-area",
                        t().staging_area_option,
                        commit.staging_area,
                        cx,
                        |this| this.commit.staging_area = !this.commit.staging_area,
                    ))
                    .child(div().pl(px(20.)).child(hint(t().staging_area_hint, cx))),
            )
            .child(self.toggle(
                "settings-warn-crlf",
                t().warn_crlf,
                commit.warn_crlf,
                cx,
                |this| this.commit.warn_crlf = !this.commit.warn_crlf,
            ))
            .child(self.toggle(
                "settings-warn-detached",
                t().warn_detached_head,
                commit.warn_detached_head,
                cx,
                |this| this.commit.warn_detached_head = !this.commit.warn_detached_head,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(self.toggle(
                        "settings-warn-large",
                        t().warn_large_files,
                        commit.warn_large_files,
                        cx,
                        |this| this.commit.warn_large_files = !this.commit.warn_large_files,
                    ))
                    .child(
                        div()
                            .w(px(72.))
                            .when(!commit.warn_large_files, |this| this.opacity(0.45))
                            .child(InputField::new(&self.large_file_limit)),
                    )
                    .child(t().megabytes),
            )
            .child(self.toggle(
                "settings-warn-names",
                t().warn_bad_file_names,
                commit.warn_bad_file_names,
                cx,
                |this| this.commit.warn_bad_file_names = !this.commit.warn_bad_file_names,
            ))
            .child(self.toggle(
                "settings-cherry-pick-suffix",
                t().cherry_pick_suffix,
                commit.cherry_pick_suffix,
                cx,
                |this| this.commit.cherry_pick_suffix = !this.commit.cherry_pick_suffix,
            ));
        let pushes = group(t().push_group, cx)
            .child(self.toggle(
                "settings-update-when-rejected",
                t().update_when_rejected,
                push.update_when_rejected,
                cx,
                |this| this.push.update_when_rejected = !this.push.update_when_rejected,
            ))
            .child(self.toggle(
                "settings-dialog-after-commit",
                t().dialog_after_commit,
                push.dialog_after_commit,
                cx,
                |this| this.push.dialog_after_commit = !this.push.dialog_after_commit,
            ))
            .child(
                indented().child(
                    self.toggle(
                        "settings-dialog-only-protected",
                        t().dialog_only_protected,
                        push.dialog_only_protected,
                        cx,
                        |this| this.push.dialog_only_protected = !this.push.dialog_only_protected,
                    )
                    .disabled(!push.dialog_after_commit),
                ),
            )
            .when(has_project, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_none().child(t().protected_branches))
                                .child(div().flex_1().child(InputField::new(&self.protected))),
                        )
                        .child(hint(t().protected_hint, cx)),
                )
            });
        let updates = group(t().update_group, cx)
            .when(has_project, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(18.))
                        .child(t().update_method)
                        .child(update_choice(
                            "settings-update-ask",
                            t().ask_every_time,
                            None,
                            cx,
                        ))
                        .child(update_choice(
                            "settings-update-merge",
                            t().merge,
                            Some(UpdateMethod::Merge),
                            cx,
                        ))
                        .child(update_choice(
                            "settings-update-rebase",
                            t().rebase,
                            Some(UpdateMethod::Rebase),
                            cx,
                        )),
                )
                .child(hint(t().project_only, cx))
            })
            .child(self.toggle(
                "settings-auto-fetch",
                t().auto_fetch,
                remote.incoming == IncomingCheck::Fetch,
                cx,
                |this| {
                    this.remote.incoming = if this.remote.incoming == IncomingCheck::Fetch {
                        IncomingCheck::LsRemote
                    } else {
                        IncomingCheck::Fetch
                    }
                },
            ))
            .child(
                self.toggle(
                    "settings-check-incoming",
                    t().check_incoming,
                    remote.incoming != IncomingCheck::None,
                    cx,
                    |this| {
                        this.remote.incoming = match this.remote.incoming {
                            IncomingCheck::None => IncomingCheck::LsRemote,
                            _ => IncomingCheck::None,
                        }
                    },
                )
                .disabled(remote.incoming == IncomingCheck::Fetch),
            );
        let tags = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(t().fetch_tags)
            .child(
                Button::new("settings-fetch-tags")
                    .small()
                    .label(format!("{tags_name}  {tags_detail}"))
                    .trailing_icon(IconName::ChevronDown)
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.open_fetch_tags(event, window, cx)
                    })),
            );
        let stash = group(t().stash, cx).child(t().stash_diff_title).child(
            indented()
                .child(stash_choice(
                    "settings-stash-local",
                    t().stash_diff_local,
                    StashDiff::Local,
                    cx,
                ))
                .child(stash_choice(
                    "settings-stash-parent",
                    t().stash_diff_parent,
                    StashDiff::Parent,
                    cx,
                )),
        );
        let signing = self
            .gpg
            .clone()
            .map(|gpg| group(t().gpg_group, cx).child(gpg));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(program)
            .children(self.problem.clone().map(|problem| {
                div()
                    .debug_selector(|| "settings-problem".to_owned())
                    .text_color(theme.danger_text)
                    .child(problem)
            }))
            .child(commits)
            .children(signing)
            .child(pushes)
            .child(updates)
            .child(tags)
            .child(stash)
    }
}
