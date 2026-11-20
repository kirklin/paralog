use gpui::{
    AnyElement, App, AppContext as _, Axis, ClickEvent, ClipboardItem, Context, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyContext, MouseButton,
    MouseDownEvent, Pixels, Point, Render, ScrollStrategy, SharedString, Task,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use rustc_hash::FxHashSet;
use syntax::Language;
use ui::{ActiveTheme, Icon, IconName, Menu, Popup, Theme};
use vcs::ObjectId;
use vcs::history::CommitDetails;

use crate::commands::Command;
use crate::diff::{DiffRequest, Source};
use crate::editor::CodeEditor;
use crate::file_history::FileCommand;
use crate::file_icon::icon_for;
use crate::format::short_hash;
use crate::i18n::{fill, t};
use crate::path_tree::{self, PathRow};
use crate::project::Project;

const ROW_HEIGHT: Pixels = px(24.);
const INDENT: Pixels = px(14.);
const TREE_WIDTH: Pixels = px(300.);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RevisionEvent {
    /// The user asked to compare a file of the commit; `index` is that file among `requests`.
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    /// The user picked a command for a file of the commit.
    Command(Command),
    /// Something the user asked of the view failed.
    Failed { title: SharedString, error: String },
}

enum Tree {
    Loading,
    Ready {
        commit: Box<CommitDetails>,
        /// Every file of the commit, by path.
        files: Vec<String>,
    },
    Failed(String),
}

/// What the right side shows.
pub enum Content {
    /// No file chosen yet.
    Empty,
    Loading(String),
    Text {
        path: String,
        editor: Entity<CodeEditor>,
    },
    Binary {
        path: String,
        size: usize,
    },
    /// A submodule: a commit of another repository, with no content here.
    Submodule(String),
    Failed {
        path: String,
        error: String,
    },
}

impl Content {
    pub fn path(&self) -> Option<&str> {
        match self {
            Content::Empty => None,
            Content::Loading(path) | Content::Submodule(path) => Some(path),
            Content::Text { path, .. }
            | Content::Binary { path, .. }
            | Content::Failed { path, .. } => Some(path),
        }
    }
}

/// A file of the commit as read.
enum Read {
    Text(String),
    Binary(usize),
    Submodule,
}

/// The files of a repository as a commit has them: a tree to browse beside the chosen file,
/// read-only.
pub struct RevisionView {
    project: Entity<Project>,
    repo: usize,
    commit: ObjectId,
    tree: Tree,
    /// Folders whose contents are hidden.
    collapsed: FxHashSet<String>,
    rows: Vec<PathRow>,
    selected: Option<usize>,
    content: Content,
    tree_width: Pixels,
    resize_from: Pixels,
    list: UniformListScrollHandle,
    focus_handle: FocusHandle,
    popup: Option<Popup>,
    _load: Task<()>,
    _open: Option<Task<()>>,
}

impl EventEmitter<RevisionEvent> for RevisionView {}

impl Focusable for RevisionView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RevisionView {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        commit: ObjectId,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = project.read(cx).repos()[repo].clone();
        let read = cx.background_spawn(async move {
            let gix = state.repo.gix();
            let details = vcs::history::details(&gix, commit)?;
            let files: Vec<String> = vcs::tree::paths(&gix, commit)?
                .into_iter()
                .filter(|entry| !entry.folder)
                .map(|entry| entry.path)
                .collect();
            let folders: FxHashSet<String> = files
                .iter()
                .flat_map(|path| {
                    path.match_indices('/')
                        .map(|(end, _)| path[..end].to_owned())
                })
                .collect();
            anyhow::Ok((details, files, folders))
        });
        let load = cx.spawn(async move |this, cx| {
            let read = read.await;
            this.update(cx, |this, cx| {
                match read {
                    Ok((commit, files, folders)) => {
                        this.collapsed = folders;
                        this.tree = Tree::Ready {
                            commit: Box::new(commit),
                            files,
                        };
                        this.relayout();
                    }
                    Err(error) => this.tree = Tree::Failed(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        });
        Self {
            project,
            repo,
            commit,
            tree: Tree::Loading,
            collapsed: FxHashSet::default(),
            rows: Vec::new(),
            selected: None,
            content: Content::Empty,
            tree_width: TREE_WIDTH,
            resize_from: TREE_WIDTH,
            list: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            popup: None,
            _load: load,
            _open: None,
        }
    }

    pub fn repo(&self) -> usize {
        self.repo
    }

    pub fn commit(&self) -> ObjectId {
        self.commit
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.tree, Tree::Loading) || matches!(self.content, Content::Loading(_))
    }

    /// Every file of the commit, by path.
    pub fn files(&self) -> &[String] {
        match &self.tree {
            Tree::Ready { files, .. } => files,
            Tree::Loading | Tree::Failed(_) => &[],
        }
    }

    pub fn rows(&self) -> &[PathRow] {
        &self.rows
    }

    pub fn content(&self) -> &Content {
        &self.content
    }

    /// The text of the file shown.
    pub fn shown_text(&self, cx: &App) -> Option<String> {
        match &self.content {
            Content::Text { editor, .. } => Some(editor.read(cx).text().to_owned()),
            _ => None,
        }
    }

    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref()?.view::<Menu>()
    }

    fn relayout(&mut self) {
        let Tree::Ready { files, .. } = &self.tree else {
            return;
        };
        self.rows = path_tree::build(files.iter().map(String::as_str), &self.collapsed);
        self.selected = self
            .selected
            .filter(|row| *row < self.rows.len())
            .or((!self.rows.is_empty()).then_some(0));
    }

    /// The row of the folder `path` or of the file `path`.
    pub fn row_of(&self, path: &str) -> Option<usize> {
        let files = self.files();
        self.rows.iter().position(|row| match row {
            PathRow::Folder { path: folder, .. } => folder == path,
            PathRow::File { index, .. } => files[*index] == path,
        })
    }

    fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_owned());
        }
        self.relayout();
        cx.notify();
    }

    /// Chooses row `row`: a folder opens or closes, a file shows.
    pub fn activate(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(row);
        match self.rows.get(row).cloned() {
            Some(PathRow::Folder { path, .. }) => self.toggle_folder(&path, cx),
            Some(PathRow::File { index, .. }) => {
                let path = self.files()[index].clone();
                self.show_file(path, window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    /// Moves the selection `delta` rows, showing the file it lands on.
    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let row = match self.selected {
            Some(row) => row.saturating_add_signed(delta).min(self.rows.len() - 1),
            None => 0,
        };
        self.selected = Some(row);
        self.list.scroll_to_item(row, ScrollStrategy::Nearest);
        if let Some(PathRow::File { index, .. }) = self.rows.get(row) {
            let path = self.files()[*index].clone();
            self.show_file(path, window, cx);
        }
        cx.notify();
    }

    /// Opens the selected folder, or closes it with `open` false; closing inside a closed
    /// folder or on a file goes up to the folder around it.
    fn open_folder(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(row) = self.selected else {
            return;
        };
        match self.rows.get(row).cloned() {
            Some(PathRow::Folder { path, expanded, .. }) if expanded != open => {
                self.toggle_folder(&path, cx)
            }
            Some(PathRow::Folder { depth, .. } | PathRow::File { depth, .. })
                if !open && depth > 0 =>
            {
                let parent = self.rows[..row].iter().rposition(|candidate| {
                    matches!(candidate, PathRow::Folder { depth: folder, .. } if *folder < depth)
                });
                if let Some(parent) = parent {
                    self.selected = Some(parent);
                    self.list.scroll_to_item(parent, ScrollStrategy::Nearest);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Reads file `path` of the commit and shows it.
    pub fn show_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.content.path() == Some(path.as_str())
            && !matches!(self.content, Content::Failed { .. })
        {
            return;
        }
        let state = self.project.read(cx).repos()[self.repo].clone();
        let commit = self.commit;
        let wanted = path.clone();
        let read = cx.background_spawn(async move {
            let gix = state.repo.gix();
            let Some(blob) = vcs::content::blob_in_commit(&gix, commit, &wanted)? else {
                return anyhow::Ok(Read::Submodule);
            };
            let bytes = vcs::content::blob(&gix, blob)?;
            Ok(if vcs::diff::is_binary(&bytes) {
                Read::Binary(bytes.len())
            } else {
                Read::Text(vcs::diff::decode(&bytes))
            })
        });
        self.content = Content::Loading(path.clone());
        self._open = Some(cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.content = match read {
                    Ok(Read::Text(text)) => {
                        let language = Language::for_path(&path);
                        let editor =
                            cx.new(|cx| CodeEditor::new(text, language, window, cx).read_only());
                        Content::Text { path, editor }
                    }
                    Ok(Read::Binary(size)) => Content::Binary { path, size },
                    Ok(Read::Submodule) => Content::Submodule(path),
                    Err(error) => Content::Failed {
                        path,
                        error: format!("{error:#}"),
                    },
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Opens the menu of the file at row `row` at `position`.
    pub fn open_menu(
        &mut self,
        row: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(PathRow::File { index, .. }) = self.rows.get(row) else {
            return;
        };
        self.selected = Some(row);
        let path = self.files()[*index].clone();
        let (repo, commit) = (self.repo, self.commit);
        let gix = self.project.read(cx).repos()[repo].repo.gix();
        let blob = match vcs::content::blob_in_commit(&gix, commit, &path) {
            Ok(blob) => blob,
            Err(error) => {
                cx.emit(RevisionEvent::Failed {
                    title: t().compare_with_local.into(),
                    error: format!("{error:#}"),
                });
                return;
            }
        };
        let submodule = blob.is_none();
        let view = cx.entity().downgrade();
        let menu = Menu::build(window, cx, |menu| {
            let compare = {
                let view = view.clone();
                let request = DiffRequest {
                    repo,
                    path: path.clone(),
                    old_path: path.clone(),
                    old: blob.map_or(Source::Empty, Source::Blob),
                    new: Source::Worktree,
                    old_label: short_hash(&commit, 8).into(),
                    new_label: t().local.into(),
                };
                move |_: &mut Window, cx: &mut App| {
                    let request = request.clone();
                    view.update(cx, |_, cx| {
                        cx.emit(RevisionEvent::OpenDiff {
                            requests: vec![request],
                            index: 0,
                        })
                    })
                    .ok();
                }
            };
            let command = |command: FileCommand| {
                let view = view.clone();
                move |_: &mut Window, cx: &mut App| {
                    let command = command.clone();
                    view.update(cx, |_, cx| cx.emit(RevisionEvent::Command(command.into())))
                        .ok();
                }
            };
            let copied = path.clone();
            menu.entry_with(
                t().compare_with_local,
                Some(IconName::GitCompareArrows),
                None,
                submodule,
                compare,
            )
            .separator()
            .entry_with(
                t().annotate_revision,
                Some(IconName::TextSearch),
                None,
                submodule,
                command(FileCommand::Annotate {
                    repo,
                    path: path.clone(),
                    revision: Some(commit),
                    line: None,
                }),
            )
            .entry_with(
                t().show_history,
                Some(IconName::History),
                None,
                false,
                command(FileCommand::ShowHistory {
                    repo,
                    path: path.clone(),
                }),
            )
            .separator()
            .entry_with(
                t().copy_path,
                Some(IconName::Copy),
                None,
                false,
                move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone())),
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut RevisionView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_row(&self, row: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected == Some(row);
        let base = div()
            .id(("revision-row", row))
            .debug_selector(move || format!("revision-row-{row}"))
            .size_full()
            .px(px(6.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .gap(px(5.))
            .whitespace_nowrap()
            .when(selected, |this| this.bg(theme.selected))
            .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.activate(row, window, cx);
            }));
        let content = match &self.rows[row] {
            PathRow::Folder {
                label,
                depth,
                expanded,
                files,
                ..
            } => base
                .pl(px(6.) + INDENT * *depth as f32)
                .child(
                    Icon::new(if *expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(12.))
                    .text_color(theme.text_muted),
                )
                .child(
                    Icon::new(IconName::Folder)
                        .size(px(14.))
                        .text_color(theme.text_muted),
                )
                .child(div().truncate().child(label.clone()))
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(files.len().to_string()),
                )
                .into_any_element(),
            PathRow::File {
                index,
                label,
                depth,
            } => base
                .pl(px(6.) + INDENT * *depth as f32 + px(17.))
                .child(
                    Icon::new(icon_for(&self.files()[*index]))
                        .size(px(14.))
                        .text_color(theme.text_secondary),
                )
                .child(div().truncate().child(label.clone()))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_menu(row, event.position, window, cx)
                    }),
                )
                .into_any_element(),
        };
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(6.))
            .child(content)
            .into_any_element()
    }

    fn render_tree(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let header = match &self.tree {
            Tree::Ready { commit, files } => div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_family(theme.mono_font.clone())
                                .text_color(theme.accent_text)
                                .child(short_hash(&self.commit, 8)),
                        )
                        .child(
                            div()
                                .text_color(theme.text_muted)
                                .child(fill(t().files_changed, &[("count", &files.len())])),
                        ),
                )
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(commit.subject().to_owned()),
                ),
            Tree::Loading => div().text_color(theme.text_muted).child(t().loading),
            Tree::Failed(error) => div().text_color(theme.danger_text).child(error.clone()),
        };
        let count = self.rows.len();
        let mut context = KeyContext::default();
        context.add("List");
        context.add("RevisionTree");
        let scrollbar = ui::vertical_scrollbar(
            "revision-tree-scrollbar",
            &self.list.0.borrow().base_handle.clone(),
            window,
            cx,
        );
        div()
            .flex_none()
            .w(self.tree_width)
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(header),
            )
            .child(
                div()
                    .id("revision-tree")
                    .key_context(context)
                    .track_focus(&self.focus_handle)
                    .on_action(
                        cx.listener(|this, _: &ui::SelectNext, window, cx| {
                            this.step(1, window, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &ui::SelectPrevious, window, cx| {
                        this.step(-1, window, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &ui::Expand, _, cx| this.open_folder(true, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &ui::Collapse, _, cx| this.open_folder(false, cx)),
                    )
                    .on_action(cx.listener(|this, _: &ui::Confirm, window, cx| {
                        if let Some(row) = this.selected {
                            this.activate(row, window, cx)
                        }
                    }))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .text_size(px(13.))
                    .child(
                        uniform_list(
                            "revision-rows",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|row| this.render_row(row, &theme, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.list)
                        .size_full()
                        .py(px(4.)),
                    )
                    .child(scrollbar),
            )
            .into_any_element()
    }

    fn render_content(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let placeholder = |text: SharedString, color| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        let body = match &self.content {
            Content::Empty => placeholder(t().pick_file_to_read.into(), theme.text_muted),
            Content::Loading(_) => placeholder(t().loading.into(), theme.text_muted),
            Content::Text { editor, .. } => div()
                .flex_1()
                .min_h_0()
                .child(editor.clone())
                .into_any_element(),
            Content::Binary { size, .. } => placeholder(
                fill(t().binary_content, &[("size", size)]).into(),
                theme.text_muted,
            ),
            Content::Submodule(_) => placeholder(t().submodule_content.into(), theme.text_muted),
            Content::Failed { error, .. } => placeholder(error.clone().into(), theme.danger_text),
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when_some(self.content.path(), |this, path| {
                this.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .h(px(28.))
                        .px(px(10.))
                        .text_size(px(12.))
                        .border_b_1()
                        .border_color(theme.border)
                        .child(Icon::new(icon_for(path)).size(px(13.)))
                        .child(
                            div()
                                .truncate()
                                .text_color(theme.text_muted)
                                .child(path.to_owned()),
                        ),
                )
            })
            .child(body)
            .into_any_element()
    }
}

impl Render for RevisionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tree = self.render_tree(window, cx);
        let content = self.render_content(cx);
        let entity = cx.entity();
        let splitter = ui::splitter(
            "revision-splitter",
            Axis::Horizontal,
            window,
            cx,
            {
                let entity = entity.clone();
                move |_, cx| {
                    entity.update(cx, |this, _| this.resize_from = this.tree_width);
                }
            },
            move |delta, window, cx| {
                let limit = window.viewport_size().width * 0.6;
                entity.update(cx, |this, cx| {
                    this.tree_width = (this.resize_from + delta).clamp(px(180.), limit);
                    cx.notify();
                });
            },
        );
        div()
            .relative()
            .size_full()
            .flex()
            .text_color(theme.text)
            .child(tree)
            .child(
                div()
                    .relative()
                    .w(px(1.))
                    .h_full()
                    .bg(theme.border)
                    .child(splitter.absolute().h_full().w(px(8.)).left(px(-4.))),
            )
            .child(content)
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}
