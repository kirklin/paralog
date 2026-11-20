use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, IntoElement, KeyContext, Pixels, Render, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window, anchored, deferred, div, prelude::*, px, uniform_list,
};
use rustc_hash::FxHashMap;
use ui::{ActiveTheme, Icon, IconName, InputField, Menu, TextInput, TextInputEvent, Theme};

use vcs::refs::Operation;

use super::menu::{CommandHandler, RefMenu, is_protected_remote, ref_menu};
use super::{BranchCommand, Mode, RefTarget};
use crate::commands::Command;
use crate::history::HistoryCommand;
use crate::history::operations::operation_name;
use crate::i18n::{fill, t};
use crate::log::model::RefKind;
use crate::project::Project;
use crate::protected::ProtectedBranches;
use crate::remote::RemoteCommand;
use crate::remote::incoming::{self, arrow_count, incoming_tooltip};

const ROW_HEIGHT: Pixels = px(26.);
const MAX_LIST_HEIGHT: Pixels = px(440.);
const RECENT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Recent,
    Local,
    Remote,
    Tag,
}

/// A branch or tag the popup lists.
#[derive(Clone, Debug)]
pub struct PopupEntry {
    pub section: Section,
    pub target: RefTarget,
    pub current: bool,
    pub favorite: bool,
    pub ahead: u32,
    pub behind: u32,
    pub has_upstream: bool,
    /// A remote branch the project protects.
    pub protected: bool,
    /// The branch it tracks has commits at the remote that aren't fetched yet.
    pub not_fetched: bool,
    /// When its repositories last fetched, for a branch with an upstream.
    pub last_fetch: Option<i64>,
}

/// An operation that stopped halfway in one of the repositories.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped {
    pub repo: usize,
    pub operation: Operation,
    /// The repository's name, when the project has more than one.
    pub repo_name: Option<String>,
    /// Files are still in conflict.
    pub conflicts: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupAction {
    /// Lists the conflicts of the stopped operation at this index.
    Resolve(usize),
    /// Goes on with the stopped operation at this index.
    Continue(usize),
    Skip(usize),
    Abort(usize),
    NewBranch,
    CheckoutRevision,
    NewTag,
    Fetch,
    Pull,
    ManageRemotes,
}

impl PopupAction {
    const ALWAYS: [PopupAction; 6] = [
        PopupAction::NewBranch,
        PopupAction::CheckoutRevision,
        PopupAction::NewTag,
        PopupAction::Fetch,
        PopupAction::Pull,
        PopupAction::ManageRemotes,
    ];

    fn icon(self) -> IconName {
        match self {
            PopupAction::Resolve(_) => IconName::GitMerge,
            PopupAction::Continue(_) => IconName::Play,
            PopupAction::Skip(_) => IconName::SkipForward,
            PopupAction::Abort(_) => IconName::CircleX,
            PopupAction::NewBranch => IconName::Plus,
            PopupAction::CheckoutRevision => IconName::GitCommitHorizontal,
            PopupAction::NewTag => IconName::Tag,
            PopupAction::Fetch => IconName::RefreshCw,
            PopupAction::Pull => IconName::ArrowDownToLine,
            PopupAction::ManageRemotes => IconName::Cloud,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupRow {
    Action(PopupAction),
    Header(Section),
    Entry(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchPopupEvent {
    Command(Command),
}

/// Every branch and tag of the project, for the popup; `protected` are the branches it
/// protects.
pub fn collect_entries(
    project: &Project,
    tracking: &FxHashMap<(usize, String), (u32, u32)>,
    protected: &ProtectedBranches,
) -> Vec<PopupEntry> {
    let mut entries: Vec<PopupEntry> = Vec::new();
    let mut add = |section: Section,
                   kind: RefKind,
                   name: &str,
                   repo: usize,
                   current: bool,
                   counts: (u32, u32),
                   has_upstream: bool| {
        match entries.iter_mut().find(|entry| {
            entry.section == section && entry.target.kind == kind && entry.target.name == name
        }) {
            Some(entry) => {
                entry.target.repos.push(repo);
                entry.current |= current;
                entry.ahead += counts.0;
                entry.behind += counts.1;
                entry.has_upstream |= has_upstream;
            }
            None => {
                let target = RefTarget::new(kind, name, vec![repo]);
                entries.push(PopupEntry {
                    section,
                    current,
                    favorite: project.is_favorite(kind, name),
                    ahead: counts.0,
                    behind: counts.1,
                    has_upstream,
                    protected: is_protected_remote(&target, protected),
                    not_fetched: false,
                    last_fetch: None,
                    target,
                })
            }
        }
    };
    for (repo, state) in project.repos().iter().enumerate() {
        let refs = &state.refs;
        let current = refs.head.branch();
        let counts = |name: &str| {
            tracking
                .get(&(repo, name.to_owned()))
                .copied()
                .unwrap_or((0, 0))
        };
        let recent = vcs::refs::recent_branches(&state.repo.gix(), RECENT + 1).unwrap_or_default();
        for name in recent
            .iter()
            .filter(|name| Some(name.as_str()) != current)
            .take(RECENT)
        {
            let upstream = refs
                .branch(name)
                .is_some_and(|branch| branch.upstream.is_some());
            add(
                Section::Recent,
                RefKind::Local,
                name,
                repo,
                false,
                counts(name),
                upstream,
            );
        }
        for branch in &refs.branches {
            add(
                Section::Local,
                RefKind::Local,
                &branch.name,
                repo,
                current == Some(branch.name.as_str()),
                counts(&branch.name),
                branch.upstream.is_some(),
            );
        }
        for branch in &refs.remote_branches {
            add(
                Section::Remote,
                RefKind::Remote,
                &branch.short(),
                repo,
                false,
                (0, 0),
                false,
            );
        }
        for tag in &refs.tags {
            add(
                Section::Tag,
                RefKind::Tag,
                &tag.name,
                repo,
                false,
                (0, 0),
                false,
            );
        }
    }
    for entry in entries
        .iter_mut()
        .filter(|entry| entry.target.kind == RefKind::Local && entry.has_upstream)
    {
        let repos = &entry.target.repos;
        entry.not_fetched = repos
            .iter()
            .any(|&repo| project.not_fetched(repo, &entry.target.name));
        entry.last_fetch = repos
            .iter()
            .filter_map(|&repo| incoming::last_fetch(&project.repos()[repo].repo))
            .max();
    }
    // Recent branches keep the order they were used in; the rest put the current branch and
    // the favorites first.
    entries.sort_by(|a, b| {
        let key = |entry: &PopupEntry| {
            if entry.section == Section::Recent {
                (entry.section, false, false, String::new())
            } else {
                (
                    entry.section,
                    !entry.current,
                    !entry.favorite,
                    entry.target.name.clone(),
                )
            }
        };
        key(a).cmp(&key(b))
    });
    entries
}

/// A searchable list of the project's branches and tags with the actions that make new
/// ones. Picking a branch opens what can be done with it.
pub struct BranchPopup {
    entries: Vec<PopupEntry>,
    /// The branch `HEAD` is on in the first repository.
    current: Option<String>,
    repos: Vec<usize>,
    stopped: Vec<Stopped>,
    search: Entity<TextInput>,
    rows: Vec<PopupRow>,
    highlighted: Option<usize>,
    scroll: UniformListScrollHandle,
    submenu: Option<(usize, Entity<Menu>, Subscription)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for BranchPopup {}
impl EventEmitter<BranchPopupEvent> for BranchPopup {}

impl Focusable for BranchPopup {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl BranchPopup {
    /// A popup listing `entries`; `current` is the branch `HEAD` is on in the first of the
    /// project's `repos` repositories, and `stopped` the operations to go on with first.
    pub fn new(
        entries: Vec<PopupEntry>,
        current: Option<String>,
        repos: usize,
        stopped: Vec<Stopped>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().branch_popup_search));
        let subscriptions = vec![cx.subscribe_in(
            &search,
            window,
            |this, _, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Changed => this.rebuild(cx),
                TextInputEvent::Submitted => {
                    if let Some(row) = this.highlighted {
                        this.activate(row, window, cx);
                    }
                }
                _ => {}
            },
        )];
        let mut popup = Self {
            entries,
            current,
            repos: (0..repos).collect(),
            stopped,
            search,
            rows: Vec::new(),
            highlighted: None,
            scroll: UniformListScrollHandle::new(),
            submenu: None,
            _subscriptions: subscriptions,
        };
        popup.rebuild(cx);
        popup
    }

    pub fn search(&self) -> &Entity<TextInput> {
        &self.search
    }

    /// The branch or tag of `kind` named `name`, as the popup lists it.
    pub fn entry(&self, kind: RefKind, name: &str) -> Option<&PopupEntry> {
        self.entries
            .iter()
            .find(|entry| entry.target.kind == kind && entry.target.name == name)
    }

    /// The text of every row, top to bottom.
    pub fn row_labels(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| match *row {
                PopupRow::Action(action) => self.action_label(action),
                PopupRow::Header(section) => section_label(section).to_owned(),
                PopupRow::Entry(index) => self.entries[index].target.name.clone(),
            })
            .collect()
    }

    fn action_label(&self, action: PopupAction) -> String {
        let named = |index: usize, pattern: &str| {
            let stopped = &self.stopped[index];
            let label = fill(
                pattern,
                &[("operation", &operation_name(stopped.operation))],
            );
            match &stopped.repo_name {
                Some(name) => format!("{label}（{name}）"),
                None => label,
            }
        };
        match action {
            PopupAction::Resolve(index) => named(index, &format!("{}...", t().resolve_conflicts)),
            PopupAction::Continue(index) => named(index, t().continue_named),
            PopupAction::Skip(index) => named(index, t().skip_commit),
            PopupAction::Abort(index) => named(index, t().abort_named),
            PopupAction::NewBranch => t().new_branch_action.to_owned(),
            PopupAction::CheckoutRevision => t().checkout_revision_action.to_owned(),
            PopupAction::NewTag => t().new_tag_action.to_owned(),
            PopupAction::Fetch => t().fetch_action.to_owned(),
            PopupAction::Pull => t().pull_action.to_owned(),
            PopupAction::ManageRemotes => t().manage_remotes_action.to_owned(),
        }
    }

    /// The actions on top of the list: going on with stopped operations, then the rest.
    fn actions(&self) -> Vec<PopupAction> {
        let mut actions = Vec::new();
        for (index, stopped) in self.stopped.iter().enumerate() {
            if stopped.conflicts {
                actions.push(PopupAction::Resolve(index));
            }
            if stopped.operation != Operation::Merge {
                actions.push(PopupAction::Continue(index));
            }
            if matches!(
                stopped.operation,
                Operation::Rebase | Operation::CherryPick | Operation::Revert
            ) {
                actions.push(PopupAction::Skip(index));
            }
            actions.push(PopupAction::Abort(index));
        }
        actions.extend(PopupAction::ALWAYS);
        actions
    }

    pub fn highlighted_label(&self) -> Option<String> {
        let labels = self.row_labels();
        self.highlighted.map(|row| labels[row].clone())
    }

    pub fn has_submenu(&self) -> bool {
        self.submenu.is_some()
    }

    /// The menu of commands open next to a branch or tag.
    pub fn submenu(&self) -> Option<&Entity<Menu>> {
        self.submenu.as_ref().map(|(_, menu, _)| menu)
    }

    /// Picks the row labeled `label`, as clicking it would.
    pub fn pick(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self
            .row_labels()
            .iter()
            .rposition(|candidate| candidate == label)
        {
            self.activate(row, window, cx);
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let mut rows = Vec::new();
        for action in self.actions() {
            if query.is_empty() || self.action_label(action).to_lowercase().contains(&query) {
                rows.push(PopupRow::Action(action));
            }
        }
        let mut section = None;
        for (index, entry) in self.entries.iter().enumerate() {
            if !query.is_empty() && !entry.target.name.to_lowercase().contains(&query) {
                continue;
            }
            if section != Some(entry.section) {
                rows.push(PopupRow::Header(entry.section));
                section = Some(entry.section);
            }
            rows.push(PopupRow::Entry(index));
        }
        self.rows = rows;
        self.submenu = None;
        self.highlighted = if query.is_empty() {
            self.rows
                .iter()
                .position(|row| !matches!(row, PopupRow::Header(_)))
        } else {
            self.rows
                .iter()
                .position(|row| matches!(row, PopupRow::Entry(_)))
                .or_else(|| {
                    self.rows
                        .iter()
                        .position(|row| !matches!(row, PopupRow::Header(_)))
                })
        };
        if let Some(row) = self.highlighted {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn move_highlight(&mut self, direction: isize, cx: &mut Context<Self>) {
        let count = self.rows.len() as isize;
        if count == 0 {
            return;
        }
        let mut row = self
            .highlighted
            .map_or(if direction > 0 { -1 } else { count }, |row| row as isize);
        for _ in 0..count {
            row = (row + direction).rem_euclid(count);
            if !matches!(self.rows[row as usize], PopupRow::Header(_)) {
                self.highlighted = Some(row as usize);
                self.submenu = None;
                self.scroll
                    .scroll_to_item(row as usize, ScrollStrategy::Nearest);
                cx.notify();
                return;
            }
        }
    }

    fn emit(&mut self, command: impl Into<Command>, cx: &mut Context<Self>) {
        cx.emit(BranchPopupEvent::Command(command.into()));
    }

    fn activate(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.rows.get(row).copied() else {
            return;
        };
        self.highlighted = Some(row);
        match kind {
            PopupRow::Action(PopupAction::Resolve(index)) => {
                let repo = self.stopped[index].repo;
                self.emit(HistoryCommand::ResolveConflicts { repo }, cx)
            }
            PopupRow::Action(PopupAction::Continue(index)) => {
                let repo = self.stopped[index].repo;
                self.emit(HistoryCommand::Continue { repo }, cx)
            }
            PopupRow::Action(PopupAction::Skip(index)) => {
                let repo = self.stopped[index].repo;
                self.emit(HistoryCommand::Skip { repo }, cx)
            }
            PopupRow::Action(PopupAction::Abort(index)) => {
                let repo = self.stopped[index].repo;
                self.emit(HistoryCommand::Abort { repo }, cx)
            }
            PopupRow::Action(PopupAction::NewBranch) => self.emit(
                BranchCommand::NewBranch {
                    repos: self.repos.clone(),
                    start: None,
                },
                cx,
            ),
            PopupRow::Action(PopupAction::CheckoutRevision) => self.emit(
                BranchCommand::CheckoutRevision {
                    repos: self.repos.clone(),
                    revision: None,
                    mode: Mode::Plain,
                },
                cx,
            ),
            PopupRow::Action(PopupAction::NewTag) => self.emit(
                BranchCommand::NewTag {
                    repos: self.repos.clone(),
                    target: None,
                },
                cx,
            ),
            PopupRow::Action(PopupAction::Fetch) => self.emit(
                RemoteCommand::Fetch {
                    repos: self.repos.clone(),
                },
                cx,
            ),
            PopupRow::Action(PopupAction::Pull) => self.emit(
                RemoteCommand::Pull {
                    repos: self.repos.clone(),
                },
                cx,
            ),
            PopupRow::Action(PopupAction::ManageRemotes) => self.emit(
                RemoteCommand::ManageRemotes {
                    repo: self.repos.first().copied(),
                    adding: false,
                },
                cx,
            ),
            PopupRow::Entry(index) => self.open_submenu(row, index, window, cx),
            PopupRow::Header(_) => {}
        }
    }

    fn open_submenu(
        &mut self,
        row: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let popup = cx.entity().downgrade();
        let emit: CommandHandler = Rc::new(move |command, _, cx| {
            popup.update(cx, |this, cx| this.emit(command, cx)).ok();
        });
        let entry = &self.entries[index];
        let info = RefMenu {
            target: &entry.target,
            current: self.current.as_deref(),
            has_upstream: entry.has_upstream,
            favorite: entry.favorite,
            protected: entry.protected,
        };
        let menu = Menu::build(window, cx, |menu| ref_menu(menu, info, emit));
        menu.update(cx, |menu, cx| menu.highlight_first(cx));
        window.focus(&menu.focus_handle(cx), cx);
        let subscription =
            cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
                this.submenu = None;
                window.focus(&this.search.focus_handle(cx), cx);
                cx.notify();
            });
        self.submenu = Some((row, menu, subscription));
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
        let highlighted = self.highlighted == Some(row);
        let base = div()
            .id(("branch-popup-row", row))
            .debug_selector(move || format!("branch-popup-row-{row}"))
            .relative()
            .size_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(5.));
        let content = match self.rows[row] {
            PopupRow::Header(section) => base
                .text_size(px(11.))
                .text_color(theme.text_muted)
                .items_end()
                .pb(px(3.))
                .child(section_label(section))
                .into_any_element(),
            PopupRow::Action(action) => base
                .when(highlighted, |this| this.bg(theme.hover))
                .child(
                    Icon::new(action.icon())
                        .size(px(14.))
                        .text_color(theme.text_secondary),
                )
                .child(div().flex_1().child(self.action_label(action)))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.highlighted != Some(row) && this.submenu.is_none() {
                        this.highlighted = Some(row);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.activate(row, window, cx)))
                .into_any_element(),
            PopupRow::Entry(index) => {
                let entry = &self.entries[index];
                let (icon, color) = match entry.target.kind {
                    RefKind::Tag => (IconName::Tag, theme.text_muted),
                    RefKind::Remote => (IconName::Cloud, theme.text_muted),
                    _ if entry.current => (IconName::GitBranch, theme.brand),
                    _ if entry.favorite => (IconName::Star, theme.brand),
                    _ => (IconName::GitBranch, theme.text_muted),
                };
                let open = self
                    .submenu
                    .as_ref()
                    .is_some_and(|(open, _, _)| *open == row);
                base.when(highlighted || open, |this| this.bg(theme.hover))
                    .child(Icon::new(icon).size(px(14.)).text_color(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(entry.current, |this| this.font_weight(FontWeight::MEDIUM))
                            .child(entry.target.name.clone()),
                    )
                    .when(entry.current, |this| {
                        this.child(
                            div()
                                .px(px(5.))
                                .rounded(px(4.))
                                .bg(theme.accent_soft)
                                .text_size(px(11.))
                                .text_color(theme.accent_text)
                                .child(t().current_branch_badge),
                        )
                    })
                    .when(entry.ahead > 0, |this| {
                        this.child(
                            div()
                                .id(("popup-outgoing", index))
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(theme.git_added)
                                .child(Icon::new(IconName::ArrowUp).size(px(11.)))
                                .child(arrow_count(entry.ahead))
                                .tooltip(ui::Tooltip::text(fill(
                                    t().ahead_tooltip,
                                    &[("count", &entry.ahead)],
                                ))),
                        )
                    })
                    .when(entry.behind > 0 || entry.not_fetched, |this| {
                        this.child(
                            div()
                                .id(("popup-incoming", index))
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .text_color(theme.accent_text)
                                .child(Icon::new(IconName::ArrowDown).size(px(11.)))
                                .when(entry.behind > 0, |this| {
                                    this.child(arrow_count(entry.behind))
                                })
                                .tooltip(ui::Tooltip::text(incoming_tooltip(
                                    entry.behind,
                                    entry.not_fetched,
                                    entry.last_fetch,
                                ))),
                        )
                    })
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(px(13.))
                            .text_color(theme.text_muted),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.highlighted != Some(row) && this.submenu.is_none() {
                            this.highlighted = Some(row);
                            cx.notify();
                        }
                    }))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.activate(row, window, cx)),
                    )
                    .into_any_element()
            }
        };
        // The commands of a picked branch open beside its row, from its right edge.
        let submenu = self
            .submenu
            .as_ref()
            .filter(|(open, _, _)| *open == row)
            .map(|(_, menu, _)| {
                div().absolute().top(px(-5.)).right(px(-6.)).child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.))
                            .child(menu.clone()),
                    )
                    .with_priority(2),
                )
            });
        div()
            .relative()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(4.))
            .child(content)
            .children(submenu)
            .into_any_element()
    }
}

fn section_label(section: Section) -> &'static str {
    match section {
        Section::Recent => t().recent_group,
        Section::Local => t().local,
        Section::Remote => t().remote,
        Section::Tag => t().tags,
    }
}

impl Render for BranchPopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Picker");
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar =
            ui::vertical_scrollbar("branch-popup-scrollbar", &scroll_handle, window, cx);
        let list_height = (ROW_HEIGHT * self.rows.len() as f32 + px(8.)).min(MAX_LIST_HEIGHT);
        let empty = !self
            .rows
            .iter()
            .any(|row| matches!(row, PopupRow::Entry(_) | PopupRow::Action(_)));
        ui::popover_panel(cx)
            .key_context(context)
            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| this.move_highlight(1, cx)))
            .on_action(
                cx.listener(|this, _: &ui::SelectPrevious, _, cx| this.move_highlight(-1, cx)),
            )
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.submenu.is_none() {
                    cx.emit(DismissEvent);
                }
            }))
            .w(px(380.))
            .py(px(6.))
            .child(
                div()
                    .px(px(8.))
                    .pb(px(6.))
                    .child(InputField::new(&self.search).icon(IconName::Search)),
            )
            .child(div().h(px(1.)).bg(theme.border))
            .child(if empty {
                div()
                    .h(px(64.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.text_muted)
                    .child(t().no_search_results)
                    .into_any_element()
            } else {
                div()
                    .relative()
                    .h(list_height)
                    .pt(px(4.))
                    .child(
                        uniform_list(
                            "branch-popup-rows",
                            self.rows.len(),
                            cx.processor(Self::render_rows),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .child(scrollbar)
                    .into_any_element()
            })
    }
}
