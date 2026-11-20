use std::cmp::Reverse;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, IntoElement, KeyContext, Pixels, Render, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use ui::{
    ActiveTheme, Button, CheckState, Checkbox, Icon, IconName, InputField, MODAL_PRIORITY, Menu,
    Popup, TextInput, TextInputEvent, Theme,
};
use vcs::ObjectId;

use super::{PushSpec, PushTags, RemoteCommand, operations};
use crate::i18n::t;
use crate::log::details::DetailsPanel;
use crate::log::model::LogData;
use crate::log::view::CommitKey;
use crate::project::{Project, RepoState};

const ROW_HEIGHT: Pixels = px(26.);
const DETAILS_WIDTH: Pixels = px(320.);

/// What one repository would push: a branch, where to, and the commits that go with it.
pub struct PushPlan {
    pub repo: usize,
    pub repo_name: SharedString,
    pub source: String,
    /// The commit of `source` to push up to, when not its tip.
    pub up_to: Option<ObjectId>,
    pub remote: String,
    pub target: Entity<TextInput>,
    pub has_upstream: bool,
    /// Commits the remote lacks, newest first, as nodes of the log's graph.
    pub commits: Vec<u32>,
    /// Why this repository can't push, if it can't.
    pub problem: Option<SharedString>,
}

impl PushPlan {
    /// Whether the remote has no branch of the target's name yet.
    pub fn is_new(&self, project: &Project, cx: &App) -> bool {
        let target = self.target.read(cx).text().trim().to_owned();
        project.repos()[self.repo]
            .refs
            .remote_branch(&format!("{}/{}", self.remote, target))
            .is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PushRow {
    Repo(usize),
    Commit(usize, u32),
    /// Says the repository has nothing to push.
    Nothing(usize),
}

/// The commits each repository would push, where they go, and the button that pushes them.
pub struct PushDialog {
    project: Entity<Project>,
    data: Arc<LogData>,
    plans: Vec<PushPlan>,
    rows: Vec<PushRow>,
    selected: Option<usize>,
    details: Entity<DetailsPanel>,
    tags: bool,
    tag_mode: PushTags,
    popup: Option<Popup>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for PushDialog {}

/// The user asked to add a remote to a repository that has none to push to; it holds the
/// repository's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefineRemote(pub usize);

impl EventEmitter<DefineRemote> for PushDialog {}

impl Focusable for PushDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Where a branch goes when pushed as it is: the remote of its upstream, else `origin`, else
/// the first remote, and the upstream's name there, else its own.
pub struct DefaultPush {
    pub source: String,
    pub remote: Option<String>,
    pub target: String,
    pub has_upstream: bool,
}

/// Where branch `branch` of the repository `state` describes goes when pushed as it is; the
/// current branch when absent. `None` when no branch is checked out.
pub fn default_push(state: &RepoState, branch: Option<&str>) -> Option<DefaultPush> {
    let refs = &state.refs;
    let source = branch.or(refs.head.branch())?.to_owned();
    let upstream = refs
        .branch(&source)
        .and_then(|branch| branch.upstream.as_deref())
        .and_then(|upstream| refs.remote_branch(upstream));
    let remote = upstream
        .map(|branch| branch.remote.clone())
        .or_else(|| {
            refs.remotes
                .iter()
                .find(|remote| remote.name == "origin")
                .map(|remote| remote.name.clone())
        })
        .or_else(|| refs.remotes.first().map(|remote| remote.name.clone()));
    Some(DefaultPush {
        target: upstream
            .map(|branch| branch.name.clone())
            .unwrap_or_else(|| source.clone()),
        has_upstream: upstream.is_some(),
        remote,
        source,
    })
}

/// The commits of `data` that pushing `source` of repository `repo` up to `up_to` sends to
/// `remote`, newest first: what the upstream, or anything on that remote, lacks.
pub fn commits_to_push(
    state: &RepoState,
    data: &LogData,
    repo: usize,
    source: &str,
    remote: &str,
    up_to: Option<ObjectId>,
) -> Vec<u32> {
    let refs = &state.refs;
    let Some(local) = refs.branch(source) else {
        return Vec::new();
    };
    let upstream = local
        .upstream
        .as_deref()
        .and_then(|upstream| refs.remote_branch(upstream));
    let Some(tip) = data.node_of(repo, &up_to.unwrap_or(local.target)) else {
        return Vec::new();
    };
    let known: Vec<u32> = match upstream {
        Some(upstream) => data.node_of(repo, &upstream.target).into_iter().collect(),
        None => refs
            .remote_branches
            .iter()
            .filter(|branch| branch.remote == remote)
            .filter_map(|branch| data.node_of(repo, &branch.target))
            .collect(),
    };
    let ahead = data.dag.reachable(&[tip]);
    let behind = data.dag.reachable(&known);
    let mut commits: Vec<u32> = (0..data.dag.len() as u32)
        .filter(|node| ahead[*node as usize] && !behind[*node as usize])
        .collect();
    commits.sort_by_key(|node| Reverse(data.dag.time(*node)));
    commits
}

/// What repository `repo`, read as `state`, would push from `branch`, the current branch
/// when absent, up to commit `up_to` when given.
fn plan(
    state: &RepoState,
    data: &LogData,
    repo: usize,
    branch: Option<&str>,
    up_to: Option<ObjectId>,
    window: &mut Window,
    cx: &mut App,
) -> Option<PushPlan> {
    let DefaultPush {
        source,
        remote,
        target: target_name,
        has_upstream,
    } = default_push(state, branch)?;
    let local = state.refs.branch(&source);
    let target = cx.new(|cx| TextInput::new(window, cx).with_text(target_name));
    let mut problem = None;
    let mut commits = Vec::new();
    match (&remote, local) {
        (None, _) => problem = Some(t().no_remote.into()),
        (_, None) => problem = Some(t().detached_head.into()),
        (Some(remote), Some(_)) => {
            commits = commits_to_push(state, data, repo, &source, remote, up_to);
        }
    }
    Some(PushPlan {
        repo,
        repo_name: state.repo.name().to_owned().into(),
        source,
        up_to,
        remote: remote.unwrap_or_default(),
        target,
        has_upstream,
        commits,
        problem,
    })
}

impl PushDialog {
    pub fn new(
        project: Entity<Project>,
        data: Arc<LogData>,
        repos: Vec<usize>,
        branch: Option<String>,
        up_to: Option<ObjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let states: Vec<RepoState> = project.read(cx).repos().to_vec();
        let mut plans = Vec::new();
        for repo in repos {
            let branch = branch.as_deref();
            if let Some(plan) = plan(&states[repo], &data, repo, branch, up_to, window, cx) {
                plans.push(plan);
            }
        }
        let mut subscriptions = Vec::new();
        for plan in &plans {
            subscriptions.push(cx.observe(&plan.target, |this, _, cx| this.rebuild_rows(cx)));
            subscriptions.push(cx.subscribe(
                &plan.target,
                |this, _, event: &TextInputEvent, cx| {
                    if *event == TextInputEvent::Submitted {
                        this.push(false, cx);
                    }
                },
            ));
        }
        let details = cx.new(|cx| DetailsPanel::new(project.clone(), cx));
        let mut dialog = Self {
            project,
            data,
            plans,
            rows: Vec::new(),
            selected: None,
            details,
            tags: false,
            tag_mode: PushTags::Following,
            popup: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        dialog.rebuild_rows(cx);
        dialog.move_selection(1, cx);
        dialog
    }

    pub fn plans(&self) -> &[PushPlan] {
        &self.plans
    }

    pub fn details(&self) -> &Entity<DetailsPanel> {
        &self.details
    }

    /// The subject of the commit chosen in the list.
    pub fn selected_subject(&self) -> Option<String> {
        match self.rows.get(self.selected?)? {
            PushRow::Commit(_, node) => Some(self.data.commit(*node).1.subject.to_string()),
            _ => None,
        }
    }

    pub fn set_tags(&mut self, tags: bool, mode: PushTags, cx: &mut Context<Self>) {
        self.tags = tags;
        self.tag_mode = mode;
        cx.notify();
    }

    /// Lists each repository with the commits it would push, keeping the chosen commit.
    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let chosen = self.selected.and_then(|row| self.rows.get(row).copied());
        let project = self.project.read(cx);
        let mut rows = Vec::with_capacity(
            self.plans
                .iter()
                .map(|plan| plan.commits.len() + 2)
                .sum::<usize>(),
        );
        for (index, plan) in self.plans.iter().enumerate() {
            rows.push(PushRow::Repo(index));
            if plan.problem.is_some() {
                continue;
            }
            if !plan.commits.is_empty() {
                rows.extend(
                    plan.commits
                        .iter()
                        .map(|node| PushRow::Commit(index, *node)),
                );
            } else if !plan.is_new(project, cx) {
                rows.push(PushRow::Nothing(index));
            }
        }
        self.rows = rows;
        self.selected = chosen.and_then(|chosen| self.rows.iter().position(|row| *row == chosen));
        cx.notify();
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(PushRow::Commit(_, node)) = self.rows.get(row).copied() else {
            return;
        };
        self.selected = Some(row);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        let (repo, commit) = self.data.commit(node);
        let key = CommitKey {
            repo,
            id: commit.id,
        };
        let data = self.data.clone();
        self.details
            .update(cx, |details, cx| details.show(vec![key], data, cx));
        cx.notify();
    }

    /// Chooses the next commit before (`delta` below zero) or after the chosen one.
    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let step = if delta < 0 { -1 } else { 1 };
        let mut row = match self.selected {
            Some(row) => row as isize + delta,
            None => 0,
        };
        while row >= 0 && (row as usize) < self.rows.len() {
            if matches!(self.rows[row as usize], PushRow::Commit(..)) {
                self.select(row as usize, cx);
                return;
            }
            row += step;
        }
    }

    /// The first target that is a protected branch, as `origin/main`, which can't be force
    /// pushed to.
    pub fn protected_target(&self, cx: &App) -> Option<String> {
        let project = self.project.read(cx);
        let protected =
            crate::protected::ProtectedBranches::of(&crate::settings::project(cx, project.root()));
        self.plans
            .iter()
            .filter(|plan| plan.problem.is_none())
            .map(|plan| {
                (
                    plan.remote.clone(),
                    plan.target.read(cx).text().trim().to_owned(),
                )
            })
            .find(|(_, target)| protected.matches(target))
            .map(|(remote, target)| format!("{remote}/{target}"))
    }

    /// Whether some repository has something to push and a branch to push it to.
    pub fn can_push(&self, cx: &App) -> bool {
        let project = self.project.read(cx);
        self.plans.iter().any(|plan| {
            plan.problem.is_none()
                && !plan.target.read(cx).text().trim().is_empty()
                && (!plan.commits.is_empty() || plan.is_new(project, cx) || self.tags)
        })
    }

    pub fn push(&mut self, force: bool, cx: &mut Context<Self>) {
        if !self.can_push(cx) || (force && self.protected_target(cx).is_some()) {
            return;
        }
        let tags = if self.tags {
            self.tag_mode
        } else {
            PushTags::None
        };
        let specs: Vec<PushSpec> = self
            .plans
            .iter()
            .filter(|plan| plan.problem.is_none())
            .map(|plan| PushSpec {
                repo: plan.repo,
                remote: plan.remote.clone(),
                source: plan.source.clone(),
                up_to: plan.up_to,
                target: plan.target.read(cx).text().trim().to_owned(),
                set_upstream: !plan.has_upstream,
                force,
                tags,
                commits: plan.commits.len(),
            })
            .collect();
        let command = RemoteCommand::PushNow(specs);
        self.project.update(cx, |project, cx| {
            project.run_operation(
                command.title(),
                move |context| operations::run(context, command),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }

    fn open_tag_modes(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = cx.entity().downgrade();
        let mode = self.tag_mode;
        let menu = Menu::build(window, cx, |menu| {
            let following = dialog.clone();
            let all = dialog.clone();
            menu.toggle(
                t().tags_following,
                mode == PushTags::Following,
                move |_, cx| {
                    following
                        .update(cx, |this, cx| this.set_tags(true, PushTags::Following, cx))
                        .ok();
                },
            )
            .toggle(t().tags_all, mode == PushTags::All, move |_, cx| {
                all.update(cx, |this, cx| this.set_tags(true, PushTags::All, cx))
                    .ok();
            })
        });
        self.popup = Some(Popup::at(
            menu,
            event.position(),
            |this: &mut PushDialog| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        range
            .filter(|row| *row < self.rows.len())
            .map(|row| self.render_row(row, &theme, cx))
            .collect()
    }

    fn render_repo(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let plan = &self.plans[index];
        let new = plan.problem.is_none() && plan.is_new(self.project.read(cx), cx);
        let missing_remote = plan.remote.is_empty();
        let repo = plan.repo;
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .overflow_hidden()
            .child(
                Icon::new(IconName::GitBranch)
                    .size(px(14.))
                    .text_color(theme.brand),
            )
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .child(plan.source.clone()),
            )
            .child(
                Icon::new(IconName::ArrowRight)
                    .size(px(13.))
                    .text_color(theme.text_muted),
            )
            .when_some(plan.problem.clone(), |this, problem| {
                this.child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme.danger_text)
                        .child(problem),
                )
            })
            .when(missing_remote, |this| {
                this.child(
                    Button::new(("push-define-remote", index))
                        .ghost()
                        .small()
                        .label(t().define_remote)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(DefineRemote(repo));
                            cx.emit(DismissEvent);
                        })),
                )
            })
            .when(plan.problem.is_none(), |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_color(theme.text_secondary)
                        .child(format!("{} :", plan.remote)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(150.))
                        .debug_selector(move || format!("push-target-{index}"))
                        .child(InputField::new(&plan.target).height(px(22.))),
                )
            })
            .when(new, |this| {
                this.child(
                    div()
                        .flex_none()
                        .px(px(5.))
                        .rounded(px(4.))
                        .bg(theme.success_soft)
                        .text_size(px(11.))
                        .text_color(theme.success_text)
                        .child(t().new_branch_badge),
                )
            })
            .when(self.plans.len() > 1, |this| {
                this.child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(plan.repo_name.clone()),
                )
            })
            .into_any_element()
    }

    fn render_row(&self, row: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let content = match self.rows[row] {
            PushRow::Repo(index) => self.render_repo(index, theme, cx),
            PushRow::Nothing(_) => div()
                .debug_selector(|| "push-nothing".to_owned())
                .size_full()
                .flex()
                .items_center()
                .pl(px(30.))
                .text_color(theme.text_muted)
                .child(t().nothing_to_push)
                .into_any_element(),
            PushRow::Commit(_, node) => {
                let (_, commit) = self.data.commit(node);
                let selected = self.selected == Some(row);
                div()
                    .id(("push-commit", row))
                    .debug_selector(move || format!("push-row-{row}"))
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(28.))
                    .pr(px(8.))
                    .rounded(px(5.))
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .child(
                        Icon::new(IconName::GitCommitHorizontal)
                            .size(px(13.))
                            .text_color(theme.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(commit.subject.to_owned()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(row, cx)
                    }))
                    .into_any_element()
            }
        };
        // The row fills the list's width, with the selection inset from its edges.
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(6.))
            .child(content)
            .into_any_element()
    }
}

impl Render for PushDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut dialog_context = KeyContext::default();
        dialog_context.add("Dialog");
        let mut list_context = KeyContext::default();
        list_context.add("List");
        let can_push = self.can_push(cx);
        let protected_target = self.protected_target(cx);
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar = ui::vertical_scrollbar("push-scrollbar", &scroll_handle, window, cx);
        ui::dialog_panel(t().push_title, px(820.), cx)
            .key_context(dialog_context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.push(false, cx)))
            .child(
                div()
                    .flex()
                    .h(px(400.))
                    .mx(px(20.))
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .key_context(list_context)
                            .track_focus(&self.focus_handle)
                            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                                this.move_selection(1, cx)
                            }))
                            .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                                this.move_selection(-1, cx)
                            }))
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(
                                uniform_list(
                                    "push-rows",
                                    self.rows.len(),
                                    cx.processor(Self::render_rows),
                                )
                                .track_scroll(&self.scroll)
                                .size_full()
                                .py(px(4.)),
                            )
                            .child(scrollbar),
                    )
                    .child(
                        div()
                            .w(DETAILS_WIDTH)
                            .flex_none()
                            .h_full()
                            .border_l_1()
                            .border_color(theme.border)
                            .child(self.details.clone()),
                    ),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Checkbox::new("push-tags", CheckState::from_bool(self.tags))
                                    .label(t().push_tags)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let mode = this.tag_mode;
                                        this.set_tags(!this.tags, mode, cx)
                                    })),
                            )
                            .when(self.tags, |this| {
                                this.child(
                                    Button::new("push-tag-mode")
                                        .ghost()
                                        .small()
                                        .label(match self.tag_mode {
                                            PushTags::All => t().tags_all,
                                            _ => t().tags_following,
                                        })
                                        .trailing_icon(IconName::ChevronDown)
                                        .on_click(cx.listener(
                                            |this, event: &ClickEvent, window, cx| {
                                                this.open_tag_modes(event, window, cx)
                                            },
                                        )),
                                )
                            }),
                    )
                    .child(
                        Button::new("push-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("push-force")
                            .label(t().force_push)
                            .disabled(!can_push || protected_target.is_some())
                            .when_some(protected_target, |button, target| {
                                button.tooltip(crate::i18n::fill(
                                    t().force_push_protected,
                                    &[("target", &target)],
                                ))
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.push(true, cx))),
                    )
                    .child(
                        Button::new("push-confirm")
                            .primary()
                            .label(t().push)
                            .disabled(!can_push)
                            .on_click(cx.listener(|this, _, _, cx| this.push(false, cx))),
                    ),
            )
            .children(
                self.popup
                    .as_ref()
                    .map(|popup| popup.render_above(MODAL_PRIORITY)),
            )
    }
}
