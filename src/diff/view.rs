use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyBinding, KeyContext, Pixels, Render, ScrollHandle, SharedString,
    Subscription, Task, Window, actions, anchored, canvas, deferred, div, point, prelude::*, px,
    relative,
};
use rustc_hash::FxHashSet;
use ui::{ActiveTheme, Button, IconName, Menu, Popup};
use vcs::ObjectId;
use vcs::diff::{DiffOptions, Whitespace};

use super::model::{
    self, DiffContent, DiffLayout, DiffRequest, RowContent, Segment, Source, TextDiff, UnifiedRow,
    unified_rows,
};
use super::paint::{
    self, DiffMode, HunkChoice, HunkControls, PaintInput, PlacedControls, SelectEvent, Target,
};
use super::selection::{DiffSelection, Pane, Rows};
use crate::changes::model::{FileKey, Inclusion, LocalChanges, LocalChangesEvent};
use crate::i18n::{fill, t};
use crate::project::Project;
use crate::text_selection::{Place, TextSelection, word_at};

actions!(
    diff,
    [
        NextDifference,
        PreviousDifference,
        NextFile,
        PreviousFile,
        /// Rolls back the change the text cursor is in, or the one last moved to.
        RevertChange
    ]
);

/// The keys that roll a change back, as its control's tooltip writes them.
const REVERT_KEYS: &str = "⌃⌘→";
/// How long the pointer rests on a control of a change before its tooltip shows.
const CONTROL_TIP_DELAY: Duration = Duration::from_millis(500);

pub fn bind_keys(cx: &mut App) {
    let context = Some("DiffView");
    cx.bind_keys([
        KeyBinding::new("ctrl-cmd-right", RevertChange, context),
        KeyBinding::new("f7", NextDifference, context),
        KeyBinding::new("shift-f7", PreviousDifference, context),
        KeyBinding::new("alt-down", NextDifference, context),
        KeyBinding::new("alt-up", PreviousDifference, context),
        KeyBinding::new("alt-right", NextFile, context),
        KeyBinding::new("alt-left", PreviousFile, context),
        KeyBinding::new("cmd-c", ui::Copy, context),
        KeyBinding::new("cmd-a", ui::SelectAll, context),
    ]);
}

/// What the controls beside the hunks of a change do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HunkUse {
    /// A working tree file against `HEAD` (`head`, absent for a new file): each hunk can go
    /// into the next commit or stay out, and be rolled back.
    Commit { head: Option<ObjectId> },
    /// A working tree file against the index: each hunk can be staged or rolled back.
    Stage,
    /// The index against `HEAD`: each hunk can be unstaged.
    Unstage,
}

enum State {
    Empty,
    Loading,
    Text { diff: Arc<TextDiff>, longest: usize },
    Binary { old_size: usize, new_size: usize },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffViewEvent {
    /// The view moved to another file of its list.
    FileChanged(usize),
    /// Something the user asked of the view failed.
    Failed { title: SharedString, error: String },
}

/// Two versions of a file, side by side or in one column. Comparing a working tree file with
/// `HEAD` adds a box to choose each hunk for the next commit and an arrow to roll it back.
pub struct DiffView {
    project: Entity<Project>,
    changes: Entity<LocalChanges>,
    requests: Vec<DiffRequest>,
    index: usize,
    options: DiffOptions,
    mode: DiffMode,
    collapse: bool,
    expanded: FxHashSet<u32>,
    state: State,
    layout: Arc<DiffLayout>,
    unified: Arc<Vec<UnifiedRow>>,
    scroll: ScrollHandle,
    current: Option<u32>,
    selection: Option<DiffSelection>,
    /// Whether the mouse is selecting text, its button still down.
    selecting: bool,
    /// The column the mouse last selected in, which selecting everything takes.
    pane: Pane,
    /// The control of a change under the pointer, and whether its tooltip shows yet.
    hovered_control: Option<Target>,
    control_tip: bool,
    /// The control the mouse button went down on and hasn't come up from yet.
    pressed_control: Option<Target>,
    /// Where the controls in view were laid out last.
    placed_controls: PlacedControls,
    focus_handle: FocusHandle,
    loading: Option<Task<()>>,
    popup: Option<Popup>,
    _control_tip_delay: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<DiffViewEvent> for DiffView {}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DiffView {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let changes = project.read(cx).changes().clone();
        let subscription =
            cx.subscribe(
                &changes,
                |this, _, event: &LocalChangesEvent, cx| match event {
                    LocalChangesEvent::StatusChanged if this.shows_worktree() => this.reload(cx),
                    LocalChangesEvent::StatusChanged
                    | LocalChangesEvent::ChangelistsChanged
                    | LocalChangesEvent::ListsEmptied(_) => {}
                    LocalChangesEvent::InclusionChanged => cx.notify(),
                },
            );
        Self {
            project,
            changes,
            requests: Vec::new(),
            index: 0,
            options: DiffOptions::default(),
            mode: DiffMode::SideBySide,
            collapse: true,
            expanded: FxHashSet::default(),
            state: State::Empty,
            layout: Arc::new(DiffLayout::default()),
            unified: Arc::new(Vec::new()),
            scroll: ScrollHandle::new(),
            current: None,
            selection: None,
            selecting: false,
            pane: Pane::New,
            hovered_control: None,
            control_tip: false,
            pressed_control: None,
            placed_controls: Rc::default(),
            focus_handle: cx.focus_handle(),
            loading: None,
            popup: None,
            _control_tip_delay: None,
            _subscription: subscription,
        }
    }

    /// Whether the comparison reads the working tree or the index, which change on their own.
    fn shows_worktree(&self) -> bool {
        self.request().is_some_and(|request| {
            matches!(request.new, Source::Worktree | Source::Index) || request.old == Source::Index
        })
    }

    /// Shows file `index` of `requests`; the others are a step away.
    pub fn show(&mut self, requests: Vec<DiffRequest>, index: usize, cx: &mut Context<Self>) {
        self.requests = requests;
        self.index = index.min(self.requests.len().saturating_sub(1));
        self.load(cx);
    }

    /// Shows file `index` of `requests` like [`Self::show`], keeping what is shown when it is
    /// the same comparison, as when the files around it changed.
    pub fn retarget(&mut self, requests: Vec<DiffRequest>, index: usize, cx: &mut Context<Self>) {
        if requests.get(index).is_some() && self.request() == requests.get(index) {
            self.requests = requests;
            self.index = index;
            cx.notify();
            return;
        }
        self.show(requests, index, cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.requests.clear();
        self.state = State::Empty;
        self.loading = None;
        cx.notify();
    }

    pub fn request(&self) -> Option<&DiffRequest> {
        self.requests.get(self.index)
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.state, State::Loading)
    }

    pub fn text_diff(&self) -> Option<&Arc<TextDiff>> {
        match &self.state {
            State::Text { diff, .. } => Some(diff),
            _ => None,
        }
    }

    pub fn layout(&self) -> &DiffLayout {
        &self.layout
    }

    pub fn mode(&self) -> DiffMode {
        self.mode
    }

    pub fn current_difference(&self) -> Option<u32> {
        self.current
    }

    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.selection = None;
            self.selecting = false;
            self.scroll.set_offset(point(px(0.), px(0.)));
            if let Some(hunk) = self.current {
                self.go_to(hunk, cx);
            }
            cx.notify();
        }
    }

    pub fn set_options(&mut self, options: DiffOptions, cx: &mut Context<Self>) {
        if self.options != options {
            self.options = options;
            self.load(cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.fetch(false, cx);
    }

    /// Reads the file again where it stands, keeping the scroll position and the current
    /// difference, as when the working tree changed.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.fetch(true, cx);
    }

    fn fetch(&mut self, keep_position: bool, cx: &mut Context<Self>) {
        let Some(request) = self.requests.get(self.index).cloned() else {
            self.state = State::Empty;
            cx.notify();
            return;
        };
        let Some(repo) = self
            .project
            .read(cx)
            .repos()
            .get(request.repo)
            .map(|state| state.repo.clone())
        else {
            self.state = State::Failed(format!("repository {} is gone", request.repo));
            cx.notify();
            return;
        };
        if !keep_position {
            self.state = State::Loading;
            self.expanded.clear();
            self.current = None;
        }
        let options = self.options;
        let load = cx.background_spawn(async move { model::load(&repo, &request, options) });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(DiffContent::Text(diff)) => {
                        let longest = paint::longest_line(&diff);
                        State::Text { diff, longest }
                    }
                    Ok(DiffContent::Binary { old_size, new_size }) => {
                        State::Binary { old_size, new_size }
                    }
                    Err(error) => State::Failed(format!("{error:#}")),
                };
                this.rebuild_layout();
                // A press doesn't carry over to hunks read again; the pointer stays on its
                // control while the file is the same, and is told again once it moves.
                this.pressed_control = None;
                if !keep_position {
                    this.hovered_control = None;
                    this.control_tip = false;
                }
                if keep_position {
                    let count = this.hunk_count();
                    this.current = this.current.map(|hunk| hunk.min(count.saturating_sub(1)));
                    if count == 0 {
                        this.current = None;
                    }
                } else {
                    this.scroll.set_offset(point(px(0.), px(0.)));
                    let first = this.text_diff().is_some_and(|diff| !diff.hunks.is_empty());
                    if first {
                        this.current = Some(0);
                        this.go_to(0, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn rebuild_layout(&mut self) {
        let layout = match &self.state {
            State::Text { diff, .. } => DiffLayout::new(diff, self.collapse, &self.expanded),
            _ => DiffLayout::default(),
        };
        self.unified = Arc::new(unified_rows(&layout));
        self.layout = Arc::new(layout);
        self.selection = None;
        self.selecting = false;
    }

    /// The rows as laid out, when a text comparison shows.
    fn rows(&self) -> Option<Rows> {
        match &self.state {
            State::Text { diff, .. } => Some(Rows {
                diff: diff.clone(),
                layout: self.layout.clone(),
                unified: self.unified.clone(),
            }),
            _ => None,
        }
    }

    pub fn selection(&self) -> Option<DiffSelection> {
        self.selection
    }

    /// Where the lines are drawn.
    pub fn body_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.scroll.bounds()
    }

    /// Where the text of `pane` starts across, as drawn.
    pub fn text_left(
        &self,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Pixels> {
        let rows = self.rows()?;
        let gutter = paint::gutter_width(&rows.diff, cx.theme(), window);
        Some(paint::text_left(
            self.scroll.bounds(),
            self.mode,
            self.controls(cx).is_some(),
            pane,
            gutter,
            -self.scroll.offset().x,
        ))
    }

    /// The selected text, as copying takes it.
    pub fn selected_text(&self) -> Option<String> {
        let selection = self
            .selection
            .filter(|selection| !selection.range.is_empty())?;
        Some(self.rows()?.selected_text(&selection))
    }

    /// Selects as the mouse asks: from a press, a word on a double click, a line and its
    /// break on a triple click, stretching while the button is down, scrolling when it goes
    /// past the top or the bottom.
    pub fn select(&mut self, event: SelectEvent, cx: &mut Context<Self>) {
        let Some(rows) = self.rows() else {
            return;
        };
        match event {
            SelectEvent::Press {
                pane,
                place,
                extend,
                clicks,
            } => {
                self.pane = pane;
                self.selecting = true;
                let range = match self.selection {
                    Some(selection) if extend && selection.pane == pane => {
                        TextSelection::new(selection.range.anchor, place)
                    }
                    _ if clicks == 2 => {
                        let text = rows.text(pane, place.row);
                        let word = word_at(&text, place.offset);
                        TextSelection::new(
                            Place::new(place.row, word.start),
                            Place::new(place.row, word.end),
                        )
                    }
                    _ if clicks >= 3 => {
                        let end = if place.row + 1 < rows.count(pane) {
                            Place::new(place.row + 1, 0)
                        } else {
                            Place::new(place.row, rows.text(pane, place.row).len())
                        };
                        TextSelection::new(Place::new(place.row, 0), end)
                    }
                    _ => TextSelection::at(place),
                };
                self.selection = Some(DiffSelection { pane, range });
            }
            SelectEvent::Drag { place, overshoot } => {
                if !self.selecting {
                    return;
                }
                if let Some(selection) = &mut self.selection {
                    selection.range.head = place;
                }
                if overshoot != px(0.) {
                    let offset = self.scroll.offset();
                    let lowest = -self.scroll.max_offset().y;
                    let y = (offset.y - overshoot).max(lowest).min(px(0.));
                    self.scroll.set_offset(point(offset.x, y));
                }
            }
            SelectEvent::Release => self.selecting = false,
        }
        cx.notify();
    }

    fn copy(&mut self, _: &ui::Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all(&mut self, _: &ui::SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let Some(rows) = self.rows() else {
            return;
        };
        let pane = match (self.mode, self.pane) {
            (DiffMode::Unified, _) => Pane::Unified,
            (DiffMode::SideBySide, Pane::Unified) => Pane::New,
            (DiffMode::SideBySide, pane) => pane,
        };
        self.selection = rows.all(pane);
        cx.notify();
    }

    fn expand_fold(&mut self, segment: u32, cx: &mut Context<Self>) {
        if let Some(Segment::Fold { old, .. }) = self.layout.segments.get(segment as usize) {
            self.expanded.insert(*old);
            self.rebuild_layout();
            cx.notify();
        }
    }

    fn toggle_collapse(&mut self, cx: &mut Context<Self>) {
        self.collapse = !self.collapse;
        self.expanded.clear();
        self.rebuild_layout();
        if let Some(hunk) = self.current {
            self.go_to(hunk, cx);
        }
        cx.notify();
    }

    /// Scrolls change `hunk` to a third of the way down the view.
    fn go_to(&mut self, hunk: u32, cx: &mut Context<Self>) {
        let row = match self.mode {
            DiffMode::SideBySide => self.layout.shared_row_of_hunk(hunk),
            DiffMode::Unified => self
                .unified
                .iter()
                .position(|row| matches!(row, UnifiedRow::Removed { hunk: index, .. } | UnifiedRow::Added { hunk: index, .. } if *index == hunk))
                .map(|row| row as u32),
        };
        let Some(row) = row else {
            return;
        };
        self.current = Some(hunk);
        let viewport = self.scroll.bounds().size.height;
        let line = cx.theme().code_line_height;
        let target = (line * row as f32 - viewport / 3.).max(px(0.));
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, -target));
        cx.notify();
    }

    fn hunk_count(&self) -> u32 {
        self.text_diff().map_or(0, |diff| diff.hunks.len() as u32)
    }

    /// What can be done with each hunk of the change the view shows, and which file it is,
    /// when the change can be split into hunks.
    fn splittable_change(&self, cx: &App) -> Option<(HunkUse, FileKey)> {
        let request = self.request()?;
        let diff = self.text_diff()?;
        let exact =
            self.options.whitespace == Whitespace::Exact && !self.options.ignore_blank_lines;
        if !diff.splittable || !exact {
            return None;
        }
        let key = FileKey::new(request.repo, request.path.clone());
        let changes = self.changes.read(cx);
        let change = changes.change(&key);
        let head = change.and_then(|change| change.head.map(|version| version.id));
        // Hunks are unstaged or go into a commit only when the comparison starts from
        // `HEAD`, as a stash or an old commit compared with the working tree doesn't.
        let from_head = match &request.old {
            Source::Head => true,
            Source::Empty => head.is_none(),
            Source::Blob(id) => head == Some(*id),
            Source::Index | Source::Worktree => false,
        };
        match (&request.old, &request.new) {
            (Source::Index, Source::Worktree) => Some((HunkUse::Stage, key)),
            (_, Source::Index) if from_head => Some((HunkUse::Unstage, key)),
            (_, Source::Worktree)
                if from_head && change.is_some() && !changes.is_merging(key.repo) =>
            {
                Some((HunkUse::Commit { head }, key))
            }
            _ => None,
        }
    }

    /// Whether each hunk goes into the next commit, while the view shows a change that can
    /// be committed in parts.
    pub fn included_hunks(&self, cx: &App) -> Option<Vec<bool>> {
        let (HunkUse::Commit { .. }, key) = self.splittable_change(cx)? else {
            return None;
        };
        let diff = self.text_diff()?;
        let changes = self.changes.read(cx);
        let inclusion = changes.inclusion(&key);
        let left_out = changes.left_out_hunks(&key);
        Some(
            diff.keys
                .iter()
                .map(|hunk| match inclusion {
                    Inclusion::Whole => true,
                    Inclusion::Excluded => false,
                    Inclusion::Partial => !left_out.contains(hunk),
                })
                .collect(),
        )
    }

    /// Puts hunk `hunk` into the next commit or takes it out; stages or unstages it when the
    /// view compares the index.
    pub fn toggle_hunk(&mut self, hunk: u32, cx: &mut Context<Self>) {
        let Some((using, key)) = self.splittable_change(cx) else {
            return;
        };
        let Some(keys) = self.text_diff().map(|diff| diff.keys.clone()) else {
            return;
        };
        let Some(hunk_key) = keys.get(hunk as usize).copied() else {
            return;
        };
        match using {
            HunkUse::Commit { .. } => {
                let Some(included) = self.included_hunks(cx) else {
                    return;
                };
                let include = !included[hunk as usize];
                self.changes.update(cx, |changes, cx| {
                    changes.set_hunk_included(&key, hunk_key, include, &keys, cx)
                });
            }
            HunkUse::Stage | HunkUse::Unstage => {
                let (title, stage) = match using {
                    HunkUse::Stage => (t().stage_hunk, true),
                    _ => (t().unstage_hunk, false),
                };
                let FileKey { repo, path } = key;
                self.project.update(cx, |project, cx| {
                    project.run_operation(
                        title,
                        move |context| {
                            if stage {
                                crate::changes::actions::stage_hunk(context, repo, &path, hunk_key)
                            } else {
                                crate::changes::actions::unstage_hunk(
                                    context, repo, &path, hunk_key,
                                )
                            }
                        },
                        cx,
                    );
                });
            }
        }
    }

    /// Rolls hunk `hunk` back in the working tree file, leaving the other hunks.
    pub fn revert_hunk(&mut self, hunk: u32, cx: &mut Context<Self>) {
        let Some((using, key)) = self.splittable_change(cx) else {
            return;
        };
        let Some(hunk_key) = self
            .text_diff()
            .and_then(|diff| diff.keys.get(hunk as usize).copied())
        else {
            return;
        };
        let base = match using {
            HunkUse::Commit { head } => head,
            HunkUse::Stage => {
                let Some(repo) = self.project.read(cx).repos().get(key.repo) else {
                    return;
                };
                match vcs::content::index_blob(&repo.repo.gix(), &key.path) {
                    Ok(index) => index,
                    Err(error) => {
                        cx.emit(DiffViewEvent::Failed {
                            title: t().revert_change.into(),
                            error: format!("{error:#}"),
                        });
                        return;
                    }
                }
            }
            HunkUse::Unstage => return,
        };
        let Some(repo) = self
            .project
            .read(cx)
            .repos()
            .get(key.repo)
            .map(|state| state.repo.clone())
        else {
            return;
        };
        let path = key.path.clone();
        let revert = cx.background_spawn(async move {
            crate::changes::actions::revert_hunk(&repo, &path, base, hunk_key)
        });
        cx.spawn(async move |this, cx| {
            let result = revert.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.project
                        .update(cx, |project, cx| project.refresh_changes(cx));
                    this.reload(cx);
                }
                Err(error) => cx.emit(DiffViewEvent::Failed {
                    title: t().revert_change.into(),
                    error: format!("{error:#}"),
                }),
            })
            .ok();
        })
        .detach();
    }

    fn controls(&self, cx: &mut Context<Self>) -> Option<HunkControls> {
        let (using, _) = self.splittable_change(cx)?;
        let choice = match using {
            HunkUse::Commit { .. } => HunkChoice::Include(self.included_hunks(cx)?),
            HunkUse::Stage => HunkChoice::Stage,
            HunkUse::Unstage => HunkChoice::Unstage,
        };
        let hover = cx.entity().downgrade();
        let press = hover.clone();
        let release = hover.clone();
        Some(HunkControls {
            choice,
            can_revert: using != HunkUse::Unstage,
            hovered: self.hovered_control,
            pressed: self.pressed_control,
            on_hover: Rc::new(move |control, _, cx| {
                hover
                    .update(cx, |this, cx| this.hover_control(control, cx))
                    .ok();
            }),
            on_press: Rc::new(move |control, _, cx| {
                press
                    .update(cx, |this, cx| this.press_control(control, cx))
                    .ok();
            }),
            on_release: Rc::new(move |control, _, cx| {
                release
                    .update(cx, |this, cx| this.release_control(control, cx))
                    .ok();
            }),
            placed: self.placed_controls.clone(),
        })
    }

    /// Lights up `control` under the pointer, and shows its tooltip once the pointer rests
    /// there.
    fn hover_control(&mut self, control: Option<Target>, cx: &mut Context<Self>) {
        if self.hovered_control == control {
            return;
        }
        self.hovered_control = control;
        self.control_tip = false;
        self._control_tip_delay = control.map(|_| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(CONTROL_TIP_DELAY).await;
                this.update(cx, |this, cx| {
                    this.control_tip = this.pressed_control.is_none();
                    cx.notify();
                })
                .ok();
            })
        });
        cx.notify();
    }

    /// Holds `control` down until the button comes up; pressing hides the tooltip.
    fn press_control(&mut self, control: Option<Target>, cx: &mut Context<Self>) {
        self.pressed_control = control;
        self.control_tip = false;
        self._control_tip_delay = None;
        cx.notify();
    }

    /// Lets go of the control held down: it acts when the button comes up on it, over
    /// `under_pointer`, and does nothing once the pointer slid off it.
    fn release_control(&mut self, under_pointer: Option<Target>, cx: &mut Context<Self>) {
        let Some(pressed) = self.pressed_control.take() else {
            return;
        };
        cx.notify();
        if under_pointer != Some(pressed) {
            return;
        }
        match pressed {
            Target::Include(hunk) => self.toggle_hunk(hunk, cx),
            Target::Revert(hunk) => self.revert_hunk(hunk, cx),
            Target::Fold(_) => {}
        }
    }

    /// The control of a change under the pointer.
    pub fn hovered_control(&self) -> Option<Target> {
        self.hovered_control
    }

    /// Where `control` was laid out last, while it is in view.
    pub fn control_bounds(&self, control: Target) -> Option<Bounds<Pixels>> {
        self.placed_controls
            .borrow()
            .iter()
            .find(|(placed, _)| *placed == control)
            .map(|(_, bounds)| *bounds)
    }

    /// What the tooltip of `control` says, and the keys that do the same.
    fn control_tip_text(
        &self,
        control: Target,
        cx: &App,
    ) -> Option<(SharedString, Option<SharedString>)> {
        let (using, _) = self.splittable_change(cx)?;
        let text = match (control, using) {
            (Target::Revert(_), _) => {
                return Some((t().revert_change.into(), Some(REVERT_KEYS.into())));
            }
            (Target::Include(hunk), HunkUse::Commit { .. }) => {
                if self.included_hunks(cx)?.get(hunk as usize).copied()? {
                    t().exclude_change
                } else {
                    t().include_change
                }
            }
            (Target::Include(_), HunkUse::Stage) => t().stage_hunk,
            (Target::Include(_), HunkUse::Unstage) => t().unstage_hunk,
            (Target::Fold(_), _) => return None,
        };
        Some((text.into(), None))
    }

    /// The tooltip of the control under the pointer, once it shows, under the control.
    fn render_control_tip(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let control = self.hovered_control.filter(|_| self.control_tip)?;
        let bounds = self.control_bounds(control)?;
        let (text, keys) = self.control_tip_text(control, cx)?;
        Some(deferred(
            anchored()
                .position(point(bounds.left(), bounds.bottom() + px(4.)))
                .snap_to_window()
                .child(
                    ui::tooltip_label(text, keys, cx)
                        .debug_selector(|| "diff-control-tip".to_owned()),
                ),
        ))
    }

    /// The change the text cursor is in, or the one last moved to.
    fn change_at_cursor(&self) -> Option<u32> {
        let at_cursor = self.selection.and_then(|selection| {
            let row = selection.range.head.row;
            match selection.pane {
                Pane::Old | Pane::New => {
                    match self.layout.row_content(selection.pane.is_old(), row) {
                        Some(RowContent::Line { changed, .. }) => changed,
                        _ => None,
                    }
                }
                Pane::Unified => match self.unified.get(row as usize) {
                    Some(UnifiedRow::Removed { hunk, .. } | UnifiedRow::Added { hunk, .. }) => {
                        Some(*hunk)
                    }
                    _ => None,
                },
            }
        });
        at_cursor.or(self.current)
    }

    fn revert_change(&mut self, _: &RevertChange, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(hunk) = self.change_at_cursor() {
            self.revert_hunk(hunk, cx);
        }
    }

    pub fn next_difference(&mut self, _: &NextDifference, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.hunk_count();
        if count == 0 {
            return;
        }
        match self.current {
            Some(hunk) if hunk + 1 < count => self.go_to(hunk + 1, cx),
            Some(_) if self.index + 1 < self.requests.len() => self.step_file(1, cx),
            None => self.go_to(0, cx),
            _ => {}
        }
    }

    pub fn previous_difference(
        &mut self,
        _: &PreviousDifference,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.hunk_count();
        if count == 0 {
            return;
        }
        match self.current {
            Some(hunk) if hunk > 0 => self.go_to(hunk - 1, cx),
            Some(_) if self.index > 0 => self.step_file(-1, cx),
            None => self.go_to(count - 1, cx),
            _ => {}
        }
    }

    fn step_file(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = self.index as isize + delta;
        if next < 0 || next as usize >= self.requests.len() {
            return;
        }
        self.index = next as usize;
        cx.emit(DiffViewEvent::FileChanged(self.index));
        self.load(cx);
    }

    fn open_whitespace_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let options = self.options;
        let menu = Menu::build(window, cx, |mut menu| {
            for (label, whitespace, blank) in [
                (t().whitespace_exact, Whitespace::Exact, false),
                (t().whitespace_trim, Whitespace::Trim, false),
                (t().whitespace_ignore, Whitespace::Ignore, false),
                (t().whitespace_ignore_lines, Whitespace::Ignore, true),
            ] {
                let view = view.clone();
                let checked =
                    options.whitespace == whitespace && options.ignore_blank_lines == blank;
                menu = menu.toggle(label, checked, move |_, cx| {
                    view.update(cx, |this, cx| {
                        this.set_options(
                            DiffOptions {
                                whitespace,
                                ignore_blank_lines: blank,
                                ..this.options
                            },
                            cx,
                        )
                    })
                });
            }
            let words = view.clone();
            let collapse = view.clone();
            menu.separator()
                .toggle(t().highlight_words, options.words, move |_, cx| {
                    words.update(cx, |this, cx| {
                        let options = DiffOptions {
                            words: !this.options.words,
                            ..this.options
                        };
                        this.set_options(options, cx)
                    })
                })
                .toggle(t().collapse_unchanged, self.collapse, move |_, cx| {
                    collapse.update(cx, |this, cx| this.toggle_collapse(cx))
                })
        });
        self.popup = Some(Popup::at(
            menu,
            position,
            |this: &mut DiffView| &mut this.popup,
            window,
            cx,
        ));
        cx.notify();
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let count = self.hunk_count();
        let summary = match &self.state {
            State::Text { diff, .. } if diff.hunks.is_empty() => t().no_differences.to_owned(),
            State::Text { .. } => fill(t().differences_count, &[("count", &count)]),
            _ => String::new(),
        };
        let files = self.requests.len();
        let index = self.index;
        let mode = self.mode;
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .px(px(8.))
            .gap(px(2.))
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("previous-difference")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowUp)
                    .tooltip(t().previous_difference)
                    .shortcut("⇧F7")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.previous_difference(&PreviousDifference, window, cx)
                    })),
            )
            .child(
                Button::new("next-difference")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowDown)
                    .tooltip(t().next_difference)
                    .shortcut("F7")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.next_difference(&NextDifference, window, cx)
                    })),
            )
            .when(files > 1, |this| {
                this.child(div().w(px(1.)).h(px(16.)).mx(px(6.)).bg(theme.border))
                    .child(
                        Button::new("previous-file")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .tooltip(t().previous_file)
                            .disabled(index == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.step_file(-1, cx))),
                    )
                    .child(
                        div()
                            .px(px(4.))
                            .text_size(px(12.))
                            .text_color(theme.accent_text)
                            .child(fill(
                                t().file_position,
                                &[("index", &(index + 1)), ("count", &files)],
                            )),
                    )
                    .child(
                        Button::new("next-file")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowRight)
                            .tooltip(t().next_file)
                            .disabled(index + 1 >= files)
                            .on_click(cx.listener(|this, _, _, cx| this.step_file(1, cx))),
                    )
            })
            .child(div().flex_1())
            .child(
                div()
                    .px(px(6.))
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(summary),
            )
            .child(
                Button::new("side-by-side")
                    .ghost()
                    .small()
                    .icon(IconName::Columns2)
                    .selected(mode == DiffMode::SideBySide)
                    .tooltip(t().side_by_side)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_mode(DiffMode::SideBySide, cx)),
                    ),
            )
            .child(
                Button::new("unified")
                    .ghost()
                    .small()
                    .icon(IconName::Rows2)
                    .selected(mode == DiffMode::Unified)
                    .tooltip(t().unified_view)
                    .on_click(cx.listener(|this, _, _, cx| this.set_mode(DiffMode::Unified, cx))),
            )
            .child(
                Button::new("diff-settings")
                    .ghost()
                    .small()
                    .icon(IconName::Settings2)
                    .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                        this.open_whitespace_menu(event.position(), window, cx)
                    })),
            )
    }

    fn render_header(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let request = self.requests.get(self.index);
        let side = |label: SharedString, path: String, exists: bool| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .child(
                    div()
                        .flex_none()
                        .font_family(theme.mono_font.clone())
                        .text_color(theme.text_secondary)
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(if exists {
                            theme.text_muted
                        } else {
                            theme.text_disabled
                        })
                        .child(if exists {
                            path
                        } else {
                            format!("{path}（{}）", t().no_file)
                        }),
                )
        };
        let content = match (request, self.mode) {
            (Some(request), DiffMode::SideBySide) => div()
                .flex()
                .w_full()
                .child(side(
                    request.old_label.clone(),
                    request.old_path.clone(),
                    request.old != model::Source::Empty,
                ))
                .child(div().w(px(1.)).h_full().bg(theme.border))
                .child(side(
                    request.new_label.clone(),
                    request.path.clone(),
                    request.new != model::Source::Empty,
                ))
                .into_any_element(),
            (Some(request), DiffMode::Unified) => side(
                format!("{} → {}", request.old_label, request.new_label).into(),
                request.path.clone(),
                true,
            )
            .into_any_element(),
            (None, _) => div().into_any_element(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .text_size(px(12.))
            .border_b_1()
            .border_color(theme.border)
            .child(content)
    }

    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let placeholder = |text: String| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_color(theme.text_muted)
                .child(text)
                .into_any_element()
        };
        let (diff, longest) = match &self.state {
            State::Empty => return placeholder(t().select_file.to_owned()),
            State::Loading => return placeholder(t().loading.to_owned()),
            State::Failed(error) => return placeholder(error.clone()),
            State::Binary { old_size, new_size } => {
                return placeholder(fill(
                    t().binary_file,
                    &[("old", old_size), ("new", new_size)],
                ));
            }
            State::Text { diff, longest } => (diff.clone(), *longest),
        };
        let rows = match self.mode {
            DiffMode::SideBySide => self.layout.shared_rows,
            DiffMode::Unified => self.unified.len() as u32,
        };
        let controls = self.controls(cx);
        let content = paint::content_size(
            &diff,
            rows,
            longest,
            self.mode,
            controls.is_some(),
            &theme,
            window,
        );
        let layout = self.layout.clone();
        let unified = self.unified.clone();
        let mode = self.mode;
        let current = self.current;
        let scroll = self.scroll.clone();
        let view = cx.entity().downgrade();
        let on_fold: paint::FoldHandler = Rc::new(move |segment, _, cx| {
            view.update(cx, |this, cx| this.expand_fold(segment, cx))
                .ok();
        });
        let view = cx.entity().downgrade();
        let on_select: paint::SelectHandler = Rc::new(move |event, _, cx| {
            view.update(cx, |this, cx| this.select(event, cx)).ok();
        });
        let selection = self.selection;
        let selecting = self.selecting;
        let scrollbar = ui::vertical_scrollbar("diff-scrollbar", &self.scroll, window, cx);
        let horizontal = ui::horizontal_scrollbar("diff-scrollbar-x", &self.scroll, window, cx);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("diff-scroll")
                    .size_full()
                    .flex()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex_none()
                            .w(relative(content.share))
                            .h(content.height),
                    )
                    .child(div().flex_none().w(content.width).h(content.height)),
            )
            .child(
                canvas(
                    move |bounds, window, _| {
                        let offset = scroll.offset();
                        let input = PaintInput {
                            diff,
                            layout,
                            unified,
                            mode,
                            scroll: point(-offset.x, -offset.y),
                            theme,
                            current,
                            on_fold,
                            controls,
                            selection,
                            selecting,
                            on_select,
                        };
                        let text_hitboxes = paint::text_hitboxes(bounds, &input, window);
                        let hitboxes = paint::hitboxes(bounds, &input, window);
                        (input, hitboxes, text_hitboxes)
                    },
                    move |bounds, (input, hitboxes, text_hitboxes), window, cx| {
                        paint::paint(bounds, input, hitboxes, text_hitboxes, window, cx)
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(scrollbar)
            .child(horizontal)
            .into_any_element()
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("DiffView");
        let toolbar = self.render_toolbar(cx);
        let header = self.render_header(cx);
        let body = self.render_body(window, cx);
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::revert_change))
            .on_action(cx.listener(Self::next_difference))
            .on_action(cx.listener(Self::previous_difference))
            .on_action(cx.listener(|this, _: &NextFile, _, cx| this.step_file(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousFile, _, cx| this.step_file(-1, cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .text_color(theme.text)
            .child(toolbar)
            .child(header)
            .child(body)
            .children(self.render_control_tip(cx))
            .children(self.popup.as_ref().map(|popup| popup.render()))
    }
}

/// A view of one comparison, for a window or a tab.
pub fn open(
    project: &Entity<Project>,
    requests: Vec<DiffRequest>,
    index: usize,
    cx: &mut App,
) -> Entity<DiffView> {
    cx.new(|cx| {
        let mut view = DiffView::new(project.clone(), cx);
        view.show(requests, index, cx);
        view
    })
}

/// A short title for a comparison: the file name.
pub fn title_of(request: &DiffRequest) -> SharedString {
    request
        .path
        .rsplit('/')
        .next()
        .unwrap_or(&request.path)
        .to_owned()
        .into()
}
