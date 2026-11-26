use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::Result;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyContext, Pixels, Render, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, IconName, Theme};
use vcs::ObjectId;
use vcs::refs::Refs;
use vcs::status::Status;

use super::RefTarget;
use crate::commands::Command;
use crate::diff::{DiffRequest, Source};
use crate::format::{Times, short_hash};
use crate::i18n::{fill, t};
use crate::log::details::{DetailsEvent, DetailsPanel};
use crate::log::model::{LogData, RefKind};
use crate::log::view::CommitKey;
use crate::project::{Notice, Project, RepoState};
use crate::workspace::{PageView, Workspace};

const ROW_HEIGHT: Pixels = px(28.);
const DETAILS_WIDTH: Pixels = px(360.);

/// The commit a branch or tag points at in `refs`.
pub fn target_id(refs: &Refs, target: &RefTarget) -> Option<ObjectId> {
    match target.kind {
        RefKind::Local => refs.branch(&target.name).map(|branch| branch.target),
        RefKind::Remote => refs.remote_branch(&target.name).map(|branch| branch.target),
        RefKind::Tag => refs
            .tags
            .iter()
            .find(|tag| tag.name == target.name)
            .map(|tag| tag.target),
        // A commit named by its full hash.
        RefKind::Head => ObjectId::from_hex(target.name.as_bytes()).ok(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompareRow {
    Header(usize),
    Commit(u32),
    /// A section with no commits.
    Empty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompareEvent {
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    /// The user picked a command for a file of the selected commit.
    Command(Command),
}

/// The commits a branch has that the current branch lacks, and the other way round, with
/// the details of the one selected.
pub struct CompareView {
    data: Arc<LogData>,
    title: SharedString,
    sections: Vec<(SharedString, Vec<u32>)>,
    rows: Vec<CompareRow>,
    selected: Option<usize>,
    details: Entity<DetailsPanel>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<CompareEvent> for CompareView {}

impl Focusable for CompareView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CompareView {
    pub fn new(
        project: Entity<Project>,
        data: Arc<LogData>,
        title: SharedString,
        sections: Vec<(SharedString, Vec<u32>)>,
        cx: &mut Context<Self>,
    ) -> Self {
        let details = cx.new(|cx| DetailsPanel::new(project, cx));
        let subscription = cx.subscribe(&details, |_, _, event: &DetailsEvent, cx| match event {
            DetailsEvent::OpenDiff { requests, index } => cx.emit(CompareEvent::OpenDiff {
                requests: requests.clone(),
                index: *index,
            }),
            DetailsEvent::Command(command) => cx.emit(CompareEvent::Command(command.clone())),
            DetailsEvent::FileChosen => {}
        });
        let mut rows = Vec::new();
        for (index, (_, nodes)) in sections.iter().enumerate() {
            rows.push(CompareRow::Header(index));
            if nodes.is_empty() {
                rows.push(CompareRow::Empty);
            }
            rows.extend(nodes.iter().map(|node| CompareRow::Commit(*node)));
        }
        let mut view = Self {
            data,
            title,
            sections,
            rows,
            selected: None,
            details,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        };
        if let Some(first) = view
            .rows
            .iter()
            .position(|row| matches!(row, CompareRow::Commit(_)))
        {
            view.select(first, cx);
        }
        view
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// The subjects of each section's commits, newest first.
    pub fn section_subjects(&self) -> Vec<Vec<String>> {
        self.sections
            .iter()
            .map(|(_, nodes)| {
                nodes
                    .iter()
                    .map(|node| self.data.commit(*node).1.subject.to_owned())
                    .collect()
            })
            .collect()
    }

    pub fn details(&self) -> &Entity<DetailsPanel> {
        &self.details
    }

    fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(CompareRow::Commit(node)) = self.rows.get(row).copied() else {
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

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let commits: Vec<usize> = (0..self.rows.len())
            .filter(|row| matches!(self.rows[*row], CompareRow::Commit(_)))
            .collect();
        if commits.is_empty() {
            return;
        }
        let position = self
            .selected
            .and_then(|row| commits.iter().position(|candidate| *candidate == row));
        let next = match position {
            Some(position) => (position as isize + delta).clamp(0, commits.len() as isize - 1),
            None => 0,
        };
        self.select(commits[next as usize], cx);
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let times = Times::current(cx);
        range
            .filter(|row| *row < self.rows.len())
            .map(|row| self.render_row(row, &times, &theme, cx))
            .collect()
    }

    fn render_row(
        &self,
        row: usize,
        times: &Times,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base = div()
            .id(("compare-row", row))
            .debug_selector(move || format!("compare-row-{row}"))
            .size_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.));
        let content = match self.rows[row] {
            CompareRow::Header(section) => {
                let (label, nodes) = &self.sections[section];
                base.items_end()
                    .pb(px(5.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(fill(t().commit_count, &[("count", &nodes.len())])),
                    )
                    .into_any_element()
            }
            CompareRow::Empty => base
                .pl(px(24.))
                .text_color(theme.text_muted)
                .child(t().no_commits_here)
                .into_any_element(),
            CompareRow::Commit(node) => {
                let (_, commit) = self.data.commit(node);
                let selected = self.selected == Some(row);
                base.px(px(6.))
                    .rounded(px(5.))
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme.mono_font.clone())
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(short_hash(&commit.id, 8)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(commit.subject.to_owned()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(110.))
                            .truncate()
                            .text_color(theme.text_secondary)
                            .child(commit.author.name.clone()),
                    )
                    .child(
                        div()
                            .id(("compare-date", row))
                            .flex_none()
                            .w(px(120.))
                            .truncate()
                            .text_color(theme.text_muted)
                            .tooltip(times.tooltip_view(commit.author_time))
                            .child(times.relative(commit.author_time)),
                    )
                    .when_some(times.secondary(commit.author_time), |this, secondary| {
                        this.child(
                            div()
                                .id(("compare-secondary-date", row))
                                .debug_selector(move || format!("compare-secondary-date-{row}"))
                                .flex_none()
                                .w(px(160.))
                                .truncate()
                                .text_color(theme.text_muted)
                                .tooltip(times.tooltip_view(commit.author_time))
                                .child(secondary),
                        )
                    })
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

impl Render for CompareView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("List");
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar = ui::vertical_scrollbar("compare-scrollbar", &scroll_handle, window, cx);
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .key_context(context)
                    .track_focus(&self.focus_handle)
                    .on_action(
                        cx.listener(|this, _: &ui::SelectNext, _, cx| this.move_selection(1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                        this.move_selection(-1, cx)
                    }))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        uniform_list(
                            "compare-rows",
                            self.rows.len(),
                            cx.processor(Self::render_rows),
                        )
                        .track_scroll(&self.scroll)
                        .size_full()
                        .py(px(6.)),
                    )
                    .child(scrollbar),
            )
            .child(
                div()
                    .flex_none()
                    .w(DETAILS_WIDTH)
                    .h_full()
                    .border_l_1()
                    .border_color(theme.border)
                    .child(self.details.clone()),
            )
    }
}

/// Opens a tab with the commits `target` and the current branch don't share.
pub fn open_compare(
    workspace: &mut Workspace,
    target: RefTarget,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(data) = workspace.log().read(cx).data().cloned() else {
        return;
    };
    let repo = target.repos[0];
    let refs = data.repos[repo].refs.clone();
    let (Some(tip), Some(head)) = (target_id(&refs, &target), refs.head.target()) else {
        return;
    };
    let (Some(tip_node), Some(head_node)) = (data.node_of(repo, &tip), data.node_of(repo, &head))
    else {
        return;
    };
    let current = refs.head.branch().unwrap_or("HEAD").to_owned();
    let in_tip = data.dag.reachable(&[tip_node]);
    let in_head = data.dag.reachable(&[head_node]);
    let only = |inside: &[bool], outside: &[bool]| {
        let mut nodes: Vec<u32> = (0..data.dag.len() as u32)
            .filter(|node| inside[*node as usize] && !outside[*node as usize])
            .collect();
        nodes.sort_by_key(|node| Reverse(data.dag.time(*node)));
        nodes
    };
    let sections = vec![
        (
            fill(t().only_in, &[("name", &target.name), ("other", &current)]).into(),
            only(&in_tip, &in_head),
        ),
        (
            fill(t().only_in, &[("name", &current), ("other", &target.name)]).into(),
            only(&in_head, &in_tip),
        ),
    ];
    let title: SharedString = fill(
        t().compare_title,
        &[("name", &target.name), ("current", &current)],
    )
    .into();
    let project = workspace.project().clone();
    let view = cx.new(|cx| CompareView::new(project, data, title.clone(), sections, cx));
    let subscription = cx.subscribe_in(
        &view,
        window,
        |this, _, event: &CompareEvent, window, cx| match event {
            CompareEvent::OpenDiff { requests, index } => {
                this.open_diff(requests.clone(), *index, window, cx)
            }
            CompareEvent::Command(command) => this.run_command(command.clone(), window, cx),
        },
    );
    workspace.open_page(
        PageView::Compare(view),
        title,
        IconName::GitCompareArrows,
        subscription,
        window,
        cx,
    );
}

/// The files of `target` that differ from the working tree of repository `repo`.
fn worktree_requests(
    repo: usize,
    state: &RepoState,
    tip: ObjectId,
    status: Option<&Status>,
    name: &str,
) -> Result<Vec<DiffRequest>> {
    let gix = state.repo.gix();
    // Each path in the working tree, with the path the file has in the target.
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    if let Some(head) = state.refs.head.target() {
        for change in vcs::changes::between_commits(&gix, Some(tip), head)? {
            let old = change
                .old_path
                .clone()
                .unwrap_or_else(|| change.path.clone());
            paths.insert(change.path, old);
        }
    }
    for change in status
        .map(|status| status.changes.as_slice())
        .unwrap_or(&[])
    {
        paths.entry(change.path.clone()).or_insert_with(|| {
            change
                .old_path
                .clone()
                .unwrap_or_else(|| change.path.clone())
        });
    }
    let mut requests = Vec::new();
    for (path, tip_path) in paths {
        let old = match vcs::content::blob_in_commit(&gix, tip, &tip_path)? {
            Some(id) => Source::Blob(id),
            None => Source::Empty,
        };
        let new = if state.repo.root().join(&path).symlink_metadata().is_ok() {
            Source::Worktree
        } else {
            Source::Empty
        };
        if old == Source::Empty && new == Source::Empty {
            continue;
        }
        requests.push(DiffRequest {
            repo,
            path,
            old_path: tip_path,
            old,
            new,
            old_label: name.to_owned().into(),
            new_label: t().working_tree.into(),
        });
    }
    Ok(requests)
}

/// Compares `target` with the working tree file by file, in a comparison tab.
pub fn open_worktree_diff(
    workspace: &mut Workspace,
    target: RefTarget,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().read(cx);
    let repo = target.repos[0];
    let Some(state) = project.repos().get(repo).cloned() else {
        return;
    };
    let Some(tip) = target_id(&state.refs, &target) else {
        return;
    };
    let status = project.changes().read(cx).statuses().get(repo).cloned();
    let name = target.label();
    let label = name.clone();
    let find = cx.background_spawn(async move {
        worktree_requests(repo, &state, tip, status.as_deref(), &label)
    });
    cx.spawn_in(window, async move |this, cx| {
        let result = find.await;
        this.update_in(cx, |this, window, cx| match result {
            Ok(requests) if requests.is_empty() => this.show_notice(
                Notice::info(fill(t().same_as_worktree, &[("name", &name)])),
                window,
                cx,
            ),
            Ok(requests) => this.open_diff(requests, 0, window, cx),
            Err(error) => this.show_error(name, format!("{error:#}"), window, cx),
        })
        .ok();
    })
    .detach();
}
