use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, IntoElement, KeyContext, MouseButton, MouseDownEvent,
    Pixels, Point, Render, SharedString, Subscription, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, Button, Icon, IconName, Menu, Popup, Theme};
use vcs::refs::Head;
use vcs::worktree::Worktree;

use super::{WorktreeCommand, folder_name};
use crate::commands::Command;
use crate::format::short_hash;
use crate::i18n::t;
use crate::project::{Project, ProjectEvent};

const ROW_HEIGHT: Pixels = px(46.);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreesEvent {
    Command(Command),
}

/// A row of the list: a repository's name above its working trees, or a working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeRow {
    Repo(usize),
    Worktree { repo: usize, worktree: Worktree },
}

enum State {
    Loading,
    Failed(String),
    Ready,
}

/// The working trees of every repository of the project: where each is, what it has checked
/// out, and ways to add, open and remove them.
pub struct WorktreesView {
    project: Entity<Project>,
    state: State,
    rows: Vec<WorktreeRow>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorktreesEvent> for WorktreesView {}

impl Focusable for WorktreesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorktreesView {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
            if let ProjectEvent::HistoryChanged = event {
                this.load(cx);
            }
        })];
        let mut view = Self {
            project,
            state: State::Loading,
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            popup: None,
            focus_handle: cx.focus_handle(),
            _load: None,
            _subscriptions: subscriptions,
        };
        view.load(cx);
        view
    }

    pub fn rows(&self) -> &[WorktreeRow] {
        &self.rows
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, State::Loading)
    }

    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref()?.view::<Menu>()
    }

    /// Reads the working trees of every repository again.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let repos: Vec<_> = self
            .project
            .read(cx)
            .repos()
            .iter()
            .map(|state| state.repo.clone())
            .collect();
        let read = cx.background_spawn(async move {
            repos
                .iter()
                .map(|repo| vcs::worktree::worktrees(&repo.gix()))
                .collect::<anyhow::Result<Vec<_>>>()
        });
        self._load = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                match read {
                    Ok(found) => {
                        let several = found.len() > 1;
                        this.rows = found
                            .into_iter()
                            .enumerate()
                            .flat_map(|(repo, worktrees)| {
                                several
                                    .then_some(WorktreeRow::Repo(repo))
                                    .into_iter()
                                    .chain(worktrees.into_iter().map(move |worktree| {
                                        WorktreeRow::Worktree { repo, worktree }
                                    }))
                            })
                            .collect();
                        this.selected = this
                            .selected
                            .filter(|row| *row < this.rows.len())
                            .or_else(|| this.first_worktree());
                        this.state = State::Ready;
                    }
                    Err(error) => this.state = State::Failed(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn first_worktree(&self) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| matches!(row, WorktreeRow::Worktree { .. }))
    }

    /// Whether `path` is the working tree this window shows.
    fn is_current(&self, repo: usize, path: &Path, cx: &App) -> bool {
        self.project.read(cx).repos()[repo].repo.root() == path
    }

    pub fn select(&mut self, row: usize, cx: &mut Context<Self>) {
        if matches!(self.rows.get(row), Some(WorktreeRow::Worktree { .. })) {
            self.selected = Some(row);
            self.scroll
                .scroll_to_item(row, gpui::ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let mut row = self.selected.map_or(0, |row| row as isize);
        loop {
            row += delta;
            if row < 0 || row as usize >= self.rows.len() {
                return;
            }
            if matches!(self.rows[row as usize], WorktreeRow::Worktree { .. }) {
                self.select(row as usize, cx);
                return;
            }
        }
    }

    /// Opens the working tree of row `row` in a window of its own, unless this window shows
    /// it.
    pub fn open(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(WorktreeRow::Worktree { repo, worktree }) = self.rows.get(row) else {
            return;
        };
        if worktree.prunable || self.is_current(*repo, &worktree.path, cx) {
            return;
        }
        let path = worktree.path.clone();
        cx.emit(WorktreesEvent::Command(
            WorktreeCommand::Open { path }.into(),
        ));
    }

    /// The repository rows stand for: the one of the selected row, or the first.
    fn chosen_repo(&self) -> usize {
        match self.selected.and_then(|row| self.rows.get(row)) {
            Some(WorktreeRow::Worktree { repo, .. } | WorktreeRow::Repo(repo)) => *repo,
            None => 0,
        }
    }

    /// Opens the menu of the working tree in row `row`.
    pub fn open_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(WorktreeRow::Worktree { repo, worktree }) = self.rows.get(row).cloned() else {
            return;
        };
        self.select(row, cx);
        let current = self.is_current(repo, &worktree.path, cx);
        let view = cx.entity().downgrade();
        let path = worktree.path.clone();
        let menu = Menu::build(window, cx, |menu| {
            let emit = |command: WorktreeCommand| {
                let view = view.clone();
                move |_: &mut Window, cx: &mut App| {
                    let command = command.clone();
                    view.update(cx, |_, cx| cx.emit(WorktreesEvent::Command(command.into())))
                        .ok();
                }
            };
            let (reveal, copied) = (path.clone(), path.display().to_string());
            let lock = if worktree.locked.is_some() {
                (
                    t().unlock_worktree,
                    WorktreeCommand::Unlock {
                        repo,
                        path: path.clone(),
                    },
                )
            } else {
                (
                    t().lock_worktree,
                    WorktreeCommand::Lock {
                        repo,
                        path: path.clone(),
                    },
                )
            };
            menu.entry_with(
                t().open_in_new_window,
                Some(IconName::AppWindow),
                None,
                current || worktree.prunable,
                emit(WorktreeCommand::Open { path: path.clone() }),
            )
            .entry_with(
                t().reveal_in_finder,
                None,
                None,
                worktree.prunable,
                move |_, cx| cx.reveal_path(&reveal),
            )
            .entry_with(
                t().copy_path,
                Some(IconName::Copy),
                None,
                false,
                move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())),
            )
            .separator()
            .entry_with(lock.0, None, None, worktree.main, emit(lock.1))
            .entry_with(
                t().remove_worktree,
                Some(IconName::Trash2),
                None,
                worktree.main || current || worktree.locked.is_some(),
                emit(WorktreeCommand::Remove {
                    repo,
                    path: path.clone(),
                    force: false,
                    confirmed: false,
                }),
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut WorktreesView| &mut this.popup,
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

    fn render_row(&self, row: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (repo, worktree) = match &self.rows[row] {
            WorktreeRow::Repo(repo) => {
                let name = self.project.read(cx).repos()[*repo].repo.name().to_owned();
                return div()
                    .h(ROW_HEIGHT)
                    .flex()
                    .items_end()
                    .pb(px(6.))
                    .px(px(16.))
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(name)
                    .into_any_element();
            }
            WorktreeRow::Worktree { repo, worktree } => (*repo, worktree),
        };
        let selected = self.selected == Some(row);
        let current = self.is_current(repo, &worktree.path, cx);
        let checkout: SharedString = match &worktree.head {
            Some(Head::Branch { name, .. } | Head::Unborn { name }) => name.clone().into(),
            Some(Head::Detached { target }) => short_hash(target, 8).into(),
            None => t().folder_gone.into(),
        };
        let badge = |text: &'static str, color: Hsla| {
            div()
                .flex_none()
                .px(px(5.))
                .rounded(px(4.))
                .text_size(px(11.))
                .text_color(color)
                .bg(color.opacity(0.14))
                .child(text)
        };
        let mut badges = Vec::new();
        if current {
            badges.push(badge(t().current_worktree, theme.accent_text));
        }
        if worktree.main {
            badges.push(badge(t().main_worktree, theme.text_secondary));
        }
        if worktree.locked.is_some() {
            badges.push(badge(t().locked_worktree, theme.warning_text));
        }
        if worktree.prunable {
            badges.push(badge(t().prunable_worktree, theme.danger_text));
        }
        div()
            .h(ROW_HEIGHT)
            .w_full()
            .px(px(6.))
            .child(
                div()
                    .id(("worktree-row", row))
                    .debug_selector(move || format!("worktree-row-{row}"))
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .rounded(theme.radius)
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .when(worktree.prunable, |this| this.opacity(0.6))
                    .child(
                        Icon::new(IconName::FolderTree)
                            .size(px(16.))
                            .text_color(theme.text_secondary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(folder_name(&worktree.path)),
                                    )
                                    .children(badges),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme.text_muted)
                                    .child(home_relative(&worktree.path)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.))
                            .max_w(px(260.))
                            .text_color(theme.text_secondary)
                            .when(worktree.head.is_some(), |this| {
                                this.child(Icon::new(IconName::GitBranch).size(px(13.)))
                            })
                            .child(div().truncate().child(checkout)),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(row, cx);
                        if event.click_count() == 2 {
                            this.open(row, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.open_menu(row, event.position, window, cx)
                        }),
                    ),
            )
            .into_any_element()
    }
}

/// `path` with `~` for the home folder.
fn home_relative(path: &Path) -> String {
    let home: Option<PathBuf> =
        directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    match home
        .as_deref()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(inside) => format!("~/{}", inside.display()),
        None => path.display().to_string(),
    }
}

impl Render for WorktreesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let prunable = self
            .rows
            .iter()
            .any(|row| matches!(row, WorktreeRow::Worktree { worktree, .. } if worktree.prunable));
        let repo = self.chosen_repo();
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(38.))
            .px(px(8.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("worktree-new")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label(t().new_worktree_action)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(WorktreesEvent::Command(
                            WorktreeCommand::New { repo, branch: None }.into(),
                        ))
                    })),
            )
            .when(prunable, |this| {
                this.child(
                    Button::new("worktree-prune")
                        .ghost()
                        .small()
                        .icon(IconName::BrushCleaning)
                        .label(t().prune_worktrees)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(WorktreesEvent::Command(
                                WorktreeCommand::Prune { repo }.into(),
                            ))
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("worktree-refresh")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .tooltip(t().refresh)
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            );
        let mut context = KeyContext::default();
        context.add("List");
        let body: AnyElement = match &self.state {
            State::Loading => status(t().loading, &theme).into_any_element(),
            State::Failed(error) => status(error.clone(), &theme).into_any_element(),
            State::Ready => {
                let scroll_handle = self.scroll.0.borrow().base_handle.clone();
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .key_context(context)
                    .track_focus(&self.focus_handle)
                    .on_action(
                        cx.listener(|this, _: &ui::SelectNext, _, cx| this.move_selection(1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                        this.move_selection(-1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| {
                        if let Some(row) = this.selected {
                            this.open(row, cx)
                        }
                    }))
                    .child(
                        uniform_list(
                            "worktree-rows",
                            self.rows.len(),
                            cx.processor(Self::render_rows),
                        )
                        .track_scroll(&self.scroll)
                        .size_full()
                        .py(px(4.)),
                    )
                    .child(ui::vertical_scrollbar(
                        "worktree-scrollbar",
                        &scroll_handle,
                        window,
                        cx,
                    ))
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(toolbar)
            .child(body)
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}

fn status(text: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.text_muted)
        .child(text.into())
}
