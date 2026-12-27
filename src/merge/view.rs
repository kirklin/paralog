use std::ops::Range;

use gpui::{
    App, AppContext as _, Bounds, Context, DispatchPhase, Entity, EventEmitter, FocusHandle,
    Focusable, Font, Hitbox, HitboxBehavior, Hsla, IntoElement, MouseButton, MouseDownEvent,
    Pixels, Point, Render, ScrollEvent, ShapedLine, SharedString, Subscription, Task, TextAlign,
    TextRun, WeakEntity, Window, canvas, div, fill, point, prelude::*, px, size,
};
use syntax::{Language, Span};
use ui::{ActiveTheme, Button, IconName, Theme};

use super::{
    MergeChange, SideState, Versions, applied_text, follow_edit, settle, start, take_whole,
};
use crate::diff::paint::{band, columns, expand_tabs, paint_icon, styled_runs};
use crate::editor::{CodeEditor, CodeEditorEvent, LineMark};
use crate::format::short_hash;
use crate::i18n::{fill as fill_text, t};
use crate::project::Project;

const DIVIDER_WIDTH: Pixels = px(44.);
const BUTTON_SIZE: Pixels = px(16.);
/// The line numbers of a side.
const SIDE_GUTTER: Pixels = px(44.);
/// Between the line numbers of a side and its text.
const SIDE_TEXT_PADDING: Pixels = px(6.);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeViewEvent {
    /// The user asked to keep `text` as the merged file, with `unresolved` conflicts left.
    Save {
        text: String,
        unresolved: usize,
    },
    Cancel,
}

/// Lines of one version, colored, for a side pane.
struct SideText {
    text: String,
    lines: Vec<Range<usize>>,
    spans: Vec<Vec<Span>>,
}

impl SideText {
    fn new(text: &str, language: Option<Language>) -> Self {
        Self {
            text: text.to_owned(),
            lines: syntax::line_ranges(text),
            spans: language
                .map(|language| syntax::highlight_lines(language, text))
                .unwrap_or_default(),
        }
    }

    /// The most columns any line takes.
    fn widest(&self) -> usize {
        self.lines
            .iter()
            .map(|line| columns(&self.text[line.clone()]))
            .max()
            .unwrap_or(0)
    }
}

struct Ready {
    versions: Versions,
    changes: Vec<MergeChange>,
    editor: Entity<CodeEditor>,
    ours: SideText,
    theirs: SideText,
    /// Edits of the result made here, which move the changes without counting as by hand.
    quiet_edits: usize,
    /// Edits of the result that replaced it whole, after which the changes were placed anew.
    skipped_edits: usize,
    current: Option<usize>,
    _subscription: Subscription,
}

enum State {
    Loading,
    Failed(SharedString),
    Ready(Box<Ready>),
}

/// Puts the two sides of a conflicted file together: theirs and ours beside a result that
/// takes either, both, or what is typed into it.
pub struct MergeView {
    repo: usize,
    path: String,
    language: Option<Language>,
    labels: (SharedString, SharedString),
    state: State,
    focus_handle: FocusHandle,
    _load: Option<Task<()>>,
}

impl EventEmitter<MergeViewEvent> for MergeView {}

impl Focusable for MergeView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.state {
            State::Ready(ready) => ready.editor.focus_handle(cx),
            _ => self.focus_handle.clone(),
        }
    }
}

/// Names the commit `id` of `repo` by its short hash and subject.
fn commit_label(repo: &vcs::Repo, id: vcs::ObjectId) -> SharedString {
    let subject = vcs::history::details(&repo.gix(), id)
        .map(|details| details.subject().to_owned())
        .expect("the commits of a stopped operation can be read");
    format!("{} {subject}", short_hash(&id, 8)).into()
}

impl MergeView {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = project.read(cx).repos()[repo].clone();
        let ours_label: SharedString = match state.refs.head.branch() {
            Some(branch) => branch.to_owned().into(),
            None => state
                .refs
                .head
                .target()
                .map(|id| commit_label(&state.repo, id))
                .unwrap_or_else(|| "HEAD".into()),
        };
        let theirs_label = vcs::merge::incoming_commit(&state.repo.gix())
            .expect("the state of the stopped operation can be read")
            .map(|id| commit_label(&state.repo, id))
            .unwrap_or_default();
        let read_path = path.clone();
        let read =
            cx.background_spawn(async move { super::read_versions(&state.repo, &read_path) });
        let load = cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(Some(versions)) => this.show(versions, window, cx),
                Ok(None) => {
                    this.state = State::Failed(t().merge_not_text.into());
                    cx.notify();
                }
                Err(error) => {
                    this.state = State::Failed(format!("{error:#}").into());
                    cx.notify();
                }
            })
            .ok();
        });
        Self {
            repo,
            language: Language::for_path(&path),
            path,
            labels: (ours_label, theirs_label),
            state: State::Loading,
            focus_handle: cx.focus_handle(),
            _load: Some(load),
        }
    }

    pub fn repo(&self) -> usize {
        self.repo
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    pub fn failure(&self) -> Option<&SharedString> {
        match &self.state {
            State::Failed(error) => Some(error),
            _ => None,
        }
    }

    pub fn changes(&self) -> &[MergeChange] {
        match &self.state {
            State::Ready(ready) => &ready.changes,
            _ => &[],
        }
    }

    pub fn editor(&self) -> Option<&Entity<CodeEditor>> {
        match &self.state {
            State::Ready(ready) => Some(&ready.editor),
            _ => None,
        }
    }

    /// How many conflicts wait for a choice.
    pub fn unresolved(&self) -> usize {
        self.changes()
            .iter()
            .filter(|change| change.is_conflict() && !change.is_resolved())
            .count()
    }

    fn show(&mut self, versions: Versions, window: &mut Window, cx: &mut Context<Self>) {
        let (text, changes) = start(&versions);
        let language = self.language;
        let editor = cx.new(|cx| CodeEditor::new(text, language, window, cx));
        let subscription = cx.subscribe(&editor, |this, _, event: &CodeEditorEvent, cx| {
            let CodeEditorEvent::Edited { old, new_len } = event else {
                return;
            };
            if let State::Ready(ready) = &mut this.state {
                if ready.skipped_edits > 0 {
                    ready.skipped_edits -= 1;
                } else if ready.quiet_edits > 0 {
                    ready.quiet_edits -= 1;
                    follow_edit(&mut ready.changes, old.clone(), *new_len, false);
                } else {
                    follow_edit(&mut ready.changes, old.clone(), *new_len, true);
                }
            }
            this.update_marks(cx);
        });
        let current = changes
            .iter()
            .position(|change| change.is_conflict() && !change.is_resolved());
        let ours = SideText::new(&versions.ours, language);
        let theirs = SideText::new(&versions.theirs, language);
        let widest = ours.widest().max(theirs.widest());
        editor.update(cx, |editor, cx| {
            editor.scroll_with(SIDE_GUTTER + SIDE_TEXT_PADDING, widest, cx)
        });
        self.state = State::Ready(Box::new(Ready {
            ours,
            theirs,
            versions,
            changes,
            editor: editor.clone(),
            quiet_edits: 0,
            skipped_edits: 0,
            current,
            _subscription: subscription,
        }));
        self.update_marks(cx);
        if let Some(current) = current {
            self.reveal(current, cx);
        }
        window.focus(&editor.focus_handle(cx), cx);
        cx.notify();
    }

    /// Lines of the result change `change` occupies.
    fn result_lines(editor: &CodeEditor, change: &MergeChange) -> Range<u32> {
        let range = &change.result;
        let start = editor.line_of(range.start) as u32;
        if range.is_empty() {
            return start..start;
        }
        let end = editor.line_of(range.end - 1) as u32 + 1;
        start..end
    }

    fn update_marks(&mut self, cx: &mut Context<Self>) {
        let State::Ready(ready) = &self.state else {
            return;
        };
        let theme = cx.theme().clone();
        let marks: Vec<LineMark> = {
            let editor = ready.editor.read(cx);
            ready
                .changes
                .iter()
                .map(|change| LineMark {
                    lines: Self::result_lines(editor, change),
                    background: change_color(change, true, &theme),
                })
                .collect()
        };
        ready
            .editor
            .update(cx, |editor, cx| editor.set_marks(marks, cx));
        cx.notify();
    }

    fn reveal(&mut self, index: usize, cx: &mut Context<Self>) {
        let State::Ready(ready) = &mut self.state else {
            return;
        };
        ready.current = Some(index);
        let start = ready.changes[index].result.start;
        ready.editor.update(cx, |editor, cx| {
            let line = editor.line_of(start);
            editor.reveal_line(line, cx);
            editor.move_caret(start, cx);
        });
        cx.notify();
    }

    /// Goes to the next conflict waiting for a choice, after (or before) the current one.
    pub fn go_to_conflict(&mut self, forward: bool, cx: &mut Context<Self>) {
        let State::Ready(ready) = &self.state else {
            return;
        };
        let waiting: Vec<usize> = ready
            .changes
            .iter()
            .enumerate()
            .filter(|(_, change)| change.is_conflict() && !change.is_resolved())
            .map(|(index, _)| index)
            .collect();
        let current = ready.current;
        let next = if forward {
            waiting
                .iter()
                .find(|index| current.is_none_or(|current| **index > current))
                .or(waiting.first())
        } else {
            waiting
                .iter()
                .rev()
                .find(|index| current.is_none_or(|current| **index < current))
                .or(waiting.last())
        };
        if let Some(next) = next.copied() {
            self.reveal(next, cx);
        }
    }

    /// Puts our (or their) side of change `index` into the result, after the other side when
    /// that went in first.
    pub fn apply(&mut self, index: usize, ours: bool, cx: &mut Context<Self>) {
        let State::Ready(ready) = &mut self.state else {
            return;
        };
        let change = &ready.changes[index];
        if change.edited || change.side(ours) != SideState::Pending {
            return;
        }
        let result = ready.editor.read(cx).text().to_owned();
        let text = applied_text(&ready.versions, &ready.changes, index, ours, &result);
        let range = change.result.clone();
        settle(&mut ready.changes, index, ours, SideState::Applied);
        ready.quiet_edits += 1;
        ready
            .editor
            .update(cx, |editor, cx| editor.replace(range, &text, cx));
        ready.current = Some(index);
        cx.notify();
    }

    /// Sets our (or their) side of change `index` aside.
    pub fn ignore(&mut self, index: usize, ours: bool, cx: &mut Context<Self>) {
        let State::Ready(ready) = &mut self.state else {
            return;
        };
        if ready.changes[index].side(ours) != SideState::Pending {
            return;
        }
        settle(&mut ready.changes, index, ours, SideState::Ignored);
        self.update_marks(cx);
    }

    /// Makes the result our (or their) whole version.
    pub fn accept_whole(&mut self, ours: bool, cx: &mut Context<Self>) {
        let State::Ready(ready) = &mut self.state else {
            return;
        };
        let text = take_whole(&ready.versions, &mut ready.changes, ours);
        let length = ready.editor.read(cx).text().len();
        ready.skipped_edits += 1;
        ready
            .editor
            .update(cx, |editor, cx| editor.replace(0..length, &text, cx));
        self.update_marks(cx);
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let State::Ready(ready) = &self.state else {
            return;
        };
        let text = ready.editor.read(cx).text().to_owned();
        let unresolved = self.unresolved();
        cx.emit(MergeViewEvent::Save { text, unresolved });
    }

    /// The result between two places for the sides, which one layer draws after the result
    /// has laid out, so they follow where it scrolled this very frame.
    fn render_body(&self, ready: &Ready, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let paint_view = view.clone();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .child(div().flex_1().min_w_0())
            .child(div().flex_none().w(DIVIDER_WIDTH))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(ready.editor.clone()),
            )
            .child(div().flex_none().w(DIVIDER_WIDTH))
            .child(div().flex_1().min_w_0())
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let [ours, ours_divider, theirs_divider, theirs] = regions(bounds);
                        Overlay {
                            ours: prepaint_side(&view, true, ours, window, cx),
                            ours_divider: prepaint_divider(&view, true, ours_divider, window, cx),
                            theirs_divider: prepaint_divider(
                                &view,
                                false,
                                theirs_divider,
                                window,
                                cx,
                            ),
                            theirs: prepaint_side(&view, false, theirs, window, cx),
                        }
                    },
                    move |bounds, overlay, window, cx| {
                        let [ours, ours_divider, theirs_divider, theirs] = regions(bounds);
                        paint_side(ours, overlay.ours, window, cx);
                        paint_divider(&paint_view, ours_divider, overlay.ours_divider, window, cx);
                        paint_divider(
                            &paint_view,
                            theirs_divider,
                            overlay.theirs_divider,
                            window,
                            cx,
                        );
                        paint_side(theirs, overlay.theirs, window, cx);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

/// What the layer over the body draws: both sides and the dividers beside the result.
struct Overlay {
    ours: Option<SideLayout>,
    ours_divider: Option<DividerLayout>,
    theirs_divider: Option<DividerLayout>,
    theirs: Option<SideLayout>,
}

/// Where ours, its divider, their divider and theirs sit in the body, which gives the three
/// texts equal widths around the result.
fn regions(bounds: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {
    let pane = (bounds.size.width - DIVIDER_WIDTH * 2.) / 3.;
    let height = bounds.size.height;
    let at = |x: Pixels, width: Pixels| {
        Bounds::new(
            point(bounds.origin.x + x, bounds.origin.y),
            size(width, height),
        )
    };
    [
        at(px(0.), pane),
        at(pane, DIVIDER_WIDTH),
        at(pane * 2. + DIVIDER_WIDTH, DIVIDER_WIDTH),
        at(pane * 2. + DIVIDER_WIDTH * 2., pane),
    ]
}

/// The background of change `change` in the result, or on a side.
fn change_color(change: &MergeChange, in_result: bool, theme: &Theme) -> Hsla {
    if change.is_conflict() && !change.is_resolved() {
        theme.danger_soft
    } else if change.is_conflict() || in_result {
        theme.accent_soft
    } else {
        theme.success_soft
    }
}

/// Where each version's line sits beside the result, kept in step at every change.
struct Alignment {
    /// For each change: its lines in the result, in ours and in theirs.
    anchors: Vec<(Range<u32>, Range<u32>, Range<u32>)>,
    result_lines: u32,
    ours_lines: u32,
    theirs_lines: u32,
}

impl Alignment {
    fn of(ready: &Ready, cx: &App) -> Self {
        let editor = ready.editor.read(cx);
        // The sides count lines as Git does, with no empty line after a final line break.
        let trailing = usize::from(editor.text().ends_with('\n'));
        Self {
            anchors: ready
                .changes
                .iter()
                .map(|change| {
                    (
                        MergeView::result_lines(editor, change),
                        change.change.ours.clone(),
                        change.change.theirs.clone(),
                    )
                })
                .collect(),
            result_lines: (editor.line_count() - trailing) as u32,
            ours_lines: ready.ours.lines.len() as u32,
            theirs_lines: ready.theirs.lines.len() as u32,
        }
    }

    /// The line of a side, ours or theirs, beside fractional line `line` of the result.
    fn side_line(&self, ours: bool, line: f32) -> f32 {
        let mut points = vec![(0., 0.)];
        for (result, ours_range, theirs_range) in &self.anchors {
            let side = if ours { ours_range } else { theirs_range };
            points.push((result.start as f32, side.start as f32));
            points.push((result.end as f32, side.end as f32));
        }
        let total = if ours {
            self.ours_lines
        } else {
            self.theirs_lines
        };
        points.push((self.result_lines as f32, total as f32));
        for pair in points.windows(2) {
            let ((r0, s0), (r1, s1)) = (pair[0], pair[1]);
            if line >= r0 && line <= r1 {
                if (r1 - r0).abs() < f32::EPSILON {
                    return s1;
                }
                return s0 + (line - r0) * (s1 - s0) / (r1 - r0);
            }
        }
        let (r, s) = points[points.len() - 1];
        s + (line - r)
    }
}

/// How far the result is scrolled across and down.
fn result_scroll(ready: &Ready, cx: &App) -> Point<Pixels> {
    let offset = ready.editor.read(cx).scroll_handle().offset();
    point(-offset.x, -offset.y)
}

/// How far a side is scrolled down so that its lines sit beside the result's: the side's
/// line beside the result's top line goes at the top.
fn side_scroll(alignment: &Alignment, ours: bool, scroll: Pixels, line_height: Pixels) -> Pixels {
    alignment.side_line(ours, scroll / line_height) * line_height
}

struct SideLayout {
    lines: Vec<(Pixels, Option<Hsla>, ShapedLine, ShapedLine)>,
    /// How far the lines are scrolled across, as the result is.
    scroll_x: Pixels,
    hitbox: Hitbox,
    view: WeakEntity<MergeView>,
    background: Hsla,
    line_height: Pixels,
}

fn number_line(
    number: usize,
    font: &Font,
    font_size: Pixels,
    color: Hsla,
    window: &Window,
) -> ShapedLine {
    let label: SharedString = number.to_string().into();
    let run = TextRun {
        len: label.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(label, font_size, &[run], None)
}

fn prepaint_side(
    view: &WeakEntity<MergeView>,
    ours: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<SideLayout> {
    let view_entity = view.upgrade()?;
    let this = view_entity.read(cx);
    let State::Ready(ready) = &this.state else {
        return None;
    };
    let theme = cx.theme().clone();
    let font = gpui::font(theme.mono_font.clone());
    let line_height = theme.code_line_height;
    let side = if ours { &ready.ours } else { &ready.theirs };
    let alignment = Alignment::of(ready, cx);
    let scroll = result_scroll(ready, cx);
    let top = side_scroll(&alignment, ours, scroll.y, line_height);
    let first = (top / line_height).floor().max(0.) as usize;
    let last =
        (((top + bounds.size.height) / line_height).ceil().max(0.) as usize).min(side.lines.len());
    let mut lines = Vec::new();
    for line in first..last {
        let y = line_height * line as f32 - top;
        let background = ready.changes.iter().find_map(|change| {
            let range = if ours {
                &change.change.ours
            } else {
                &change.change.theirs
            };
            let changed = match change.change.kind {
                vcs::merge::ChangeKind::Ours => ours,
                vcs::merge::ChangeKind::Theirs => !ours,
                _ => true,
            };
            (changed && range.contains(&(line as u32))).then(|| change_color(change, false, &theme))
        });
        let text = &side.text[side.lines[line].clone()];
        let expanded = expand_tabs(text);
        let spans = side.spans.get(line).map(Vec::as_slice).unwrap_or(&[]);
        let runs = styled_runs(
            &expanded,
            spans,
            &[],
            &font,
            &theme,
            gpui::transparent_black(),
        );
        let shaped = window.text_system().shape_line(
            expanded.display.clone().into(),
            theme.code_font_size,
            &runs,
            None,
        );
        let number = number_line(
            line + 1,
            &font,
            theme.code_font_size,
            theme.line_number,
            window,
        );
        lines.push((y, background, shaped, number));
    }
    let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
    Some(SideLayout {
        lines,
        scroll_x: scroll.x,
        hitbox,
        view: view.clone(),
        background: theme.code_background,
        line_height,
    })
}

fn paint_side(
    bounds: Bounds<Pixels>,
    layout: Option<SideLayout>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(layout) = layout else {
        return;
    };
    let text_left = bounds.origin.x + SIDE_GUTTER;
    let text_area = Bounds::from_corners(point(text_left, bounds.origin.y), bounds.bottom_right());
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        window.paint_quad(fill(bounds, layout.background));
        for (y, background, shaped, number) in &layout.lines {
            let top = bounds.origin.y + *y;
            if let Some(background) = background {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x, top),
                        size(bounds.size.width, layout.line_height),
                    ),
                    *background,
                ));
            }
            number
                .paint(
                    point(text_left - px(10.) - number.width(), top),
                    layout.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            window.with_content_mask(Some(gpui::ContentMask { bounds: text_area }), |window| {
                shaped
                    .paint(
                        point(text_left + SIDE_TEXT_PADDING - layout.scroll_x, top),
                        layout.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            });
        }
    });
    let hitbox = layout.hitbox.clone();
    let view = layout.view.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
            scroll_result(&view, event, window, cx);
        }
    });
}

/// Scrolls the result, which the sides follow, by a wheel turned over a side: down or
/// across, whichever it turned further, as over the result itself.
fn scroll_result(
    view: &WeakEntity<MergeView>,
    event: &ScrollEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(view) = view.upgrade() else {
        return;
    };
    let State::Ready(ready) = &view.read(cx).state else {
        return;
    };
    let editor = ready.editor.clone();
    let line_height = cx.theme().code_line_height;
    let delta = event.delta.pixel_delta(line_height);
    editor.update(cx, |editor, cx| {
        let scroll = editor.scroll_handle();
        let offset = scroll.offset();
        let max = line_height * editor.line_count() as f32;
        let to = if delta.x.abs() > delta.y.abs() {
            let x = (offset.x + delta.x).clamp(-scroll.max_offset().x, px(0.));
            point(x, offset.y)
        } else {
            point(offset.x, (offset.y + delta.y).clamp(-max, px(0.)))
        };
        scroll.set_offset(to);
        cx.notify();
    });
    window.refresh();
}

/// A button of a divider: which change, which side, and whether it takes or sets aside.
struct DividerButton {
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    change: usize,
    apply: bool,
}

/// A span of a divider's edge, from top to bottom.
type Span2 = (Pixels, Pixels);

struct DividerLayout {
    /// The left edge's span, the right edge's span and the color between.
    bands: Vec<(Span2, Span2, Hsla)>,
    buttons: Vec<DividerButton>,
    ours: bool,
    theme: Theme,
}

fn prepaint_divider(
    view: &WeakEntity<MergeView>,
    ours: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<DividerLayout> {
    let view_entity = view.upgrade()?;
    let this = view_entity.read(cx);
    let State::Ready(ready) = &this.state else {
        return None;
    };
    let theme = cx.theme().clone();
    let line_height = theme.code_line_height;
    let alignment = Alignment::of(ready, cx);
    let scroll = result_scroll(ready, cx).y;
    let side_top = side_scroll(&alignment, ours, scroll, line_height);
    let top = bounds.origin.y;
    let mut bands = Vec::new();
    let mut buttons = Vec::new();
    for (index, (change, (result, ours_range, theirs_range))) in
        ready.changes.iter().zip(&alignment.anchors).enumerate()
    {
        let side = if ours { ours_range } else { theirs_range };
        let changed = match change.change.kind {
            vcs::merge::ChangeKind::Ours => ours,
            vcs::merge::ChangeKind::Theirs => !ours,
            _ => true,
        };
        if !changed {
            continue;
        }
        let side_span = (
            top + line_height * side.start as f32 - side_top,
            top + line_height * side.end as f32 - side_top,
        );
        let result_span = (
            top + line_height * result.start as f32 - scroll,
            top + line_height * result.end as f32 - scroll,
        );
        if side_span.1.max(result_span.1) < top || side_span.0.min(result_span.0) > bounds.bottom()
        {
            continue;
        }
        let color = change_color(change, false, &theme);
        // The band runs from the side's edge to the result's edge.
        if ours {
            bands.push((side_span, result_span, color));
        } else {
            bands.push((result_span, side_span, color));
        }
        if change.edited || change.side(ours) != SideState::Pending {
            continue;
        }
        let y = side_span.0 + px(2.);
        let (apply_x, ignore_x) = if ours {
            (bounds.origin.x + px(4.), bounds.origin.x + px(22.))
        } else {
            (bounds.right() - px(20.), bounds.right() - px(38.))
        };
        for (x, apply) in [(apply_x, true), (ignore_x, false)] {
            let area = Bounds::new(point(x, y), size(BUTTON_SIZE, BUTTON_SIZE));
            buttons.push(DividerButton {
                bounds: area,
                hitbox: window.insert_hitbox(area, HitboxBehavior::BlockMouse),
                change: index,
                apply,
            });
        }
    }
    Some(DividerLayout {
        bands,
        buttons,
        ours,
        theme,
    })
}

fn paint_divider(
    view: &WeakEntity<MergeView>,
    bounds: Bounds<Pixels>,
    layout: Option<DividerLayout>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(layout) = layout else {
        return;
    };
    let theme = &layout.theme;
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        window.paint_quad(fill(bounds, theme.panel));
        for (left, right, color) in &layout.bands {
            band(bounds, *left, *right, *color, window);
        }
        for button in &layout.buttons {
            let hovered = button.hitbox.is_hovered(window);
            if hovered {
                window.paint_quad(fill(button.bounds, theme.hover).corner_radii(px(4.)));
            }
            let icon = match (button.apply, layout.ours) {
                (true, true) => IconName::ChevronsRight,
                (true, false) => IconName::ChevronsLeft,
                (false, _) => IconName::X,
            };
            let color = if button.apply {
                theme.accent_text
            } else {
                theme.text_muted
            };
            paint_icon(icon, button.bounds, px(13.), color, window, cx);
            window.set_cursor_style(gpui::CursorStyle::PointingHand, &button.hitbox);
        }
    });
    let ours = layout.ours;
    for button in layout.buttons {
        let view = view.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && button.hitbox.is_hovered(window)
            {
                view.update(cx, |view, cx| {
                    if button.apply {
                        view.apply(button.change, ours, cx);
                    } else {
                        view.ignore(button.change, ours, cx);
                    }
                })
                .ok();
                cx.stop_propagation();
            }
        });
    }
}

impl Render for MergeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = match &self.state {
            State::Loading => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.text_muted)
                .child(t().loading)
                .into_any_element(),
            State::Failed(error) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_color(theme.danger_text)
                .child(error.clone())
                .into_any_element(),
            State::Ready(ready) => self.render_body(ready, cx).into_any_element(),
        };
        let unresolved = self.unresolved();
        let ready = self.is_ready();
        let title = |label: &'static str, detail: SharedString| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .child(
                    div()
                        .flex_none()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(label),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(detail),
                )
        };
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.panel)
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(40.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("merge-previous")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowUp)
                            .tooltip(t().previous_conflict)
                            .disabled(unresolved == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.go_to_conflict(false, cx))),
                    )
                    .child(
                        Button::new("merge-next")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowDown)
                            .tooltip(t().next_conflict)
                            .disabled(unresolved == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.go_to_conflict(true, cx))),
                    )
                    .child(
                        div()
                            .debug_selector(|| "merge-status".to_owned())
                            .text_color(if unresolved > 0 {
                                theme.danger_text
                            } else {
                                theme.success_text
                            })
                            .child(if unresolved > 0 {
                                fill_text(t().conflicts_left_count, &[("count", &unresolved)])
                            } else {
                                t().all_conflicts_resolved.to_owned()
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("merge-accept-yours")
                            .small()
                            .label(t().accept_yours)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.accept_whole(true, cx))),
                    )
                    .child(
                        Button::new("merge-accept-theirs")
                            .small()
                            .label(t().accept_theirs)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.accept_whole(false, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .h(px(30.))
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .text_color(theme.text_secondary)
                    .child(title(t().yours_version, self.labels.0.clone()))
                    .child(div().w(DIVIDER_WIDTH).flex_none())
                    .child(title(t().merge_result, SharedString::default()))
                    .child(div().w(DIVIDER_WIDTH).flex_none())
                    .child(title(t().theirs_version, self.labels.1.clone())),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .h(px(52.))
                    .px(px(16.))
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("merge-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(MergeViewEvent::Cancel))),
                    )
                    .child(
                        Button::new("merge-apply")
                            .primary()
                            .label(t().apply)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}
