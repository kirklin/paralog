use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, ContentMask, DispatchPhase, Font, Hitbox, HitboxBehavior, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, ScrollEvent,
    SharedString, TextAlign, TextRun, Window, fill, point, px, size,
};
use syntax::{Highlight, Span};
use ui::Theme;
use unicode_width::UnicodeWidthStr as _;

use super::model::{DiffLayout, RowContent, Segment, Side, TextDiff, UnifiedRow};
use super::selection::{DiffSelection, Pane, Rows};
use crate::i18n::{fill as fill_text, t};
use crate::text_selection::Place;

pub const DIVIDER_WIDTH: Pixels = px(48.);
/// The strip left of a single-column comparison that holds the controls of each hunk.
pub const CONTROLS_WIDTH: Pixels = px(48.);
/// The drawing of a hunk's box or arrow.
const CONTROL_SIZE: Pixels = px(14.);
/// The square around the drawing that answers the pointer.
const CONTROL_AREA: Pixels = px(20.);
/// Between a control and the edge of the strip it sits in.
const CONTROL_MARGIN: Pixels = px(3.);
const TAB_WIDTH: usize = 4;
const MAX_LINE_BYTES: usize = 2000;
/// Around the text of a line, between the line numbers and the edge.
const TEXT_PADDING: Pixels = px(10.);

/// The size of code text and the height of its lines, as the theme sets them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub font_size: Pixels,
    pub line_height: Pixels,
}

impl Metrics {
    pub fn of(theme: &Theme) -> Self {
        Self {
            font_size: theme.code_font_size,
            line_height: theme.code_line_height,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMode {
    SideBySide,
    Unified,
}

/// Called with the segment of a folded row, or the hunk of a control, the user clicked.
pub type FoldHandler = Rc<dyn Fn(u32, &mut Window, &mut App)>;

/// What the control beside each hunk does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HunkChoice {
    /// A box per hunk that tells whether the next commit takes it.
    Include(Vec<bool>),
    /// A button per hunk that puts it into the index.
    Stage,
    /// A button per hunk that takes it out of the index.
    Unstage,
}

/// Told the control of a hunk the pointer is on, or that it is on none.
pub type ControlHandler = Rc<dyn Fn(Option<Target>, &mut Window, &mut App)>;

/// Where each control of a hunk in view was laid out, filled as the comparison is laid out.
pub type PlacedControls = Rc<RefCell<Vec<(Target, Bounds<Pixels>)>>>;

/// The controls beside each hunk of a comparison that can be committed, staged or rolled back
/// in parts: the box or button `choice` names, and the arrow that rolls a hunk back. Like
/// buttons, they light up under the pointer and act when the button comes up on the control
/// it went down on.
#[derive(Clone)]
pub struct HunkControls {
    pub choice: HunkChoice,
    /// Whether the hunks can be rolled back, each with an arrow of its own.
    pub can_revert: bool,
    /// The control under the pointer, as the view last heard.
    pub hovered: Option<Target>,
    /// The control the button went down on and hasn't come up from yet.
    pub pressed: Option<Target>,
    /// Hears when the pointer moves onto another control or off them all.
    pub on_hover: ControlHandler,
    /// Hears the control the button goes down on.
    pub on_press: ControlHandler,
    /// Hears the control under the pointer as the button comes up; the control pressed acts
    /// when it is that one.
    pub on_release: ControlHandler,
    /// Where each control in view was laid out last, for what is shown beside one.
    pub placed: PlacedControls,
}

/// What a clickable area of the comparison does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Unfolds the folded segment.
    Fold(u32),
    /// Puts the hunk into the next commit or takes it out.
    Include(u32),
    /// Rolls the hunk back in the working tree.
    Revert(u32),
}

/// What the mouse does to the selected text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SelectEvent {
    /// The button went down at `place` of `pane`, `clicks` times in a row; with `extend`, the
    /// selection stretches to there.
    Press {
        pane: Pane,
        place: Place,
        extend: bool,
        clicks: usize,
    },
    /// The mouse moved to `place` with the button down, `overshoot` above (negative) or
    /// below the comparison.
    Drag {
        place: Place,
        overshoot: Pixels,
    },
    Release,
}

pub type SelectHandler = Rc<dyn Fn(SelectEvent, &mut Window, &mut App)>;

/// Everything the body of a comparison needs for one frame.
#[derive(Clone)]
pub struct PaintInput {
    pub diff: Arc<TextDiff>,
    pub layout: Arc<DiffLayout>,
    pub unified: Arc<Vec<UnifiedRow>>,
    pub mode: DiffMode,
    pub scroll: Point<Pixels>,
    pub theme: Theme,
    pub current: Option<u32>,
    pub on_fold: FoldHandler,
    pub controls: Option<HunkControls>,
    pub selection: Option<DiffSelection>,
    /// Whether the mouse is selecting text, its button still down.
    pub selecting: bool,
    pub on_select: SelectHandler,
}

impl PaintInput {
    fn metrics(&self) -> Metrics {
        Metrics::of(&self.theme)
    }

    fn rows(&self) -> Rows {
        Rows {
            diff: self.diff.clone(),
            layout: self.layout.clone(),
            unified: self.unified.clone(),
        }
    }

    /// The bytes of row `row` of `pane` the selection covers, and whether its line break is
    /// selected too.
    fn selected(&self, pane: Pane, row: u32, len: usize) -> Option<(Range<usize>, bool)> {
        let selection = self.selection.filter(|selection| selection.pane == pane)?;
        let range = selection.range.covers(row, len)?;
        Some((range, selection.range.covers_break(row)))
    }

    /// Where `position` falls in the comparison: a column of lines and a place in it. With
    /// `pane` given, the place is in that column wherever the position is, and above or below
    /// the lines it is the start of the first row or the end of the last, as when a selection
    /// is dragged out of the comparison.
    #[allow(clippy::too_many_arguments)]
    fn place_at(
        &self,
        bounds: Bounds<Pixels>,
        gutter: Pixels,
        font: &Font,
        position: Point<Pixels>,
        pane: Option<Pane>,
        window: &mut Window,
    ) -> Option<(Pane, Place)> {
        let dragging = pane.is_some();
        let (pane, top) = match self.mode {
            DiffMode::SideBySide => {
                let pane_width = (bounds.size.width - DIVIDER_WIDTH) / 2.;
                let pane = match pane {
                    Some(pane) => pane,
                    None if position.x < bounds.origin.x + pane_width => Pane::Old,
                    None if position.x >= bounds.origin.x + pane_width + DIVIDER_WIDTH => Pane::New,
                    None => return None,
                };
                let (left_top, right_top) = self.side_tops(bounds.size.height);
                (pane, if pane.is_old() { left_top } else { right_top })
            }
            DiffMode::Unified => {
                if pane.is_none() && position.x < self.unified_area(bounds).origin.x {
                    return None;
                }
                (Pane::Unified, self.scroll.y)
            }
        };
        let text_left = text_left(
            bounds,
            self.mode,
            self.controls.is_some(),
            pane,
            gutter,
            self.scroll.x,
        );
        let rows = self.rows();
        let count = rows.count(pane);
        let last = count.checked_sub(1)?;
        let row = ((position.y - bounds.origin.y + top) / self.metrics().line_height).floor();
        let row = if row < 0. {
            if !dragging {
                return None;
            }
            return Some((pane, Place::new(0, 0)));
        } else if row as u32 > last {
            if !dragging {
                return None;
            }
            return Some((pane, Place::new(last, rows.text(pane, last).len())));
        } else {
            row as u32
        };
        let text = rows.text(pane, row);
        let offset = if rows.is_fold(pane, row) {
            if position.x < text_left {
                0
            } else {
                text.len()
            }
        } else {
            offset_at(&text, position.x - text_left, font, self.metrics(), window)
        };
        Some((pane, Place::new(row, offset)))
    }
    /// Where the lines of a single-column comparison go, right of the controls.
    fn unified_area(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        if self.controls.is_some() && self.mode == DiffMode::Unified {
            Bounds::new(
                point(bounds.origin.x + CONTROLS_WIDTH, bounds.origin.y),
                size(bounds.size.width - CONTROLS_WIDTH, bounds.size.height),
            )
        } else {
            bounds
        }
    }

    /// How far the left side and the right side are scrolled when both scroll together: the
    /// lines in the middle of the view correspond, and neither side scrolls above its first
    /// line, so a short file starts at the top.
    fn side_tops(&self, height: Pixels) -> (Pixels, Pixels) {
        let line = self.metrics().line_height;
        let center = (self.scroll.y + height / 2.) / line;
        let (left_center, right_center) = self.layout.side_rows(center);
        (
            (left_center * line - height / 2.).max(px(0.)),
            (right_center * line - height / 2.).max(px(0.)),
        )
    }
}

pub fn syntax_color(highlight: Highlight, theme: &Theme) -> Hsla {
    let syntax = &theme.syntax;
    match highlight {
        Highlight::Comment => syntax.comment,
        Highlight::String => syntax.string,
        Highlight::Escape => syntax.escape,
        Highlight::Regexp => syntax.regexp,
        Highlight::Number => syntax.number,
        Highlight::Constant => syntax.constant,
        Highlight::Keyword => syntax.keyword,
        Highlight::Function => syntax.function,
        Highlight::Type => syntax.r#type,
        Highlight::VariableBuiltin => syntax.variable_builtin,
        Highlight::Parameter => syntax.parameter,
        Highlight::Property => syntax.property,
        Highlight::Namespace => syntax.namespace,
        Highlight::Operator => syntax.operator,
        Highlight::Punctuation => syntax.punctuation,
        Highlight::Tag => syntax.tag,
        Highlight::Attribute => syntax.attribute,
        Highlight::Heading => syntax.heading,
        Highlight::Emphasis => syntax.emphasis,
        Highlight::Link => syntax.link,
    }
}

/// A line as drawn, with its tabs expanded to spaces.
pub struct Expanded {
    pub display: String,
    /// Where each byte of the line, and its end, lands in `display`; `None` without tabs.
    map: Option<Vec<usize>>,
}

impl Expanded {
    /// The place in `display` of byte `offset` of the line.
    pub fn to_display(&self, offset: usize) -> usize {
        match &self.map {
            Some(map) => map[offset.min(map.len() - 1)],
            None => offset.min(self.display.len()),
        }
    }

    /// The byte of the line drawn at place `display`, or the one before when `display` falls
    /// inside an expanded tab.
    pub fn to_source(&self, display: usize) -> usize {
        match &self.map {
            Some(map) => map.iter().rposition(|place| *place <= display).unwrap_or(0),
            None => display.min(self.display.len()),
        }
    }
}

/// Expands the tabs of `text` to the next multiple of four columns.
pub fn expand_tabs(text: &str) -> Expanded {
    if !text.contains('\t') {
        return Expanded {
            display: text.to_owned(),
            map: None,
        };
    }
    let mut display = String::with_capacity(text.len() + 8);
    let mut map: Vec<usize> = Vec::with_capacity(text.len() + 1);
    let mut column = 0usize;
    for (offset, character) in text.char_indices() {
        while map.len() < offset {
            map.push(display.len());
        }
        map.push(display.len());
        if character == '\t' {
            let spaces = TAB_WIDTH - column % TAB_WIDTH;
            display.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            display.push(character);
            column += 1;
        }
    }
    while map.len() <= text.len() {
        map.push(display.len());
    }
    Expanded {
        display,
        map: Some(map),
    }
}

/// How many characters of the code font `text` is as wide as when drawn: a tab reaches the
/// next multiple of four, and a wide character, as in Chinese, counts as two.
pub fn columns(text: &str) -> usize {
    if text.contains('\t') {
        expand_tabs(text).display.width()
    } else {
        text.width()
    }
}

/// How many columns the longest line of either side of `diff` takes, as far as it is drawn.
pub fn longest_line(diff: &TextDiff) -> usize {
    [&diff.old, &diff.new]
        .into_iter()
        .flat_map(|side| (0..side.len()).map(|line| columns(drawn_part(side.line(line)))))
        .max()
        .unwrap_or(0)
}

/// The text of a line as drawn, tabs expanded, with the runs that color it. `words` are the
/// changed byte ranges of the line, painted with `word_background`.
pub fn line_runs(
    text: &str,
    spans: &[Span],
    words: &[Range<u32>],
    font: &Font,
    theme: &Theme,
    word_background: Hsla,
) -> (SharedString, Vec<TextRun>) {
    let expanded = expand_tabs(drawn_part(text));
    let runs = styled_runs(&expanded, spans, words, font, theme, word_background);
    (expanded.display.into(), runs)
}

/// How wide one column of the line numbers of `diff` is.
pub fn gutter_width(diff: &TextDiff, theme: &Theme, window: &mut Window) -> Pixels {
    number_width(
        diff,
        window,
        &gpui::font(theme.mono_font.clone()),
        Metrics::of(theme),
    )
}

/// Where the text of `pane` starts across, in a comparison drawn in `bounds` in `mode`, with
/// the strip of hunk controls when `controls`, its lines scrolled `scroll_x` sideways.
pub fn text_left(
    bounds: Bounds<Pixels>,
    mode: DiffMode,
    controls: bool,
    pane: Pane,
    gutter: Pixels,
    scroll_x: Pixels,
) -> Pixels {
    let start = match mode {
        DiffMode::SideBySide if pane.is_old() => bounds.origin.x + gutter,
        DiffMode::SideBySide => {
            bounds.origin.x + (bounds.size.width - DIVIDER_WIDTH) / 2. + DIVIDER_WIDTH + gutter
        }
        DiffMode::Unified if controls => bounds.origin.x + CONTROLS_WIDTH + gutter * 2.,
        DiffMode::Unified => bounds.origin.x + gutter * 2.,
    };
    start + TEXT_PADDING - scroll_x
}

/// The start of `text` that is drawn: very long lines are cut.
fn drawn_part(text: &str) -> &str {
    if text.len() <= MAX_LINE_BYTES {
        return text;
    }
    let mut end = MAX_LINE_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The line `text` as drawn: its expanded form and its shape in `font`.
fn shape(
    text: &str,
    font: &Font,
    metrics: Metrics,
    window: &mut Window,
) -> (Expanded, gpui::ShapedLine) {
    let expanded = expand_tabs(drawn_part(text));
    let runs = [TextRun {
        len: expanded.display.len(),
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let shaped = window.text_system().shape_line(
        expanded.display.clone().into(),
        metrics.font_size,
        &runs,
        None,
    );
    (expanded, shaped)
}

/// The byte of line `text` closest to `x` from where it starts.
fn offset_at(text: &str, x: Pixels, font: &Font, metrics: Metrics, window: &mut Window) -> usize {
    if text.is_empty() || x <= px(0.) {
        return 0;
    }
    let (expanded, shaped) = shape(text, font, metrics, window);
    expanded.to_source(shaped.closest_index_for_x(x))
}

/// Paints the part `range` of line `text`, drawn at `origin`, as selected; with
/// `line_break`, a space after the line shows its break is selected too.
#[allow(clippy::too_many_arguments)]
fn paint_selection(
    text: &str,
    range: Range<usize>,
    line_break: bool,
    origin: Point<Pixels>,
    font: &Font,
    theme: &Theme,
    window: &mut Window,
) {
    let metrics = Metrics::of(theme);
    let (expanded, shaped) = shape(text, font, metrics, window);
    let start = shaped.x_for_index(expanded.to_display(range.start));
    let mut end = shaped.x_for_index(expanded.to_display(range.end));
    if line_break {
        let font_id = window.text_system().resolve_font(font);
        end += window
            .text_system()
            .advance(font_id, metrics.font_size, ' ')
            .expect("the code font has a space")
            .width;
    }
    if end > start {
        window.paint_quad(fill(
            Bounds::from_corners(
                point(origin.x + start, origin.y),
                point(origin.x + end, origin.y + metrics.line_height),
            ),
            theme.text_selection,
        ));
    }
}

/// The runs that color `expanded` by `spans`, with `words` on `word_background`.
pub fn styled_runs(
    expanded: &Expanded,
    spans: &[Span],
    words: &[Range<u32>],
    font: &Font,
    theme: &Theme,
    word_background: Hsla,
) -> Vec<TextRun> {
    let display = &expanded.display;
    let to_display = |offset: u32| expanded.to_display(offset as usize);

    let mut boundaries: Vec<usize> = vec![0, display.len()];
    for span in spans {
        boundaries.push(to_display(span.start));
        boundaries.push(to_display(span.end));
    }
    for word in words {
        boundaries.push(to_display(word.start));
        boundaries.push(to_display(word.end));
    }
    boundaries.retain(|boundary| *boundary <= display.len());
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut runs = Vec::with_capacity(boundaries.len());
    for pair in boundaries.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start == end {
            continue;
        }
        let color = spans
            .iter()
            .rev()
            .find(|span| to_display(span.start) <= start && to_display(span.end) >= end)
            .map(|span| syntax_color(span.highlight, theme))
            .unwrap_or(theme.code_foreground);
        let changed = words
            .iter()
            .any(|word| to_display(word.start) <= start && to_display(word.end) >= end);
        runs.push(TextRun {
            len: end - start,
            font: font.clone(),
            color,
            background_color: changed.then_some(word_background),
            underline: None,
            strikethrough: None,
        });
    }
    runs
}

fn words_of(diff: &TextDiff, hunk: u32, old_side: bool, line: u32) -> Vec<Range<u32>> {
    let hunk = &diff.hunks[hunk as usize];
    let words = if old_side {
        &hunk.old_words
    } else {
        &hunk.new_words
    };
    words
        .iter()
        .filter(|(word_line, _)| *word_line == line)
        .map(|(_, range)| range.clone())
        .collect()
}

fn number_width(diff: &TextDiff, window: &mut Window, font: &Font, metrics: Metrics) -> Pixels {
    let digits = diff
        .old
        .len()
        .max(diff.new.len())
        .max(1)
        .to_string()
        .len()
        .max(2);
    character_width(font, metrics, window) * digits as f32 + px(16.)
}

/// How wide each character of the code font is.
fn character_width(font: &Font, metrics: Metrics, window: &Window) -> Pixels {
    let font_id = window.text_system().resolve_font(font);
    window
        .text_system()
        .advance(font_id, metrics.font_size, '0')
        .expect("the code font has digits")
        .width
}

fn paint_text(
    text: SharedString,
    runs: &[TextRun],
    origin: Point<Pixels>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    let line = window
        .text_system()
        .shape_line(text, metrics.font_size, runs, None);
    line.paint_background(
        origin,
        metrics.line_height,
        TextAlign::Left,
        None,
        window,
        cx,
    )
    .expect("painting text backgrounds succeeds");
    line.paint(
        origin,
        metrics.line_height,
        TextAlign::Left,
        None,
        window,
        cx,
    )
    .expect("painting shaped text succeeds");
}

#[allow(clippy::too_many_arguments)]
fn paint_number(
    number: u32,
    right: Pixels,
    top: Pixels,
    font: &Font,
    color: Hsla,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = (number + 1).to_string().into();
    let runs = [TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let line = window
        .text_system()
        .shape_line(text, metrics.font_size, &runs, None);
    let origin = point(right - line.width - px(8.), top);
    line.paint(
        origin,
        metrics.line_height,
        TextAlign::Left,
        None,
        window,
        cx,
    )
    .expect("painting shaped text succeeds");
}

/// Paints one visible line of one side: background, number, selected text and colored
/// text.
#[allow(clippy::too_many_arguments)]
fn paint_line(
    side: &Side,
    line: u32,
    changed: Option<(Hsla, Hsla, Vec<Range<u32>>)>,
    selected: Option<(Range<usize>, bool)>,
    area: Bounds<Pixels>,
    top: Pixels,
    gutter: Pixels,
    scroll_x: Pixels,
    font: &Font,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let metrics = Metrics::of(theme);
    let row = Bounds::new(
        point(area.origin.x, top),
        size(area.size.width, metrics.line_height),
    );
    let (words, word_background) = match &changed {
        Some((line_background, word_background, words)) => {
            window.paint_quad(fill(row, *line_background));
            (words.clone(), *word_background)
        }
        None => (Vec::new(), gpui::transparent_black()),
    };
    paint_number(
        line,
        area.origin.x + gutter,
        top,
        font,
        theme.line_number,
        metrics,
        window,
        cx,
    );
    let text_area = Bounds::new(
        point(area.origin.x + gutter, area.origin.y),
        size(area.size.width - gutter, area.size.height),
    );
    let spans = side
        .highlights
        .get(line as usize)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (text, runs) = line_runs(side.line(line), spans, &words, font, theme, word_background);
    let origin = point(area.origin.x + gutter + TEXT_PADDING - scroll_x, top);
    window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
        if let Some((range, line_break)) = selected {
            paint_selection(
                side.line(line),
                range,
                line_break,
                origin,
                font,
                theme,
                window,
            );
        }
        paint_text(text, &runs, origin, metrics, window, cx);
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_fold(
    side: &Side,
    first_line: u32,
    len: u32,
    selected: bool,
    area: Bounds<Pixels>,
    top: Pixels,
    font: &Font,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let metrics = Metrics::of(theme);
    let row = Bounds::new(
        point(area.origin.x, top),
        size(area.size.width, metrics.line_height),
    );
    window.paint_quad(fill(row, theme.hover));
    if selected {
        window.paint_quad(fill(row, theme.text_selection));
    }
    let mut label = fill_text(t().unchanged_lines, &[("count", &len)]);
    if let Some(header) = side
        .header(first_line + len.saturating_sub(1))
        .or_else(|| side.header(first_line))
    {
        label = format!("{label}  ·  {header}");
    }
    let runs = [TextRun {
        len: label.len(),
        font: font.clone(),
        color: theme.text_muted,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    window.with_content_mask(Some(ContentMask { bounds: row }), |window| {
        let line = window
            .text_system()
            .shape_line(label.into(), metrics.font_size, &runs, None);
        line.paint(
            point(area.origin.x + px(14.), top),
            metrics.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        )
        .expect("painting shaped text succeeds");
    });
}

fn control(origin: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::new(origin, size(CONTROL_AREA, CONTROL_AREA))
}

/// The drawing of the control whose area is `area`, in its middle.
fn drawing(area: Bounds<Pixels>) -> Bounds<Pixels> {
    let inset = (CONTROL_AREA - CONTROL_SIZE) / 2.;
    Bounds::new(
        point(area.origin.x + inset, area.origin.y + inset),
        size(CONTROL_SIZE, CONTROL_SIZE),
    )
}

/// The clickable areas of the comparison: folded rows, and the controls of each hunk when
/// the comparison has them. Call while preparing to paint.
pub fn hitboxes(
    bounds: Bounds<Pixels>,
    input: &PaintInput,
    window: &mut Window,
) -> Vec<(Hitbox, Target)> {
    let mut areas: Vec<(Bounds<Pixels>, Target)> = Vec::new();
    let height = bounds.size.height;
    let line = input.metrics().line_height;
    let inset = (line - CONTROL_AREA) / 2.;
    match input.mode {
        DiffMode::SideBySide => {
            let layout = &input.layout;
            let pane_width = (bounds.size.width - DIVIDER_WIDTH) / 2.;
            let divider_x = bounds.origin.x + pane_width;
            let (left_top, right_top) = input.side_tops(height);
            for (old_side, left_x, top_px, total) in [
                (true, bounds.origin.x, left_top, layout.old_rows),
                (false, divider_x + DIVIDER_WIDTH, right_top, layout.new_rows),
            ] {
                let first = (top_px / line).floor().max(0.) as u32;
                let last = (((top_px + height) / line).ceil().max(0.) as u32).min(total);
                for row in first..last {
                    if let Some(RowContent::Fold { segment, .. }) =
                        layout.row_content(old_side, row)
                    {
                        let top = bounds.origin.y + line * row as f32 - top_px;
                        areas.push((
                            Bounds::new(point(left_x, top), size(pane_width, line)),
                            Target::Fold(segment),
                        ));
                    }
                }
            }
            if let Some(controls) = &input.controls {
                for (index, segment) in layout.segments.iter().enumerate() {
                    let Segment::Change { hunk, .. } = *segment else {
                        continue;
                    };
                    let (left_row, right_row, _) = layout.segment_rows(index);
                    let left_y = bounds.origin.y + line * left_row as f32 - left_top;
                    let right_y = bounds.origin.y + line * right_row as f32 - right_top;
                    if controls.can_revert {
                        areas.push((
                            control(point(divider_x + CONTROL_MARGIN, left_y + inset)),
                            Target::Revert(hunk),
                        ));
                    }
                    areas.push((
                        control(point(
                            divider_x + DIVIDER_WIDTH - CONTROL_AREA - CONTROL_MARGIN,
                            right_y + inset,
                        )),
                        Target::Include(hunk),
                    ));
                }
            }
        }
        DiffMode::Unified => {
            let area = input.unified_area(bounds);
            let first = (input.scroll.y / line).floor().max(0.) as usize;
            let last =
                (((input.scroll.y + height) / line).ceil() as usize).min(input.unified.len());
            let hunk_of = |row: &UnifiedRow| match *row {
                UnifiedRow::Removed { hunk, .. } | UnifiedRow::Added { hunk, .. } => Some(hunk),
                _ => None,
            };
            for (index, row) in input.unified.iter().enumerate().take(last).skip(first) {
                let top = bounds.origin.y + line * index as f32 - input.scroll.y;
                if let UnifiedRow::Fold { segment, .. } = row {
                    areas.push((
                        Bounds::new(point(area.origin.x, top), size(area.size.width, line)),
                        Target::Fold(*segment),
                    ));
                }
                let starts_hunk = hunk_of(row)
                    .filter(|hunk| index == 0 || hunk_of(&input.unified[index - 1]) != Some(*hunk));
                if let (Some(hunk), Some(controls)) = (starts_hunk, &input.controls) {
                    areas.push((
                        control(point(bounds.origin.x + CONTROL_MARGIN, top + inset)),
                        Target::Include(hunk),
                    ));
                    if controls.can_revert {
                        areas.push((
                            control(point(
                                bounds.origin.x + CONTROLS_WIDTH - CONTROL_AREA - CONTROL_MARGIN,
                                top + inset,
                            )),
                            Target::Revert(hunk),
                        ));
                    }
                }
            }
        }
    }
    if let Some(controls) = &input.controls {
        *controls.placed.borrow_mut() = areas
            .iter()
            .filter(|(area, target)| !matches!(target, Target::Fold(_)) && area.intersects(&bounds))
            .map(|(area, target)| (*target, *area))
            .collect();
    }
    areas
        .into_iter()
        .filter(|(area, _)| area.intersects(&bounds))
        .map(|(area, target)| {
            (
                window.insert_hitbox(area.intersect(&bounds), HitboxBehavior::Normal),
                target,
            )
        })
        .collect()
}

/// Draws an icon of the icon font centered in `area`.
pub(crate) fn paint_icon(
    icon: ui::IconName,
    area: Bounds<Pixels>,
    font_size: Pixels,
    color: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = char::from(icon).to_string().into();
    let runs = [TextRun {
        len: text.len(),
        font: gpui::font(ui::ICON_FONT),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let line = window
        .text_system()
        .shape_line(text, font_size, &runs, None);
    let origin = point(
        area.origin.x + (area.size.width - line.width) / 2.,
        area.origin.y + (area.size.height - font_size) / 2.,
    );
    line.paint(origin, font_size, TextAlign::Left, None, window, cx)
        .expect("painting an icon succeeds");
}

/// Draws the box that says whether a hunk goes into the next commit.
fn paint_checkbox(
    area: Bounds<Pixels>,
    checked: bool,
    hovered: bool,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    if checked {
        window.paint_quad(fill(area, theme.accent).corner_radii(px(4.)));
        paint_icon(
            ui::IconName::Check,
            area,
            px(11.),
            gpui::white(),
            window,
            cx,
        );
    } else {
        window.paint_quad(
            fill(area, theme.field)
                .corner_radii(px(4.))
                .border_widths(px(1.))
                .border_color(if hovered {
                    theme.accent
                } else {
                    theme.border_strong
                }),
        );
    }
}

/// Draws the comparison into `bounds`; `hitboxes` unfold folded rows and run the controls,
/// and the mouse selects text over `text_hitboxes`.
pub fn paint(
    bounds: Bounds<Pixels>,
    input: PaintInput,
    hitboxes: Vec<(Hitbox, Target)>,
    text_hitboxes: Vec<Hitbox>,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &input.theme;
    window.paint_quad(fill(bounds, theme.code_background));
    let font = gpui::font(theme.mono_font.clone());
    let gutter = number_width(&input.diff, window, &font, input.metrics());
    window.with_content_mask(Some(ContentMask { bounds }), |window| match input.mode {
        DiffMode::SideBySide => paint_side_by_side(bounds, &input, gutter, &font, window, cx),
        DiffMode::Unified => {
            if input.controls.is_some() {
                let strip = Bounds::new(bounds.origin, size(CONTROLS_WIDTH, bounds.size.height));
                window.paint_quad(fill(strip, theme.panel));
                window.paint_quad(fill(
                    Bounds::new(
                        point(strip.right() - px(1.), strip.origin.y),
                        size(px(1.), strip.size.height),
                    ),
                    theme.border,
                ));
            }
            paint_unified(
                input.unified_area(bounds),
                &input,
                gutter,
                &font,
                window,
                cx,
            )
        }
    });
    if let Some(controls) = &input.controls {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (hitbox, target) in &hitboxes {
                if matches!(target, Target::Fold(_)) {
                    continue;
                }
                let area = hitbox.bounds;
                let hovered = hitbox.is_hovered(window);
                let pressed = hovered && controls.pressed == Some(*target);
                if pressed || hovered {
                    let shade = if pressed {
                        theme.control_hover
                    } else {
                        theme.control
                    };
                    window.paint_quad(fill(area, shade).corner_radii(px(4.)));
                }
                let muted = if hovered {
                    theme.text
                } else {
                    theme.text_muted
                };
                match *target {
                    Target::Include(hunk) => match &controls.choice {
                        HunkChoice::Include(included) => paint_checkbox(
                            drawing(area),
                            included.get(hunk as usize).copied().unwrap_or(false),
                            hovered,
                            theme,
                            window,
                            cx,
                        ),
                        HunkChoice::Stage => {
                            paint_icon(ui::IconName::Plus, area, px(13.), muted, window, cx)
                        }
                        HunkChoice::Unstage => {
                            paint_icon(ui::IconName::Minus, area, px(13.), muted, window, cx)
                        }
                    },
                    Target::Revert(_) => paint_icon(
                        match input.mode {
                            DiffMode::SideBySide => ui::IconName::ChevronsRight,
                            DiffMode::Unified => ui::IconName::Undo2,
                        },
                        area,
                        px(13.),
                        muted,
                        window,
                        cx,
                    ),
                    Target::Fold(_) => {}
                }
            }
        });
    }
    for hitbox in &text_hitboxes {
        window.set_cursor_style(gpui::CursorStyle::IBeam, hitbox);
    }
    listen_for_selection(bounds, Rc::new(input.clone()), gutter, font.clone(), window);
    if hitboxes.is_empty() {
        return;
    }
    for (hitbox, _) in &hitboxes {
        window.set_cursor_style(gpui::CursorStyle::PointingHand, hitbox);
    }
    let hitboxes = Rc::new(hitboxes);
    let control_under_pointer = {
        let hitboxes = hitboxes.clone();
        move |window: &Window| {
            hitboxes
                .iter()
                .rev()
                .find(|(hitbox, target)| {
                    !matches!(target, Target::Fold(_)) && hitbox.is_hovered(window)
                })
                .map(|(_, target)| *target)
        }
    };
    if let Some(controls) = input.controls.clone() {
        let under_pointer = control_under_pointer.clone();
        let hover = controls.clone();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let now = under_pointer(window);
            if now != hover.hovered {
                (hover.on_hover)(now, window, cx);
            }
        });
        let scrolled = controls.clone();
        window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && scrolled.hovered.is_some() {
                (scrolled.on_hover)(None, window, cx);
            }
        });
        let under_pointer = control_under_pointer.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                (controls.on_release)(under_pointer(window), window, cx);
            }
        });
    }
    let on_fold = input.on_fold.clone();
    let controls = input.controls.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
            return;
        }
        let Some((_, target)) = hitboxes
            .iter()
            .rev()
            .find(|(hitbox, _)| hitbox.is_hovered(window))
        else {
            return;
        };
        match (*target, &controls) {
            (Target::Fold(segment), _) => on_fold(segment, window, cx),
            (Target::Include(_) | Target::Revert(_), Some(controls)) => {
                (controls.on_press)(Some(*target), window, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    });
}

/// Lets the mouse select text: pressing places or stretches the selection, double and triple
/// clicks take a word or a line, and while the button is down, moving stretches it, past
/// the edges too.
fn listen_for_selection(
    bounds: Bounds<Pixels>,
    input: Rc<PaintInput>,
    gutter: Pixels,
    font: Font,
    window: &mut Window,
) {
    let font = Rc::new(font);
    {
        let input = input.clone();
        let font = font.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !bounds.contains(&event.position)
            {
                return;
            }
            let Some((pane, place)) =
                input.place_at(bounds, gutter, &font, event.position, None, window)
            else {
                return;
            };
            (input.on_select)(
                SelectEvent::Press {
                    pane,
                    place,
                    extend: event.modifiers.shift,
                    clicks: event.click_count,
                },
                window,
                cx,
            );
        });
    }
    let Some(pane) = input
        .selection
        .filter(|_| input.selecting)
        .map(|selection| selection.pane)
    else {
        return;
    };
    {
        let input = input.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let Some((_, place)) =
                input.place_at(bounds, gutter, &font, event.position, Some(pane), window)
            else {
                return;
            };
            let overshoot = if event.position.y < bounds.top() {
                event.position.y - bounds.top()
            } else if event.position.y > bounds.bottom() {
                event.position.y - bounds.bottom()
            } else {
                px(0.)
            };
            (input.on_select)(SelectEvent::Drag { place, overshoot }, window, cx);
        });
    }
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
            (input.on_select)(SelectEvent::Release, window, cx);
        }
    });
}

/// The areas of text, where the mouse selects. Call while preparing to paint.
pub fn text_hitboxes(
    bounds: Bounds<Pixels>,
    input: &PaintInput,
    window: &mut Window,
) -> Vec<Hitbox> {
    let font = gpui::font(input.theme.mono_font.clone());
    let gutter = number_width(&input.diff, window, &font, input.metrics());
    let areas = match input.mode {
        DiffMode::SideBySide => {
            let pane_width = (bounds.size.width - DIVIDER_WIDTH) / 2.;
            let width = (pane_width - gutter).max(px(0.));
            vec![
                Bounds::new(
                    point(bounds.origin.x + gutter, bounds.origin.y),
                    size(width, bounds.size.height),
                ),
                Bounds::new(
                    point(
                        bounds.origin.x + pane_width + DIVIDER_WIDTH + gutter,
                        bounds.origin.y,
                    ),
                    size(width, bounds.size.height),
                ),
            ]
        }
        DiffMode::Unified => {
            let area = input.unified_area(bounds);
            let numbers = gutter * 2.;
            vec![Bounds::new(
                point(area.origin.x + numbers, area.origin.y),
                size((area.size.width - numbers).max(px(0.)), area.size.height),
            )]
        }
    };
    areas
        .into_iter()
        .map(|area| window.insert_hitbox(area, HitboxBehavior::Normal))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn paint_side_by_side(
    bounds: Bounds<Pixels>,
    input: &PaintInput,
    gutter: Pixels,
    font: &Font,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &input.theme;
    let diff = &input.diff;
    let layout = &input.layout;
    let pane_width = (bounds.size.width - DIVIDER_WIDTH) / 2.;
    let left = Bounds::new(bounds.origin, size(pane_width, bounds.size.height));
    let divider_x = bounds.origin.x + pane_width;
    let right = Bounds::new(
        point(divider_x + DIVIDER_WIDTH, bounds.origin.y),
        size(pane_width, bounds.size.height),
    );
    let height = bounds.size.height;
    let (left_top, right_top) = input.side_tops(height);
    let row_height = input.metrics().line_height;

    let rows = input.rows();
    for (old_side, area, top_px, side, total) in [
        (true, left, left_top, &diff.old, layout.old_rows),
        (false, right, right_top, &diff.new, layout.new_rows),
    ] {
        let pane = if old_side { Pane::Old } else { Pane::New };
        let first = (top_px / row_height).floor().max(0.) as u32;
        let last = (((top_px + height) / row_height).ceil().max(0.) as u32).min(total);
        for row in first..last {
            let top = area.origin.y + row_height * row as f32 - top_px;
            match layout.row_content(old_side, row) {
                Some(RowContent::Line { line, changed }) => {
                    let selected = input.selected(pane, row, side.line(line).len());
                    let changed = changed.map(|hunk| {
                        let (line_background, word_background) = if old_side {
                            (theme.diff_removed, theme.diff_removed_word)
                        } else {
                            (theme.diff_added, theme.diff_added_word)
                        };
                        (
                            line_background,
                            word_background,
                            words_of(diff, hunk, old_side, line),
                        )
                    });
                    paint_line(
                        side,
                        line,
                        changed,
                        selected,
                        area,
                        top,
                        gutter,
                        input.scroll.x,
                        font,
                        theme,
                        window,
                        cx,
                    );
                }
                Some(RowContent::Fold { segment, len }) => {
                    let Segment::Fold { old, new, .. } = layout.segments[segment as usize] else {
                        continue;
                    };
                    let selected = input
                        .selected(pane, row, rows.text(pane, row).len())
                        .is_some_and(|(range, line_break)| !range.is_empty() || line_break);
                    paint_fold(
                        side,
                        if old_side { old } else { new },
                        len,
                        selected,
                        area,
                        top,
                        font,
                        theme,
                        window,
                        cx,
                    );
                }
                None => {}
            }
        }
    }

    // The divider: a band joining each change on the left to the same change on the right.
    let divider = Bounds::new(
        point(divider_x, bounds.origin.y),
        size(DIVIDER_WIDTH, height),
    );
    window.paint_quad(fill(divider, theme.panel));
    for (index, segment) in layout.segments.iter().enumerate() {
        let (left_row, right_row, _) = layout.segment_rows(index);
        match *segment {
            Segment::Change {
                hunk,
                old_len,
                new_len,
                ..
            } => {
                let left_y0 = bounds.origin.y + row_height * left_row as f32 - left_top;
                let left_y1 = left_y0 + row_height * old_len as f32;
                let right_y0 = bounds.origin.y + row_height * right_row as f32 - right_top;
                let right_y1 = right_y0 + row_height * new_len as f32;
                if left_y1.max(right_y1) < bounds.origin.y
                    || left_y0.min(right_y0) > bounds.bottom()
                {
                    continue;
                }
                let color = if old_len == 0 {
                    theme.diff_added_marker
                } else if new_len == 0 {
                    theme.diff_removed_marker
                } else {
                    theme.diff_modified_marker
                };
                let current = input.current == Some(hunk);
                band(
                    divider,
                    (left_y0, left_y1),
                    (right_y0, right_y1),
                    color.alpha(if current { 0.34 } else { 0.2 }),
                    window,
                );
                // Where one side has no lines, a rule marks where they would go.
                if old_len == 0 {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(left.origin.x + gutter, left_y0 - px(1.)),
                            size(pane_width - gutter, px(2.)),
                        ),
                        theme.diff_added_marker.alpha(0.6),
                    ));
                }
                if new_len == 0 {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(right.origin.x + gutter, right_y0 - px(1.)),
                            size(pane_width - gutter, px(2.)),
                        ),
                        theme.diff_removed_marker.alpha(0.6),
                    ));
                }
            }
            Segment::Fold { .. } => {
                let left_y = bounds.origin.y + row_height * left_row as f32 - left_top;
                let right_y = bounds.origin.y + row_height * right_row as f32 - right_top;
                band(
                    divider,
                    (left_y, left_y + row_height),
                    (right_y, right_y + row_height),
                    theme.hover,
                    window,
                );
            }
            Segment::Equal { .. } => {}
        }
    }
    window.paint_quad(fill(
        Bounds::new(point(divider_x, bounds.origin.y), size(px(1.), height)),
        theme.border,
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(divider_x + DIVIDER_WIDTH - px(1.), bounds.origin.y),
            size(px(1.), height),
        ),
        theme.border,
    ));
}

/// Fills the shape between a span of the divider's left edge and a span of its right edge,
/// with curved top and bottom.
pub(crate) fn band(
    divider: Bounds<Pixels>,
    left: (Pixels, Pixels),
    right: (Pixels, Pixels),
    color: Hsla,
    window: &mut Window,
) {
    let x0 = divider.origin.x;
    let x1 = divider.right();
    let middle = (x0 + x1) / 2.;
    let mut path = PathBuilder::fill();
    path.move_to(point(x0, left.0));
    path.cubic_bezier_to(
        point(x1, right.0),
        point(middle, left.0),
        point(middle, right.0),
    );
    path.line_to(point(x1, right.1.max(right.0 + px(1.5))));
    path.cubic_bezier_to(
        point(x0, left.1.max(left.0 + px(1.5))),
        point(middle, right.1.max(right.0 + px(1.5))),
        point(middle, left.1.max(left.0 + px(1.5))),
    );
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_unified(
    bounds: Bounds<Pixels>,
    input: &PaintInput,
    gutter: Pixels,
    font: &Font,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &input.theme;
    let diff = &input.diff;
    let rows = &input.unified;
    let metrics = input.metrics();
    let row_height = metrics.line_height;
    let height = bounds.size.height;
    let first = (input.scroll.y / row_height).floor().max(0.) as usize;
    let last = (((input.scroll.y + height) / row_height).ceil() as usize).min(rows.len());
    let double_gutter = gutter * 2.;
    let texts = input.rows();
    for (index, row) in rows.iter().enumerate().take(last).skip(first) {
        let top = bounds.origin.y + row_height * index as f32 - input.scroll.y;
        let row_text = texts.text(Pane::Unified, index as u32);
        let selected = input.selected(Pane::Unified, index as u32, row_text.len());
        let row_bounds = Bounds::new(
            point(bounds.origin.x, top),
            size(bounds.size.width, row_height),
        );
        let (side, line, old_number, new_number, changed) = match *row {
            UnifiedRow::Equal { old, new } => (&diff.new, new, Some(old), Some(new), None),
            UnifiedRow::Removed { line, hunk } => (
                &diff.old,
                line,
                Some(line),
                None,
                Some((
                    theme.diff_removed,
                    theme.diff_removed_word,
                    words_of(diff, hunk, true, line),
                )),
            ),
            UnifiedRow::Added { line, hunk } => (
                &diff.new,
                line,
                None,
                Some(line),
                Some((
                    theme.diff_added,
                    theme.diff_added_word,
                    words_of(diff, hunk, false, line),
                )),
            ),
            UnifiedRow::Fold { segment, len } => {
                let Segment::Fold { new, .. } = input.layout.segments[segment as usize] else {
                    continue;
                };
                let selected =
                    selected.is_some_and(|(range, line_break)| !range.is_empty() || line_break);
                paint_fold(
                    &diff.new, new, len, selected, bounds, top, font, theme, window, cx,
                );
                continue;
            }
        };
        let (words, word_background) = match &changed {
            Some((line_background, word_background, words)) => {
                window.paint_quad(fill(row_bounds, *line_background));
                (words.clone(), *word_background)
            }
            None => (Vec::new(), gpui::transparent_black()),
        };
        if let Some(number) = old_number {
            paint_number(
                number,
                bounds.origin.x + gutter,
                top,
                font,
                theme.line_number,
                metrics,
                window,
                cx,
            );
        }
        if let Some(number) = new_number {
            paint_number(
                number,
                bounds.origin.x + double_gutter,
                top,
                font,
                theme.line_number,
                metrics,
                window,
                cx,
            );
        }
        let text_area = Bounds::new(
            point(bounds.origin.x + double_gutter, bounds.origin.y),
            size(bounds.size.width - double_gutter, bounds.size.height),
        );
        let spans = side
            .highlights
            .get(line as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let (text, runs) = line_runs(side.line(line), spans, &words, font, theme, word_background);
        let origin = point(
            bounds.origin.x + double_gutter + TEXT_PADDING - input.scroll.x,
            top,
        );
        window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
            if let Some((range, line_break)) = selected.clone() {
                paint_selection(
                    side.line(line),
                    range,
                    line_break,
                    origin,
                    font,
                    theme,
                    window,
                );
            }
            paint_text(text, &runs, origin, metrics, window, cx);
        });
    }
}

/// The scrollable area behind a comparison.
pub struct ContentSize {
    /// The part of the view the area takes, on top of `width`.
    pub share: f32,
    pub width: Pixels,
    pub height: Pixels,
}

/// The area `rows` rows of a comparison scroll in, wide enough to reach the end of a line of
/// `longest` columns. Side by side, each side shows its lines in half of what the divider
/// leaves of the view, so the area is half the view and what a side takes to show the line
/// whole.
pub fn content_size(
    diff: &TextDiff,
    rows: u32,
    longest: usize,
    mode: DiffMode,
    controls: bool,
    theme: &Theme,
    window: &mut Window,
) -> ContentSize {
    let metrics = Metrics::of(theme);
    let font = gpui::font(theme.mono_font.clone());
    let gutter = number_width(diff, window, &font, metrics);
    let line = character_width(&font, metrics, window) * longest as f32 + TEXT_PADDING * 2.;
    let (share, width) = match mode {
        DiffMode::SideBySide => (0.5, DIVIDER_WIDTH / 2. + gutter + line),
        DiffMode::Unified if controls => (0., CONTROLS_WIDTH + gutter * 2. + line),
        DiffMode::Unified => (0., gutter * 2. + line),
    };
    ContentSize {
        share,
        width,
        height: metrics.line_height * (rows as f32 + 3.),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_tabs_and_keeps_colors_on_the_right_characters() {
        let theme = Theme::light();
        let font = gpui::font(theme.mono_font.clone());
        let spans = [Span {
            start: 1,
            end: 3,
            highlight: Highlight::Keyword,
        }];
        let changed = [1..2, 4..5];
        let (text, runs) = line_runs(
            "\tfn x",
            &spans,
            &changed,
            &font,
            &theme,
            theme.diff_added_word,
        );
        assert_eq!(text.as_ref(), "    fn x");
        let lengths: Vec<usize> = runs.iter().map(|run| run.len).collect();
        assert_eq!(lengths, [4, 1, 1, 1, 1]);
        assert_eq!(runs[1].color, theme.syntax.keyword);
        assert_eq!(runs[2].color, theme.syntax.keyword);
        assert_eq!(runs[1].background_color, Some(theme.diff_added_word));
        assert_eq!(runs[2].background_color, None);
        assert_eq!(runs[4].background_color, Some(theme.diff_added_word));
        assert_eq!(runs[0].background_color, None);
    }

    #[test]
    fn counts_columns_as_drawn() {
        assert_eq!(columns("let x"), 5);
        assert_eq!(columns("\tx\ty"), 9);
        assert_eq!(columns("// 中文"), 7);
    }
}
