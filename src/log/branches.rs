use std::sync::Arc;

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyContext, MouseButton, MouseDownEvent, Render, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use rustc_hash::FxHashSet;
use smallvec::SmallVec;
use ui::{ActiveTheme, Icon, IconName, InputField, Menu, Popup, TextInput, TextInputEvent, Theme};
use vcs::ObjectId;

use super::model::{LogData, RefKind};
use crate::branches::RefTarget;
use crate::branches::menu::{CommandHandler, RefMenu, ref_menu};
use crate::commands::Command;
use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};
use crate::remote::incoming::{self, arrow_count, incoming_tooltip};

const ROW_HEIGHT: gpui::Pixels = px(24.);
const INDENT: gpui::Pixels = px(12.);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BranchTarget {
    pub repo: usize,
    pub id: ObjectId,
}

/// A branch or tag, merged across the repositories that have one by the same name.
#[derive(Clone, Debug)]
pub struct BranchItem {
    pub kind: RefKind,
    pub name: String,
    pub targets: SmallVec<[BranchTarget; 1]>,
    pub repos: SmallVec<[SharedString; 1]>,
    pub current: bool,
    pub favorite: bool,
    pub has_upstream: bool,
    pub ahead: u32,
    pub behind: u32,
    /// The branch it tracks has commits at the remote that aren't fetched yet.
    pub not_fetched: bool,
    /// When its repositories last fetched, for a branch with an upstream.
    pub last_fetch: Option<i64>,
}

impl BranchItem {
    /// The branch or tag as branch commands name it.
    pub fn ref_target(&self) -> RefTarget {
        RefTarget::new(
            self.kind,
            self.name.clone(),
            self.targets.iter().map(|target| target.repo).collect(),
        )
    }
}

/// Every branch and tag in `data`, the history of `project`, sorted by kind and name.
pub fn collect_items(data: &LogData, project: &Project) -> Vec<BranchItem> {
    let favorites = project.favorites();
    let mut items: Vec<BranchItem> = Vec::new();
    let mut add = |kind: RefKind,
                   name: &str,
                   repo: usize,
                   id: ObjectId,
                   current: bool,
                   has_upstream: bool,
                   tracking: (u32, u32)| {
        let repo_name = data.repos[repo].name.clone();
        match items
            .iter_mut()
            .find(|item| item.kind == kind && item.name == name)
        {
            Some(item) => {
                item.targets.push(BranchTarget { repo, id });
                item.repos.push(repo_name);
                item.current |= current;
                item.has_upstream |= has_upstream;
                item.ahead += tracking.0;
                item.behind += tracking.1;
            }
            None => items.push(BranchItem {
                kind,
                name: name.to_owned(),
                targets: SmallVec::from_elem(BranchTarget { repo, id }, 1),
                repos: SmallVec::from_elem(repo_name, 1),
                current,
                favorite: favorites.contains(&(kind, name.to_owned())),
                has_upstream,
                ahead: tracking.0,
                behind: tracking.1,
                not_fetched: false,
                last_fetch: None,
            }),
        }
    };
    for (repo, history) in data.repos.iter().enumerate() {
        let refs = &history.refs;
        let current = refs.head.branch();
        for branch in &refs.branches {
            let tracking = data
                .tracking
                .get(&(repo, branch.name.clone()))
                .copied()
                .unwrap_or((0, 0));
            add(
                RefKind::Local,
                &branch.name,
                repo,
                branch.target,
                current == Some(branch.name.as_str()),
                branch.upstream.is_some(),
                tracking,
            );
        }
        for branch in &refs.remote_branches {
            add(
                RefKind::Remote,
                &branch.short(),
                repo,
                branch.target,
                false,
                false,
                (0, 0),
            );
        }
        for tag in &refs.tags {
            add(
                RefKind::Tag,
                &tag.name,
                repo,
                tag.target,
                false,
                false,
                (0, 0),
            );
        }
    }
    for item in items
        .iter_mut()
        .filter(|item| item.kind == RefKind::Local && item.has_upstream)
    {
        item.not_fetched = item.targets.iter().any(|target| {
            incoming::not_fetched(
                project.remote_tips(),
                target.repo,
                &data.repos[target.repo].refs,
                &item.name,
            )
        });
        item.last_fetch = item
            .targets
            .iter()
            .filter_map(|target| incoming::last_fetch(&project.repos()[target.repo].repo))
            .max();
    }
    items.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Head,
    Group(RefKind),
    Folder(String),
    Item(usize),
}

#[derive(Clone, Debug)]
struct Row {
    node: Node,
    key: String,
    depth: u16,
    label: SharedString,
    expandable: bool,
    expanded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BranchesEvent {
    /// Show these commits in the log.
    Navigate(Vec<BranchTarget>),
    /// The user picked a command from the menu of a branch or tag.
    Command(Command),
}

/// The tree of branches and tags beside the log.
pub struct BranchesPanel {
    project: Entity<Project>,
    data: Option<Arc<LogData>>,
    popup: Option<Popup>,
    search: Entity<TextInput>,
    items: Vec<BranchItem>,
    head: Vec<BranchTarget>,
    multi_repo: bool,
    rows: Vec<Row>,
    collapsed: FxHashSet<String>,
    selected: Option<String>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<BranchesEvent> for BranchesPanel {}

impl Focusable for BranchesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn group_key(kind: RefKind) -> String {
    format!("group:{kind:?}")
}

impl BranchesPanel {
    pub fn new(project: Entity<Project>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().branches_placeholder));
        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &TextInputEvent, cx| {
                if *event == TextInputEvent::Changed {
                    this.rebuild_rows(cx);
                }
            }),
            cx.subscribe(&project, |this, _, event: &ProjectEvent, cx| {
                if matches!(
                    event,
                    ProjectEvent::FavoritesChanged | ProjectEvent::RemotesChecked
                ) && let Some(data) = this.data.clone()
                {
                    this.set_data(&data, cx);
                }
            }),
        ];
        let mut collapsed = FxHashSet::default();
        collapsed.insert(group_key(RefKind::Tag));
        Self {
            project,
            data: None,
            popup: None,
            search,
            items: Vec::new(),
            head: Vec::new(),
            multi_repo: false,
            rows: Vec::new(),
            collapsed,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    pub fn set_data(&mut self, data: &Arc<LogData>, cx: &mut Context<Self>) {
        self.data = Some(data.clone());
        self.items = collect_items(data, self.project.read(cx));
        self.multi_repo = data.repos.len() > 1;
        self.head = data
            .repos
            .iter()
            .enumerate()
            .filter_map(|(repo, history)| {
                history
                    .refs
                    .head
                    .target()
                    .map(|id| BranchTarget { repo, id })
            })
            .collect();
        self.rebuild_rows(cx);
    }

    pub fn items(&self) -> &[BranchItem] {
        &self.items
    }

    pub fn search(&self) -> &Entity<TextInput> {
        &self.search
    }

    /// The text of every visible row, top to bottom.
    pub fn row_labels(&self) -> Vec<SharedString> {
        self.rows.iter().map(|row| row.label.clone()).collect()
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text().trim().to_lowercase()
    }

    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let searching = !query.is_empty();
        let mut rows = Vec::new();
        if !searching && !self.head.is_empty() {
            rows.push(Row {
                node: Node::Head,
                key: "head".into(),
                depth: 0,
                label: t().head_current.into(),
                expandable: false,
                expanded: false,
            });
        }
        for kind in [RefKind::Local, RefKind::Remote, RefKind::Tag] {
            let matching: Vec<usize> = self
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    item.kind == kind && (!searching || item.name.to_lowercase().contains(&query))
                })
                .map(|(index, _)| index)
                .collect();
            if matching.is_empty() {
                continue;
            }
            let key = group_key(kind);
            let expanded = searching || !self.collapsed.contains(&key);
            rows.push(Row {
                node: Node::Group(kind),
                key: key.clone(),
                depth: 0,
                label: match kind {
                    RefKind::Local => t().local,
                    RefKind::Remote => t().remote,
                    _ => t().tags,
                }
                .into(),
                expandable: true,
                expanded,
            });
            if !expanded {
                continue;
            }
            if !searching {
                for &index in &matching {
                    if self.items[index].favorite {
                        rows.push(Row {
                            node: Node::Item(index),
                            key: format!("favorite:{kind:?}:{}", self.items[index].name),
                            depth: 1,
                            label: self.items[index].name.clone().into(),
                            expandable: false,
                            expanded: false,
                        });
                    }
                }
            }
            let mut open_folders: Vec<String> = Vec::new();
            let mut hidden_below: Option<usize> = None;
            for &index in &matching {
                let item = &self.items[index];
                if !searching && item.favorite {
                    continue;
                }
                let segments: Vec<&str> = item.name.split('/').collect();
                let folders = &segments[..segments.len() - 1];
                let common = open_folders
                    .iter()
                    .zip(folders.iter())
                    .take_while(|(open, folder)| open.rsplit('/').next() == Some(**folder))
                    .count();
                open_folders.truncate(common);
                if hidden_below.is_some_and(|depth| depth > common) {
                    hidden_below = None;
                }
                for (depth, folder) in folders.iter().enumerate().skip(common) {
                    let path = format!(
                        "{}/{}",
                        if depth == 0 {
                            format!("{kind:?}")
                        } else {
                            open_folders[depth - 1].clone()
                        },
                        folder
                    );
                    let key = format!("folder:{path}");
                    let expanded = searching || !self.collapsed.contains(&key);
                    if hidden_below.is_none() {
                        rows.push(Row {
                            node: Node::Folder(path.clone()),
                            key,
                            depth: depth as u16 + 1,
                            label: SharedString::from(folder.to_string()),
                            expandable: true,
                            expanded,
                        });
                        if !expanded {
                            hidden_below = Some(depth + 1);
                        }
                    }
                    open_folders.push(path);
                }
                if hidden_below.is_none() {
                    rows.push(Row {
                        node: Node::Item(index),
                        key: format!("item:{kind:?}:{}", item.name),
                        depth: folders.len() as u16 + 1,
                        label: SharedString::from(segments[segments.len() - 1].to_string()),
                        expandable: false,
                        expanded: false,
                    });
                }
            }
        }
        self.rows = rows;
        cx.notify();
    }

    fn selected_index(&self) -> Option<usize> {
        let key = self.selected.as_ref()?;
        self.rows.iter().position(|row| &row.key == key)
    }

    fn select(&mut self, index: usize, navigate: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        self.selected = Some(row.key.clone());
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        if navigate {
            let targets = match &row.node {
                Node::Head => self.head.clone(),
                Node::Item(item) => self.items[*item].targets.to_vec(),
                Node::Group(_) | Node::Folder(_) => Vec::new(),
            };
            if !targets.is_empty() {
                cx.emit(BranchesEvent::Navigate(targets));
            }
        }
        cx.notify();
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if !row.expandable {
            return;
        }
        if !self.collapsed.remove(&row.key) {
            self.collapsed.insert(row.key.clone());
        }
        self.rebuild_rows(cx);
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let index = match self.selected_index() {
            Some(index) => (index as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.select(index, true, cx);
    }

    fn set_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if let Some(index) = self.selected_index() {
            let row = &self.rows[index];
            if row.expandable && row.expanded != expanded {
                self.toggle(index, cx);
            }
        }
    }

    /// Opens the commands of the branch or tag in row `index` at `position`.
    fn open_menu(
        &mut self,
        index: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Node::Item(item)) = self.rows.get(index).map(|row| row.node.clone()) else {
            return;
        };
        window.focus(&self.focus_handle, cx);
        self.select(index, false, cx);
        let item = self.items[item].clone();
        let target: RefTarget = item.ref_target();
        let current = self.data.as_ref().and_then(|data| {
            data.repos
                .get(target.repos[0])
                .and_then(|history| history.refs.head.branch().map(str::to_owned))
        });
        let panel = cx.entity().downgrade();
        let emit: CommandHandler = Rc::new(move |command, _, cx| {
            panel
                .update(cx, |_, cx| cx.emit(BranchesEvent::Command(command)))
                .ok();
        });
        let protected = crate::branches::menu::is_protected_remote(
            &target,
            &crate::protected::ProtectedBranches::of(&crate::settings::project(
                cx,
                self.project.read(cx).root(),
            )),
        );
        let menu = Menu::build(window, cx, |menu| {
            ref_menu(
                menu,
                RefMenu {
                    target: &target,
                    current: current.as_deref(),
                    has_upstream: item.has_upstream,
                    favorite: item.favorite,
                    protected,
                },
                emit,
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut BranchesPanel| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn on_row_click(
        &mut self,
        index: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let expandable = self.rows.get(index).is_some_and(|row| row.expandable);
        if expandable && (event.click_count() >= 2 || self.selected_index() == Some(index)) {
            self.toggle(index, cx);
        }
        self.select(index, true, cx);
    }

    fn render_row(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[index];
        let selected = self.selected.as_ref() == Some(&row.key);
        let (icon, icon_color) = match &row.node {
            Node::Head => (Some(IconName::Crosshair), theme.brand),
            Node::Group(_) => (None, theme.text_muted),
            Node::Folder(_) => (Some(IconName::Folder), theme.text_muted),
            Node::Item(item) => {
                let item = &self.items[*item];
                match item.kind {
                    RefKind::Tag => (Some(IconName::Tag), theme.text_muted),
                    _ if item.current => (Some(IconName::GitBranch), theme.brand),
                    _ if item.favorite => (Some(IconName::Star), theme.brand),
                    _ => (Some(IconName::GitBranch), theme.text_muted),
                }
            }
        };
        let item = match &row.node {
            Node::Item(item) => Some(&self.items[*item]),
            _ => None,
        };
        let strong = matches!(row.node, Node::Group(_)) || item.is_some_and(|item| item.current);
        let label = match (&row.node, item) {
            (Node::Item(_), Some(item)) if row.key.starts_with("favorite:") => {
                item.name.clone().into()
            }
            _ => row.label.clone(),
        };
        let content = div()
            .id(("branch-row", index))
            .debug_selector(|| format!("branch-row-{index}"))
            .size_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .pl(px(8.) + INDENT * row.depth as f32)
            .pr(px(8.))
            .rounded(px(4.))
            .when(selected, |this| this.bg(theme.selected))
            .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
            .child(div().w(px(12.)).flex_none().when(row.expandable, |this| {
                this.child(
                    Icon::new(if row.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(12.))
                    .text_color(theme.text_muted),
                )
            }))
            .when_some(icon, |this, icon| {
                this.child(Icon::new(icon).size(px(14.)).text_color(icon_color))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .truncate()
                            .text_color(if matches!(row.node, Node::Group(_)) {
                                theme.text_secondary
                            } else {
                                theme.text
                            })
                            .when(strong, |this| this.font_weight(FontWeight::MEDIUM))
                            .child(label),
                    )
                    .when_some(item.filter(|_| self.multi_repo), |this, item| {
                        this.child(
                            div()
                                .truncate()
                                .text_color(theme.text_muted)
                                .child(format!("({})", item.repos.join(", "))),
                        )
                    }),
            )
            .when_some(item.filter(|item| item.ahead > 0), |this, item| {
                this.child(
                    div()
                        .id(("ahead", index))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(theme.git_added)
                        .child(Icon::new(IconName::ArrowUp).size(px(11.)))
                        .child(arrow_count(item.ahead))
                        .tooltip(ui::Tooltip::text(fill(
                            t().ahead_tooltip,
                            &[("count", &item.ahead)],
                        ))),
                )
            })
            .when_some(
                item.filter(|item| item.behind > 0 || item.not_fetched),
                |this, item| {
                    this.child(
                        div()
                            .id(("behind", index))
                            .debug_selector(|| format!("branch-incoming-{}", item.name))
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .text_color(theme.accent_text)
                            .child(Icon::new(IconName::ArrowDown).size(px(11.)))
                            .when(item.behind > 0, |this| this.child(arrow_count(item.behind)))
                            .tooltip(ui::Tooltip::text(incoming_tooltip(
                                item.behind,
                                item.not_fetched,
                                item.last_fetch,
                            ))),
                    )
                },
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.on_row_click(index, event, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(index, event.position, window, cx)
                }),
            );
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(4.))
            .child(content)
            .into_any_element()
    }
}

impl Render for BranchesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.rows.len();
        let mut context = KeyContext::default();
        context.add("List");
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().p(px(8.)).child(
                    InputField::new(&self.search)
                        .icon(IconName::Search)
                        .height(px(28.)),
                ),
            )
            .child(
                div()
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
                    .on_action(
                        cx.listener(|this, _: &ui::Expand, _, cx| this.set_expanded(true, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &ui::Collapse, _, cx| this.set_expanded(false, cx)),
                    )
                    .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| {
                        if let Some(index) = this.selected_index() {
                            this.select(index, true, cx);
                        }
                    }))
                    .child(
                        uniform_list(
                            "branch-rows",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|index| this.render_row(index, &theme, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full()
                        .pb(px(8.)),
                    ),
            )
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}
