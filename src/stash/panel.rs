use std::ops::Range;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyContext, MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use rustc_hash::FxHashSet;
use ui::{ActiveTheme, Button, Icon, IconName, Menu, Popup, Theme};
use vcs::ObjectId;
use vcs::changes::FileChange;
use vcs::refs::StashEntry;
use vcs::stash::StashContents;

use super::StashCommand;
use crate::commands::Command;
use crate::diff::{DiffRequest, Source};
use crate::file_icon::{change_color, file_icon};
use crate::format::{Times, short_hash};
use crate::i18n::t;
use crate::project::{Project, ProjectEvent};
use crate::settings::StashDiff;

const ROW_HEIGHT: Pixels = px(24.);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StashPanelEvent {
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    Command(Command),
}

/// A stash as the panel lists it.
struct StashItem {
    repo: usize,
    entry: StashEntry,
    branch: Option<String>,
    text: String,
    /// What it holds, read when it is first opened.
    contents: Option<StashContents>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Repo(usize),
    Stash(usize),
    File {
        item: usize,
        file: usize,
        untracked: bool,
    },
}

/// The stashes of the project, each with the files it holds.
pub struct StashPanel {
    project: Entity<Project>,
    /// The name of each repository, as of the last reading.
    repo_names: Vec<String>,
    items: Vec<StashItem>,
    expanded: FxHashSet<ObjectId>,
    rows: Vec<Row>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<StashPanelEvent> for StashPanel {}

impl Focusable for StashPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StashPanel {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
            if *event == ProjectEvent::HistoryChanged {
                this.reload(cx);
            }
        });
        let mut panel = Self {
            project,
            repo_names: Vec::new(),
            items: Vec::new(),
            expanded: FxHashSet::default(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            popup: None,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        };
        panel.reload(cx);
        panel
    }

    /// The label of each row, top to bottom, and how deep it sits.
    pub fn row_labels(&self) -> Vec<(usize, String)> {
        self.rows
            .iter()
            .map(|row| match *row {
                Row::Repo(repo) => (0, self.repo_names[repo].clone()),
                Row::Stash(item) => (0, self.items[item].text.clone()),
                Row::File {
                    item,
                    file,
                    untracked,
                } => (1, self.file(item, file, untracked).path.clone()),
            })
            .collect()
    }

    fn file(&self, item: usize, file: usize, untracked: bool) -> &FileChange {
        let contents = self.items[item]
            .contents
            .as_ref()
            .expect("files show only for opened stashes");
        if untracked {
            &contents.untracked[file]
        } else {
            &contents.tracked[file]
        }
    }

    /// Reads the stashes again, keeping which are open and which row is chosen.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let chosen = self.selected_commit();
        let project = self.project.read(cx);
        self.repo_names = project
            .repos()
            .iter()
            .map(|state| state.repo.name().to_owned())
            .collect();
        let mut items = Vec::new();
        for (repo, state) in project.repos().iter().enumerate() {
            for entry in &state.refs.stashes {
                let (branch, text) = vcs::stash::describe(&entry.message);
                let contents = if self.expanded.contains(&entry.commit) {
                    Some(
                        vcs::stash::contents(&state.repo.gix(), entry.commit)
                            .expect("a listed stash can be read"),
                    )
                } else {
                    None
                };
                items.push(StashItem {
                    repo,
                    entry: entry.clone(),
                    branch: branch.map(str::to_owned),
                    text: text.to_owned(),
                    contents,
                });
            }
        }
        self.items = items;
        self.expanded
            .retain(|commit| self.items.iter().any(|item| item.entry.commit == *commit));
        self.rebuild_rows(cx);
        self.selected = chosen.and_then(|commit| {
            self.rows.iter().position(
                |row| matches!(row, Row::Stash(item) if self.items[*item].entry.commit == commit),
            )
        });
        cx.notify();
    }

    fn rebuild_rows(&mut self, cx: &App) {
        let many = self.project.read(cx).repos().len() > 1;
        let mut rows = Vec::new();
        let mut last_repo = None;
        for (index, item) in self.items.iter().enumerate() {
            if many && last_repo != Some(item.repo) {
                rows.push(Row::Repo(item.repo));
                last_repo = Some(item.repo);
            }
            rows.push(Row::Stash(index));
            if let Some(contents) = &item.contents
                && self.expanded.contains(&item.entry.commit)
            {
                rows.extend((0..contents.tracked.len()).map(|file| Row::File {
                    item: index,
                    file,
                    untracked: false,
                }));
                rows.extend((0..contents.untracked.len()).map(|file| Row::File {
                    item: index,
                    file,
                    untracked: true,
                }));
            }
        }
        self.rows = rows;
    }

    /// The stash the chosen row belongs to.
    fn selected_item(&self) -> Option<usize> {
        match self.rows.get(self.selected?)? {
            Row::Stash(item) | Row::File { item, .. } => Some(*item),
            Row::Repo(_) => None,
        }
    }

    pub fn selected_commit(&self) -> Option<ObjectId> {
        self.selected_item()
            .map(|item| self.items[item].entry.commit)
    }

    pub fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if row < self.rows.len() {
            self.selected = Some(row);
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Opens or closes stash `item`, reading what it holds the first time.
    pub fn toggle(&mut self, item: usize, cx: &mut Context<Self>) {
        let commit = self.items[item].entry.commit;
        if !self.expanded.remove(&commit) {
            if self.items[item].contents.is_none() {
                let gix = self.project.read(cx).repos()[self.items[item].repo]
                    .repo
                    .gix();
                self.items[item].contents =
                    Some(vcs::stash::contents(&gix, commit).expect("a listed stash can be read"));
            }
            self.expanded.insert(commit);
        }
        let chosen = self.selected_commit();
        self.rebuild_rows(cx);
        self.selected = chosen.and_then(|commit| {
            self.rows.iter().position(
                |row| matches!(row, Row::Stash(item) if self.items[*item].entry.commit == commit),
            )
        });
        cx.notify();
    }

    /// Compares the files of the stash of `row`, starting at `row`'s file: each with the file
    /// in the working tree, or with the commit the stash was made on, as the settings say.
    pub fn open_file(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(Row::File {
            item,
            file,
            untracked,
        }) = self.rows.get(row).copied()
        else {
            return;
        };
        let stash = &self.items[item];
        let contents = stash
            .contents
            .as_ref()
            .expect("an opened stash has its files");
        let base_label: SharedString = short_hash(&contents.base, 8).into();
        let stash_label: SharedString = format!("stash@{{{}}}", stash.entry.index).into();
        let source = |version: Option<&vcs::changes::Version>| match version {
            Some(version) => Source::Blob(version.id),
            None => Source::Empty,
        };
        // The stash's tracked files come first, then its untracked ones.
        let index = if untracked {
            contents.tracked.len() + file
        } else {
            file
        };
        let with_parent = crate::settings::get(cx).remote.stash_diff == StashDiff::Parent;
        let requests = contents
            .tracked
            .iter()
            .chain(&contents.untracked)
            .map(|change| {
                if with_parent {
                    DiffRequest {
                        repo: stash.repo,
                        path: change.path.clone(),
                        old_path: change
                            .old_path
                            .clone()
                            .unwrap_or_else(|| change.path.clone()),
                        old: source(change.old.as_ref()),
                        new: source(change.new.as_ref()),
                        old_label: base_label.clone(),
                        new_label: stash_label.clone(),
                    }
                } else {
                    DiffRequest {
                        repo: stash.repo,
                        path: change.path.clone(),
                        old_path: change.path.clone(),
                        old: source(change.new.as_ref()),
                        new: Source::Worktree,
                        old_label: stash_label.clone(),
                        new_label: t().local.into(),
                    }
                }
            })
            .collect();
        cx.emit(StashPanelEvent::OpenDiff { requests, index });
    }

    fn command(&mut self, command: StashCommand, cx: &mut Context<Self>) {
        cx.emit(StashPanelEvent::Command(command.into()));
    }

    /// Runs `make` with the chosen stash.
    fn on_selected(
        &mut self,
        make: impl FnOnce(usize, ObjectId) -> StashCommand,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self.selected_item() {
            let stash = &self.items[item];
            let command = make(stash.repo, stash.entry.commit);
            self.command(command, cx);
        }
    }

    fn activate(&mut self, row: usize, cx: &mut Context<Self>) {
        match self.rows.get(row).copied() {
            Some(Row::Stash(item)) => self.toggle(item, cx),
            Some(Row::File { .. }) => self.open_file(row, cx),
            _ => {}
        }
    }

    fn open_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(row, cx);
        let Some(item) = self.selected_item() else {
            return;
        };
        let (repo, commit) = (self.items[item].repo, self.items[item].entry.commit);
        let panel = cx.entity().downgrade();
        let run = move |command: StashCommand| {
            let panel = panel.clone();
            move |_: &mut Window, cx: &mut App| {
                panel
                    .update(cx, |panel, cx| panel.command(command.clone(), cx))
                    .ok();
            }
        };
        let menu = Menu::build(window, cx, |menu| {
            menu.entry_with(
                t().apply_stash,
                Some(IconName::ArchiveRestore),
                None,
                false,
                run(StashCommand::Apply {
                    repo,
                    commit,
                    pop: false,
                }),
            )
            .entry_with(
                t().pop_stash,
                Some(IconName::PackageOpen),
                None,
                false,
                run(StashCommand::Apply {
                    repo,
                    commit,
                    pop: true,
                }),
            )
            .entry_with(
                t().unstash_as_branch_action,
                Some(IconName::GitBranchPlus),
                None,
                false,
                run(StashCommand::Branch {
                    repo,
                    commit,
                    name: None,
                }),
            )
            .separator()
            .entry_with(
                t().drop_stash,
                Some(IconName::Trash2),
                None,
                false,
                run(StashCommand::Drop {
                    repo,
                    commit,
                    confirmed: false,
                }),
            )
            .entry_with(
                t().clear_stashes_action,
                None,
                None,
                false,
                run(StashCommand::Clear {
                    repo,
                    confirmed: false,
                }),
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut StashPanel| &mut this.popup,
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
        let selected = self.selected == Some(row);
        let base = div()
            .id(("stash-row", row))
            .debug_selector(move || format!("stash-row-{row}"))
            .size_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(6.))
            .rounded(px(5.))
            .when(selected, |this| this.bg(theme.selected))
            .when(!selected, |this| this.hover(|style| style.bg(theme.hover)));
        let content = match self.rows[row] {
            Row::Repo(repo) => base
                .text_size(px(12.))
                .text_color(theme.text_muted)
                .child(self.repo_names[repo].clone())
                .into_any_element(),
            Row::Stash(item) => {
                let stash = &self.items[item];
                let open = self.expanded.contains(&stash.entry.commit);
                base.child(
                    div()
                        .id(("stash-chevron", row))
                        .debug_selector(move || format!("stash-chevron-{row}"))
                        .flex_none()
                        .child(
                            Icon::new(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(px(12.))
                            .text_color(theme.text_muted),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(item, cx))),
                )
                .child(
                    Icon::new(IconName::Archive)
                        .size(px(14.))
                        .text_color(theme.text_secondary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text)
                        .child(stash.text.clone()),
                )
                .when_some(stash.branch.clone(), |this, branch| {
                    this.child(
                        div()
                            .flex_none()
                            .max_w(px(110.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(branch),
                    )
                })
                .child(
                    div()
                        .id(("stash-date", row))
                        .debug_selector(move || format!("stash-date-{row}"))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .tooltip(times.tooltip_view(stash.entry.time))
                        .child(times.relative(stash.entry.time)),
                )
                .into_any_element()
            }
            Row::File {
                item,
                file,
                untracked,
            } => {
                let change = self.file(item, file, untracked);
                let (folder, name) = match change.path.rsplit_once('/') {
                    Some((folder, name)) => (folder.to_owned(), name.to_owned()),
                    None => (String::new(), change.path.clone()),
                };
                let color = change_color(change.kind, theme);
                base.pl(px(34.))
                    .child(file_icon(&change.path, px(14.), theme))
                    .child(div().flex_none().text_color(color).child(name))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(folder),
                    )
                    .when(untracked, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(theme.text_muted)
                                .child(t().untracked_badge),
                        )
                    })
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(6.))
            .child(content)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.select(row, cx);
                    if event.click_count >= 2 {
                        this.activate(row, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.open_menu(row, event.position, window, cx);
                }),
            )
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chosen = self.selected_item().is_some();
        let repos: Vec<usize> = (0..self.project.read(cx).repos().len()).collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(36.))
            .pt(px(6.))
            .gap(px(2.))
            .child(
                Button::new("stash-save")
                    .ghost()
                    .small()
                    .icon(IconName::Archive)
                    .tooltip(t().stash_changes_action)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.command(
                            StashCommand::Save {
                                repos: repos.clone(),
                                spec: None,
                            },
                            cx,
                        )
                    })),
            )
            .child(
                Button::new("stash-apply")
                    .ghost()
                    .small()
                    .icon(IconName::ArchiveRestore)
                    .tooltip(t().apply_stash)
                    .disabled(!chosen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.on_selected(
                            |repo, commit| StashCommand::Apply {
                                repo,
                                commit,
                                pop: false,
                            },
                            cx,
                        )
                    })),
            )
            .child(
                Button::new("stash-pop")
                    .ghost()
                    .small()
                    .icon(IconName::PackageOpen)
                    .tooltip(t().pop_stash)
                    .disabled(!chosen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.on_selected(
                            |repo, commit| StashCommand::Apply {
                                repo,
                                commit,
                                pop: true,
                            },
                            cx,
                        )
                    })),
            )
            .child(
                Button::new("stash-drop")
                    .ghost()
                    .small()
                    .icon(IconName::Trash2)
                    .tooltip(t().drop_stash)
                    .disabled(!chosen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.on_selected(
                            |repo, commit| StashCommand::Drop {
                                repo,
                                commit,
                                confirmed: false,
                            },
                            cx,
                        )
                    })),
            )
    }
}

impl Render for StashPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("List");
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar = ui::vertical_scrollbar("stash-scrollbar", &scroll_handle, window, cx);
        let toolbar = self.render_toolbar(cx);
        let body = if self.items.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .px(px(24.))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(t().no_stashes),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(t().no_stashes_hint),
                )
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .child(
                    uniform_list(
                        "stash-rows",
                        self.rows.len(),
                        cx.processor(Self::render_rows),
                    )
                    .track_scroll(&self.scroll)
                    .size_full()
                    .py(px(2.)),
                )
                .child(scrollbar)
                .into_any_element()
        };
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                let next = this.selected.map_or(0, |row| row + 1);
                this.select(next, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                let previous = this.selected.map_or(0, |row| row.saturating_sub(1));
                this.select(previous, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| {
                if let Some(row) = this.selected {
                    this.activate(row, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ui::Expand, _, cx| {
                if let Some(Row::Stash(item)) =
                    this.selected.and_then(|row| this.rows.get(row)).copied()
                    && !this.expanded.contains(&this.items[item].entry.commit)
                {
                    this.toggle(item, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ui::Collapse, _, cx| {
                if let Some(item) = this.selected_item()
                    && this.expanded.contains(&this.items[item].entry.commit)
                {
                    this.toggle(item, cx);
                }
            }))
            .size_full()
            .flex()
            .text_size(px(13.))
            .child(toolbar)
            .child(body)
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}
