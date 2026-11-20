use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, ContentMask, DispatchPhase, Font, Hitbox, HitboxBehavior, Hsla, MouseButton,
    MouseDownEvent, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, Window, fill,
    point, px, size,
};
use syntax::{Highlight, Span};
use ui::Theme;

use super::model::{DiffLayout, RowContent, Segment, Side, TextDiff, UnifiedRow};
use crate::i18n::{fill as fill_text, t};

pub const LINE_HEIGHT: Pixels = px(20.);
pub const FONT_SIZE: Pixels = px(12.5);
pub const DIVIDER_WIDTH: Pixels = px(36.);
/// The strip left of a single-column comparison that holds the controls of each hunk.
pub const CONTROLS_WIDTH: Pixels = px(42.);
const CONTROL_SIZE: Pixels = px(14.);
const TAB_WIDTH: usize = 4;
const MAX_LINE_BYTES: usize = 2000;
const TEXT_PADDING: Pixels = px(10.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMode {
    SideBySide,
    Unified,
}

/// Called with the segment of a folded row, or the hunk of a control, the user clicked.
pub type FoldHandler = Rc<dyn Fn(u32, &mut Window, &mut App)>;

/// The boxes that choose which hunks the next commit takes, and the arrows that roll a hunk
/// back, for a comparison of a working tree file with `HEAD`.
#[derive(Clone)]
pub struct HunkControls {
    /// Whether each hunk goes into the next commit.
    pub included: Vec<bool>,
    pub on_toggle: FoldHandler,
    pub on_revert: FoldHandler,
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

/// Everything the body of a comparison needs for one frame.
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
}

impl PaintInput {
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
        let center = (self.scroll.y + height / 2.) / LINE_HEIGHT;
        let (left_center, right_center) = self.layout.side_rows(center);
        (
            (left_center * LINE_HEIGHT - height / 2.).max(px(0.)),
            (right_center * LINE_HEIGHT - height / 2.).max(px(0.)),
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
    let text = if text.len() > MAX_LINE_BYTES {
        let mut end = MAX_LINE_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text
    };
    let expanded = expand_tabs(text);
    let runs = styled_runs(&expanded, spans, words, font, theme, word_background);
    (expanded.display.into(), runs)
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
            .unwrap_or(theme.text);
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

fn number_width(diff: &TextDiff, window: &mut Window, font: &Font) -> Pixels {
    let digits = diff
        .old
        .len()
        .max(diff.new.len())
        .max(1)
        .to_string()
        .len()
        .max(2);
    let font_id = window.text_system().resolve_font(font);
    let advance = window
        .text_system()
        .advance(font_id, FONT_SIZE, '0')
        .map(|size| size.width)
        .unwrap_or(px(7.5));
    advance * digits as f32 + px(16.)
}

fn paint_text(
    text: SharedString,
    runs: &[TextRun],
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() {
        return;
    }
    let line = window.text_system().shape_line(text, FONT_SIZE, runs, None);
    line.paint_background(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
        .expect("painting text backgrounds succeeds");
    line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
        .expect("painting shaped text succeeds");
}

fn paint_number(
    number: u32,
    right: Pixels,
    top: Pixels,
    font: &Font,
    color: Hsla,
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
        .shape_line(text, FONT_SIZE, &runs, None);
    let origin = point(right - line.width - px(8.), top);
    line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
        .expect("painting shaped text succeeds");
}

/// Paints one visible line of one side: background, number and colored text.
#[allow(clippy::too_many_arguments)]
fn paint_line(
    side: &Side,
    line: u32,
    changed: Option<(Hsla, Hsla, Vec<Range<u32>>)>,
    area: Bounds<Pixels>,
    top: Pixels,
    gutter: Pixels,
    scroll_x: Pixels,
    font: &Font,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let row = Bounds::new(
        point(area.origin.x, top),
        size(area.size.width, LINE_HEIGHT),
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
    window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
        paint_text(
            text,
            &runs,
            point(area.origin.x + gutter + TEXT_PADDING - scroll_x, top),
            window,
            cx,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_fold(
    side: &Side,
    first_line: u32,
    len: u32,
    area: Bounds<Pixels>,
    top: Pixels,
    font: &Font,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let row = Bounds::new(
        point(area.origin.x, top),
        size(area.size.width, LINE_HEIGHT),
    );
    window.paint_quad(fill(row, theme.hover));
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
            .shape_line(label.into(), px(12.), &runs, None);
        line.paint(
            point(area.origin.x + px(14.), top),
            LINE_HEIGHT,
            TextAlign::Left,
            None,
            window,
            cx,
        )
        .expect("painting shaped text succeeds");
    });
}

fn control(origin: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::new(origin, size(CONTROL_SIZE, CONTROL_SIZE))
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
    let inset = (LINE_HEIGHT - CONTROL_SIZE) / 2.;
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
                let first = (top_px / LINE_HEIGHT).floor().max(0.) as u32;
                let last = (((top_px + height) / LINE_HEIGHT).ceil().max(0.) as u32).min(total);
                for row in first..last {
                    if let Some(RowContent::Fold { segment, .. }) =
                        layout.row_content(old_side, row)
                    {
                        let top = bounds.origin.y + LINE_HEIGHT * row as f32 - top_px;
                        areas.push((
                            Bounds::new(point(left_x, top), size(pane_width, LINE_HEIGHT)),
                            Target::Fold(segment),
                        ));
                    }
                }
            }
            if input.controls.is_some() {
                for (index, segment) in layout.segments.iter().enumerate() {
                    let Segment::Change { hunk, .. } = *segment else {
                        continue;
                    };
                    let (left_row, right_row, _) = layout.segment_rows(index);
                    let left_y = bounds.origin.y + LINE_HEIGHT * left_row as f32 - left_top;
                    let right_y = bounds.origin.y + LINE_HEIGHT * right_row as f32 - right_top;
                    areas.push((
                        control(point(divider_x + px(3.), left_y + inset)),
                        Target::Revert(hunk),
                    ));
                    areas.push((
                        control(point(
                            divider_x + DIVIDER_WIDTH - CONTROL_SIZE - px(3.),
                            right_y + inset,
                        )),
                        Target::Include(hunk),
                    ));
                }
            }
        }
        DiffMode::Unified => {
            let area = input.unified_area(bounds);
            let first = (input.scroll.y / LINE_HEIGHT).floor().max(0.) as usize;
            let last = (((input.scroll.y + height) / LINE_HEIGHT).ceil() as usize)
                .min(input.unified.len());
            let hunk_of = |row: &UnifiedRow| match *row {
                UnifiedRow::Removed { hunk, .. } | UnifiedRow::Added { hunk, .. } => Some(hunk),
                _ => None,
            };
            for (index, row) in input.unified.iter().enumerate().take(last).skip(first) {
                let top = bounds.origin.y + LINE_HEIGHT * index as f32 - input.scroll.y;
                if let UnifiedRow::Fold { segment, .. } = row {
                    areas.push((
                        Bounds::new(
                            point(area.origin.x, top),
                            size(area.size.width, LINE_HEIGHT),
                        ),
                        Target::Fold(*segment),
                    ));
                }
                let starts_hunk = hunk_of(row)
                    .filter(|hunk| index == 0 || hunk_of(&input.unified[index - 1]) != Some(*hunk));
                if let (Some(hunk), Some(_)) = (starts_hunk, &input.controls) {
                    areas.push((
                        control(point(bounds.origin.x + px(6.), top + inset)),
                        Target::Include(hunk),
                    ));
                    areas.push((
                        control(point(bounds.origin.x + px(24.), top + inset)),
                        Target::Revert(hunk),
                    ));
                }
            }
        }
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

/// Draws the comparison into `bounds`; `hitboxes` unfold folded rows and run the controls.
pub fn paint(
    bounds: Bounds<Pixels>,
    input: PaintInput,
    hitboxes: Vec<(Hitbox, Target)>,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = &input.theme;
    window.paint_quad(fill(bounds, theme.code_background));
    let font = gpui::font(theme.mono_font.clone());
    let gutter = number_width(&input.diff, window, &font);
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
                let hovered = hitbox.is_hovered(window);
                match *target {
                    Target::Include(hunk) => paint_checkbox(
                        hitbox.bounds,
                        controls
                            .included
                            .get(hunk as usize)
                            .copied()
                            .unwrap_or(false),
                        hovered,
                        theme,
                        window,
                        cx,
                    ),
                    Target::Revert(_) => paint_icon(
                        match input.mode {
                            DiffMode::SideBySide => ui::IconName::ChevronsRight,
                            DiffMode::Unified => ui::IconName::Undo2,
                        },
                        hitbox.bounds,
                        px(13.),
                        if hovered {
                            theme.text
                        } else {
                            theme.text_muted
                        },
                        window,
                        cx,
                    ),
                    Target::Fold(_) => {}
                }
            }
        });
    }
    if hitboxes.is_empty() {
        return;
    }
    for (hitbox, _) in &hitboxes {
        window.set_cursor_style(gpui::CursorStyle::PointingHand, hitbox);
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
            (Target::Include(hunk), Some(controls)) => (controls.on_toggle)(hunk, window, cx),
            (Target::Revert(hunk), Some(controls)) => (controls.on_revert)(hunk, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    });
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

    for (old_side, area, top_px, side, total) in [
        (true, left, left_top, &diff.old, layout.old_rows),
        (false, right, right_top, &diff.new, layout.new_rows),
    ] {
        let first = (top_px / LINE_HEIGHT).floor().max(0.) as u32;
        let last = (((top_px + height) / LINE_HEIGHT).ceil().max(0.) as u32).min(total);
        for row in first..last {
            let top = area.origin.y + LINE_HEIGHT * row as f32 - top_px;
            match layout.row_content(old_side, row) {
                Some(RowContent::Line { line, changed }) => {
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
                    paint_fold(
                        side,
                        if old_side { old } else { new },
                        len,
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
                let left_y0 = bounds.origin.y + LINE_HEIGHT * left_row as f32 - left_top;
                let left_y1 = left_y0 + LINE_HEIGHT * old_len as f32;
                let right_y0 = bounds.origin.y + LINE_HEIGHT * right_row as f32 - right_top;
                let right_y1 = right_y0 + LINE_HEIGHT * new_len as f32;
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
                let left_y = bounds.origin.y + LINE_HEIGHT * left_row as f32 - left_top;
                let right_y = bounds.origin.y + LINE_HEIGHT * right_row as f32 - right_top;
                band(
                    divider,
                    (left_y, left_y + LINE_HEIGHT),
                    (right_y, right_y + LINE_HEIGHT),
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
    let height = bounds.size.height;
    let first = (input.scroll.y / LINE_HEIGHT).floor().max(0.) as usize;
    let last = (((input.scroll.y + height) / LINE_HEIGHT).ceil() as usize).min(rows.len());
    let double_gutter = gutter * 2.;
    for (index, row) in rows.iter().enumerate().take(last).skip(first) {
        let top = bounds.origin.y + LINE_HEIGHT * index as f32 - input.scroll.y;
        let row_bounds = Bounds::new(
            point(bounds.origin.x, top),
            size(bounds.size.width, LINE_HEIGHT),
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
                paint_fold(&diff.new, new, len, bounds, top, font, theme, window, cx);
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
        window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
            paint_text(
                text,
                &runs,
                point(
                    bounds.origin.x + double_gutter + TEXT_PADDING - input.scroll.x,
                    top,
                ),
                window,
                cx,
            );
        });
    }
}

/// How tall and wide the comparison is when nothing is folded away by scrolling, for the
/// scrollable area behind it.
pub fn content_size(
    input_rows: u32,
    longest_line: usize,
    viewport_width: Pixels,
) -> gpui::Size<Pixels> {
    let width = (px(7.6) * longest_line as f32 + px(160.)).max(viewport_width);
    size(width, LINE_HEIGHT * (input_rows as f32 + 3.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_tabs_and_keeps_colors_on_the_right_characters() {
        let theme = Theme::light();
        let font = gpui::font("Menlo");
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
}
