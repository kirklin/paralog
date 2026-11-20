use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, TimeZone as _};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, MouseButton, Pixels, Point, Render, SharedString, Subscription, Task,
    Window, anchored, deferred, div, point, prelude::*, px,
};
use rustc_hash::FxHashMap;
use syntax::Language;
use ui::{ActiveTheme, Button, Icon, IconName, Menu, Popup};
use vcs::ObjectId;

use crate::commands::Command;
use crate::diff::{DiffRequest, Source};
use crate::editor::{CodeEditor, CodeEditorEvent, LineMark, Note, Notes};
use crate::file_history::FileCommand;
use crate::format::{absolute_time, short_hash};
use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};

/// How long the pointer rests on a note before the commit's details show.
const HOVER_DELAY: Duration = Duration::from_millis(350);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnnotateEvent {
    /// Compare request `index` of `requests` in a tab of its own.
    OpenDiff {
        requests: Vec<DiffRequest>,
        index: usize,
    },
    Command(Command),
}

/// A commit that wrote lines of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotatedCommit {
    pub id: ObjectId,
    pub parent: Option<ObjectId>,
    pub subject: String,
    pub author: String,
    pub email: String,
    pub time: i64,
    /// The file's path in this commit, when it was named differently there.
    pub path: Option<String>,
}

/// Who last changed each line of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub text: String,
    pub commits: Vec<AnnotatedCommit>,
    /// For each line: the commit that wrote it, as an index into `commits`, and the line's
    /// number in that commit; `None` for a line not committed yet.
    pub lines: Vec<Option<(u32, u32)>>,
}

impl Annotation {
    /// The commit that wrote line `line`.
    pub fn commit_of(&self, line: usize) -> Option<&AnnotatedCommit> {
        let (commit, _) = (*self.lines.get(line)?)?;
        self.commits.get(commit as usize)
    }

    /// The notes beside the lines: the date and author of each line's commit, tinted more
    /// strongly for newer commits.
    fn notes(&self) -> Notes {
        let oldest = self.commits.iter().map(|commit| commit.time).min();
        let newest = self.commits.iter().map(|commit| commit.time).max();
        let heat = |time: i64| match (oldest, newest) {
            (Some(oldest), Some(newest)) if newest > oldest => {
                (time - oldest) as f32 / (newest - oldest) as f32
            }
            _ => 1.,
        };
        let mut notes: Vec<Note> = self
            .commits
            .iter()
            .map(|commit| {
                let date = Local
                    .timestamp_opt(commit.time, 0)
                    .single()
                    .map(|time| time.format("%Y/%m/%d").to_string())
                    .unwrap_or_default();
                let author: String = commit.author.chars().take(16).collect();
                Note {
                    text: format!("{date}  {author}").into(),
                    heat: heat(commit.time),
                }
            })
            .collect();
        let uncommitted = notes.len() as u32;
        notes.push(Note {
            text: t().not_committed.into(),
            heat: 1.,
        });
        Notes {
            notes,
            lines: self
                .lines
                .iter()
                .map(|line| Some(line.map_or(uncommitted, |(commit, _)| commit)))
                .collect(),
        }
    }
}

enum State {
    Loading,
    Failed(String),
    Ready {
        annotation: Arc<Annotation>,
        editor: Entity<CodeEditor>,
        _subscription: Subscription,
    },
}

/// A file with who last changed each of its lines beside it: as a commit has the file, or as
/// the working tree has it.
pub struct AnnotateView {
    project: Entity<Project>,
    repo: usize,
    path: String,
    revision: Option<ObjectId>,
    state: State,
    /// The commit whose lines are highlighted.
    highlighted: Option<u32>,
    /// The line whose note the pointer rests on, and where the pointer is.
    hovered: Option<(usize, Point<Pixels>)>,
    /// Whether the details of the hovered note's commit show.
    card: bool,
    /// The line to scroll to once the file is read.
    reveal: Option<u32>,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _load: Option<Task<()>>,
    _hover: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AnnotateEvent> for AnnotateView {}

impl Focusable for AnnotateView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.state {
            State::Ready { editor, .. } => editor.focus_handle(cx),
            State::Loading | State::Failed(_) => self.focus_handle.clone(),
        }
    }
}

impl AnnotateView {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        path: String,
        revision: Option<ObjectId>,
        line: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![cx.subscribe_in(
            &project,
            window,
            |this, _, event: &ProjectEvent, window, cx| {
                if this.revision.is_none() && matches!(event, ProjectEvent::HistoryChanged) {
                    this.load(window, cx);
                }
            },
        )];
        let mut view = Self {
            project,
            repo,
            path,
            revision,
            state: State::Loading,
            highlighted: None,
            hovered: None,
            card: false,
            reveal: line,
            popup: None,
            focus_handle: cx.focus_handle(),
            _load: None,
            _hover: None,
            _subscriptions: subscriptions,
        };
        view.load(window, cx);
        view
    }

    pub fn repo(&self) -> usize {
        self.repo
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn revision(&self) -> Option<ObjectId> {
        self.revision
    }

    pub fn annotation(&self) -> Option<&Arc<Annotation>> {
        match &self.state {
            State::Ready { annotation, .. } => Some(annotation),
            State::Loading | State::Failed(_) => None,
        }
    }

    pub fn editor(&self) -> Option<&Entity<CodeEditor>> {
        match &self.state {
            State::Ready { editor, .. } => Some(editor),
            State::Loading | State::Failed(_) => None,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match &self.state {
            State::Failed(error) => Some(error),
            State::Loading | State::Ready { .. } => None,
        }
    }

    pub fn highlighted(&self) -> Option<u32> {
        self.highlighted
    }

    pub fn context_menu(&self) -> Option<Entity<Menu>> {
        self.popup.as_ref()?.view::<Menu>()
    }

    /// Whether the details of a commit show beside the pointer.
    pub fn shows_card(&self) -> bool {
        self.card && self.hovered.is_some()
    }

    /// Scrolls to line `line` of the file.
    pub fn reveal_line(&mut self, line: u32, cx: &mut Context<Self>) {
        match &self.state {
            State::Ready { editor, .. } => {
                editor.update(cx, |editor, cx| editor.reveal_line(line as usize, cx))
            }
            State::Loading | State::Failed(_) => self.reveal = Some(line),
        }
    }

    /// Blames the file again.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.project.read(cx).repos()[self.repo].clone();
        let path = self.path.clone();
        let revision = self.revision;
        let blamed = cx.background_spawn(async move { annotate(&state, &path, revision) });
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let blamed = blamed.await;
            this.update_in(cx, |this, window, cx| {
                match blamed {
                    Ok(annotation) => this.show(annotation, window, cx),
                    Err(error) => this.state = State::Failed(format!("{error:#}")),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn show(&mut self, annotation: Annotation, window: &mut Window, cx: &mut Context<Self>) {
        let annotation = Arc::new(annotation);
        let language = Language::for_path(&self.path);
        let notes = annotation.notes();
        let text = annotation.text.clone();
        let editor = cx.new(|cx| {
            let mut editor = CodeEditor::new(text, language, window, cx).read_only();
            editor.set_notes(notes, cx);
            editor
        });
        if let Some(line) = self.reveal.take() {
            editor.update(cx, |editor, cx| editor.reveal_line(line as usize, cx));
        }
        let subscription = cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &CodeEditorEvent, window, cx| match event {
                CodeEditorEvent::NoteHovered { line, position } => {
                    this.hover(line.map(|line| (line, *position)), cx)
                }
                CodeEditorEvent::NoteClicked {
                    line,
                    position,
                    button,
                } => match button {
                    MouseButton::Right => this.open_menu(*line, *position, window, cx),
                    _ => this.toggle_highlight(*line, cx),
                },
                CodeEditorEvent::Edited { .. } => {}
            },
        );
        let focused = self.focus_handle.is_focused(window);
        self.highlighted = None;
        self.state = State::Ready {
            annotation,
            editor: editor.clone(),
            _subscription: subscription,
        };
        if focused {
            window.focus(&editor.focus_handle(cx), cx);
        }
    }

    /// Shows the details of the commit of line `hovered` once the pointer rests there.
    pub fn hover(&mut self, hovered: Option<(usize, Point<Pixels>)>, cx: &mut Context<Self>) {
        self.hovered = hovered;
        self.card = false;
        self._hover = hovered.map(|_| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HOVER_DELAY).await;
                this.update(cx, |this, cx| {
                    this.card = true;
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }

    /// Highlights every line the commit of line `line` wrote, or takes the highlight off.
    pub fn toggle_highlight(&mut self, line: usize, cx: &mut Context<Self>) {
        let State::Ready {
            annotation, editor, ..
        } = &self.state
        else {
            return;
        };
        let commit = annotation
            .lines
            .get(line)
            .copied()
            .flatten()
            .map(|(commit, _)| commit);
        self.highlighted = if self.highlighted == commit {
            None
        } else {
            commit
        };
        let background = cx.theme().accent_soft;
        let marks = match self.highlighted {
            Some(chosen) => runs(&annotation.lines, chosen)
                .into_iter()
                .map(|lines| LineMark { lines, background })
                .collect(),
            None => Vec::new(),
        };
        editor.update(cx, |editor, cx| editor.set_marks(marks, cx));
        cx.notify();
    }

    /// Opens the menu of line `line`'s commit: find it in the log, compare its change, blame
    /// the version before it or copy its hash.
    pub fn open_menu(
        &mut self,
        line: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(annotation) = self.annotation().cloned() else {
            return;
        };
        let commit = annotation.commit_of(line).cloned();
        let in_commit = annotation.lines[line].map(|(_, number)| number);
        let repo = self.repo;
        let path = self.path.clone();
        let view = cx.entity().downgrade();
        let project = self.project.clone();
        self.card = false;
        let menu = Menu::build(window, cx, |menu| {
            let committed = commit.is_some();
            let (in_log, diff, previous) = (view.clone(), view.clone(), view.clone());
            let shown = commit.clone();
            let compared = commit.clone();
            let earlier = commit.clone();
            let copied = commit.clone();
            let path_then = commit
                .as_ref()
                .and_then(|commit| commit.path.clone())
                .unwrap_or(path.clone());
            let diff_path = path_then.clone();
            menu.entry_with(t().show_in_log, None, None, !committed, move |_, cx| {
                if let Some(commit) = &shown {
                    let command = FileCommand::ShowInLog {
                        repo,
                        commit: commit.id,
                    };
                    in_log
                        .update(cx, |_, cx| cx.emit(AnnotateEvent::Command(command.into())))
                        .ok();
                }
            })
            .entry_with(
                t().show_diff,
                Some(IconName::FileDiff),
                None,
                !committed,
                move |_, cx| {
                    let Some(commit) = &compared else {
                        return;
                    };
                    let request = change_of(&project, repo, commit, &diff_path, cx);
                    diff.update(cx, |_, cx| {
                        cx.emit(AnnotateEvent::OpenDiff {
                            requests: vec![request],
                            index: 0,
                        })
                    })
                    .ok();
                },
            )
            .entry_with(
                t().annotate_previous,
                None,
                None,
                earlier
                    .as_ref()
                    .is_none_or(|commit| commit.parent.is_none()),
                move |_, cx| {
                    let Some(commit) = &earlier else {
                        return;
                    };
                    let Some(parent) = commit.parent else {
                        return;
                    };
                    let command = FileCommand::Annotate {
                        repo,
                        path: path_then.clone(),
                        revision: Some(parent),
                        line: in_commit,
                    };
                    previous
                        .update(cx, |_, cx| cx.emit(AnnotateEvent::Command(command.into())))
                        .ok();
                },
            )
            .separator()
            .entry_with(
                t().copy_hash,
                Some(IconName::Copy),
                None,
                !committed,
                move |_, cx| {
                    if let Some(commit) = &copied {
                        cx.write_to_clipboard(ClipboardItem::new_string(commit.id.to_string()));
                    }
                },
            )
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut AnnotateView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_card(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        if !self.shows_card() {
            return None;
        }
        let (line, position) = self.hovered?;
        let annotation = self.annotation()?;
        let theme = cx.theme();
        let content = match annotation.commit_of(line) {
            Some(commit) => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(commit.subject.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.text_secondary)
                        .child(format!(
                            "{}  {} <{}>  {}",
                            short_hash(&commit.id, 8),
                            commit.author,
                            commit.email,
                            absolute_time(commit.time, Local::now()),
                        )),
                )
                .when_some(commit.path.clone(), |this, path| {
                    this.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(fill(t().named_then, &[("path", &path)])),
                    )
                }),
            None => div().child(t().not_committed_detail),
        };
        Some(deferred(
            anchored()
                .position(position + point(px(14.), px(14.)))
                .child(
                    div()
                        .debug_selector(|| "annotate-card".to_owned())
                        .max_w(px(460.))
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(theme.radius_large)
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .shadow(theme.popover_shadow())
                        .text_size(px(13.))
                        .text_color(theme.text)
                        .child(content),
                ),
        ))
    }
}

/// The ranges of consecutive lines that commit `commit` wrote.
fn runs(lines: &[Option<(u32, u32)>], commit: u32) -> Vec<std::ops::Range<u32>> {
    let mut runs: Vec<std::ops::Range<u32>> = Vec::new();
    for (line, source) in lines.iter().enumerate() {
        if source.map(|(chosen, _)| chosen) != Some(commit) {
            continue;
        }
        let line = line as u32;
        match runs.last_mut() {
            Some(run) if run.end == line => run.end = line + 1,
            _ => runs.push(line..line + 1),
        }
    }
    runs
}

/// What comparing file `path` before and after commit `commit` shows.
fn change_of(
    project: &Entity<Project>,
    repo: usize,
    commit: &AnnotatedCommit,
    path: &str,
    cx: &App,
) -> DiffRequest {
    let gix = project.read(cx).repos()[repo].repo.gix();
    let source = |version: Option<vcs::changes::Version>| match version {
        Some(version) => Source::Blob(version.id),
        None => Source::Empty,
    };
    let change = vcs::changes::of_commit(&gix, commit.id, 0)
        .expect("a commit the blame found can be read")
        .into_iter()
        .find(|change| change.path == path);
    let (old_path, old, new) = match change {
        Some(change) => (
            change.old_path.unwrap_or_else(|| path.to_owned()),
            source(change.old),
            source(change.new),
        ),
        None => {
            let blob = vcs::content::blob_in_commit(&gix, commit.id, path)
                .expect("a commit the blame found can be read");
            let same = blob.map_or(Source::Empty, Source::Blob);
            (path.to_owned(), same.clone(), same)
        }
    };
    DiffRequest {
        repo,
        path: path.to_owned(),
        old_path,
        old,
        new,
        old_label: commit
            .parent
            .map(|parent| short_hash(&parent, 8))
            .unwrap_or_default()
            .into(),
        new_label: short_hash(&commit.id, 8).into(),
    }
}

/// Blames file `path` of `state`'s repository as `revision` has it, or as the working tree
/// has it, and reads the commits that wrote its lines.
fn annotate(
    state: &crate::project::RepoState,
    path: &str,
    revision: Option<ObjectId>,
) -> anyhow::Result<Annotation> {
    let gix = state.repo.gix();
    let blame = match revision {
        Some(commit) => vcs::blame::of_commit(&gix, commit, path)?,
        None => vcs::blame::of_worktree(&gix, state.repo.root(), state.refs.head.target(), path)?,
    };
    let mut index_of: FxHashMap<ObjectId, u32> = FxHashMap::default();
    let mut commits: Vec<AnnotatedCommit> = Vec::new();
    let mut lines = Vec::with_capacity(blame.lines.len());
    for source in &blame.lines {
        let Some(id) = source.commit else {
            lines.push(None);
            continue;
        };
        let index = match index_of.get(&id) {
            Some(index) => *index,
            None => {
                let details = vcs::history::details(&gix, id)?;
                commits.push(AnnotatedCommit {
                    id,
                    parent: details.parents.first().copied(),
                    subject: details.subject().to_owned(),
                    author: details.author.name.clone(),
                    email: details.author.email.clone(),
                    time: details.author.time,
                    path: source.path.clone(),
                });
                let index = commits.len() as u32 - 1;
                index_of.insert(id, index);
                index
            }
        };
        lines.push(Some((index, source.line)));
    }
    Ok(Annotation {
        text: vcs::diff::decode(&blame.text),
        commits,
        lines,
    })
}

impl Render for AnnotateView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let repo = self.repo;
        let path = self.path.clone();
        let label: SharedString = match self.revision {
            None => t().working_tree.into(),
            Some(revision) => {
                let subject = self
                    .annotation()
                    .and_then(|annotation| {
                        annotation
                            .commits
                            .iter()
                            .find(|commit| commit.id == revision)
                            .map(|commit| commit.subject.clone())
                    })
                    .unwrap_or_default();
                format!("{}  {subject}", short_hash(&revision, 8)).into()
            }
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(14.))
            .border_b_1()
            .border_color(theme.border)
            .child(Icon::new(crate::file_icon::icon_for(&self.path)).size(px(14.)))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.path.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(360.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(label),
            )
            .child(div().flex_1())
            .child(
                Button::new("annotate-history")
                    .ghost()
                    .small()
                    .icon(IconName::History)
                    .label(t().show_history)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AnnotateEvent::Command(
                            FileCommand::ShowHistory {
                                repo,
                                path: path.clone(),
                            }
                            .into(),
                        ))
                    })),
            );
        let body = match &self.state {
            State::Ready { editor, .. } => div()
                .flex_1()
                .min_h_0()
                .child(editor.clone())
                .into_any_element(),
            State::Loading => status(t().blaming, &theme).into_any_element(),
            State::Failed(error) => status(error.clone(), &theme).into_any_element(),
        };
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(header)
            .child(body)
            .children(self.render_card(cx))
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}

fn status(text: impl Into<SharedString>, theme: &ui::Theme) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .px(px(24.))
        .text_color(theme.text_muted)
        .child(text.into())
}
