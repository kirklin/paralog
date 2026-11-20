use std::borrow::Cow;

use chrono::{Local, TimeZone};
use gpui::{
    AnyElement, App, ClipboardItem, Context, CursorStyle, DispatchPhase, Entity, FocusHandle,
    Focusable, Font, FontWeight, HitboxBehavior, Hsla, IntoElement, KeyBinding, KeyContext,
    ListHorizontalSizingBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Render, ScrollStrategy, StyledText, Subscription, TextRun,
    UniformListScrollHandle, Window, canvas, div, point, prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, Button, IconName, Theme};
use vcs::command::{ConsoleLine, Stream};

use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};
use crate::text_selection::{Place, TextSelection, word_at};

/// The space above the first line and below the last.
const LIST_PADDING: Pixels = px(6.);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Console");
    cx.bind_keys([
        KeyBinding::new("cmd-c", ui::Copy, context),
        KeyBinding::new("cmd-a", ui::SelectAll, context),
    ]);
}

/// How a part of a console line looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Clock,
    Repo,
    Command,
    Output,
    /// What git wrote to its error stream that is not an error.
    Quiet,
    /// An error, a refusal, or a command that failed.
    Alarm,
}

/// A console line as shown: its text, how far it is indented, and its parts by length.
struct Shown {
    text: String,
    indent: Pixels,
    parts: Vec<(usize, Part)>,
}

impl Shown {
    fn new(time: i64, line: ConsoleLine) -> Self {
        match line {
            ConsoleLine::Command { repo, text } => {
                let clock = Local
                    .timestamp_opt(time, 0)
                    .single()
                    .map(|time| time.format("%H:%M:%S").to_string())
                    .unwrap_or_default();
                let repo = format!(" [{repo}] ");
                Self {
                    parts: vec![
                        (clock.len(), Part::Clock),
                        (repo.len(), Part::Repo),
                        (text.len(), Part::Command),
                    ],
                    text: format!("{clock}{repo}{text}"),
                    indent: px(12.),
                }
            }
            ConsoleLine::Output { stream, text } => {
                let lower = text.to_ascii_lowercase();
                let part = if lower.starts_with("error")
                    || lower.starts_with("fatal")
                    || lower.contains("[rejected]")
                {
                    Part::Alarm
                } else if stream == Stream::Stderr {
                    Part::Quiet
                } else {
                    Part::Output
                };
                Self {
                    parts: vec![(text.len(), part)],
                    text,
                    indent: px(28.),
                }
            }
            ConsoleLine::Finished { code, duration } => {
                let text = fill(
                    t().command_failed,
                    &[
                        ("code", &code),
                        ("seconds", &format!("{:.1}", duration.as_secs_f32())),
                    ],
                );
                Self {
                    parts: vec![(text.len(), Part::Alarm)],
                    text,
                    indent: px(28.),
                }
            }
        }
    }

    /// The runs that draw the text, with `selected` on the selection color.
    fn runs(&self, selected: Option<std::ops::Range<usize>>, theme: &Theme) -> Vec<TextRun> {
        let mono = gpui::font(theme.mono_font.clone());
        let mut runs = Vec::new();
        let mut start = 0;
        for (len, part) in &self.parts {
            let end = start + len;
            let (color, weight): (Hsla, FontWeight) = match part {
                Part::Clock => (theme.text_muted, FontWeight::NORMAL),
                Part::Repo => (theme.brand, FontWeight::NORMAL),
                Part::Command => (theme.text, FontWeight::MEDIUM),
                Part::Output => (theme.text_secondary, FontWeight::NORMAL),
                Part::Quiet => (theme.text_muted, FontWeight::NORMAL),
                Part::Alarm => (theme.danger_text, FontWeight::NORMAL),
            };
            let font = Font {
                weight,
                ..mono.clone()
            };
            let mut cuts = vec![start, end];
            if let Some(selected) = &selected {
                cuts.extend([selected.start, selected.end]);
            }
            cuts.retain(|cut| (start..=end).contains(cut));
            cuts.sort_unstable();
            cuts.dedup();
            for pair in cuts.windows(2) {
                let inside = selected
                    .as_ref()
                    .is_some_and(|selected| selected.start <= pair[0] && pair[1] <= selected.end);
                runs.push(TextRun {
                    len: pair[1] - pair[0],
                    font: font.clone(),
                    color,
                    background_color: inside.then_some(theme.text_selection),
                    underline: None,
                    strikethrough: None,
                });
            }
            start = end;
        }
        runs
    }
}

/// Every git command the app ran for the project, with what it printed.
pub struct ConsoleView {
    project: Entity<Project>,
    /// Positions of the console lines worth showing.
    visible: Vec<usize>,
    /// The shown row with the most text and its length, which sets the width to scroll.
    longest: Option<(usize, usize)>,
    seen: usize,
    scroll: UniformListScrollHandle,
    selection: Option<TextSelection>,
    /// Whether the mouse is selecting text, its button still down.
    selecting: bool,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl Focusable for ConsoleView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Roughly how wide `text` is in columns of the monospaced font.
fn columns(text: &str) -> usize {
    text.chars()
        .map(|character| if character.is_ascii() { 1 } else { 2 })
        .sum()
}

impl ConsoleView {
    pub fn new(project: Entity<Project>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&project, |this, _, event, cx| {
            if *event == ProjectEvent::ConsoleChanged {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            project,
            visible: Vec::new(),
            longest: None,
            seen: 0,
            scroll: UniformListScrollHandle::new(),
            selection: None,
            selecting: false,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    pub fn line_count(&self) -> usize {
        self.visible.len()
    }

    pub fn scroll_handle(&self) -> gpui::ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let follow = self.visible.is_empty() || self.at_bottom();
        let console = self.project.read(cx).console().clone();
        let total = console.len();
        if total < self.seen {
            self.visible.clear();
            self.longest = None;
            self.seen = 0;
            self.selection = None;
        }
        let lines = console.lines(self.seen..total);
        for (offset, (_, line)) in lines.iter().enumerate() {
            let length = match line {
                ConsoleLine::Finished { code: 0, .. } => continue,
                ConsoleLine::Command { repo, text } => 12 + columns(repo) + columns(text),
                ConsoleLine::Output { text, .. } => 2 + columns(text),
                ConsoleLine::Finished { .. } => 40,
            };
            let row = self.visible.len();
            self.visible.push(self.seen + offset);
            if self.longest.is_none_or(|(_, longest)| length > longest) {
                self.longest = Some((row, length));
            }
        }
        self.seen = total;
        if follow && !self.visible.is_empty() {
            self.scroll_to_end();
        }
        cx.notify();
    }

    /// Whether the last line was in view, so new lines should keep it there.
    fn at_bottom(&self) -> bool {
        let handle = self.scroll_handle();
        -handle.offset().y >= handle.max_offset().y - px(4.)
    }

    fn scroll_to_end(&self) {
        if let Some(last) = self.visible.len().checked_sub(1) {
            self.scroll.scroll_to_item(last, ScrollStrategy::Bottom);
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.project.read(cx).console().clear();
        self.visible.clear();
        self.longest = None;
        self.seen = 0;
        self.selection = None;
        self.selecting = false;
        cx.notify();
    }

    /// Row `row` as shown.
    fn shown(&self, row: usize, cx: &App) -> Option<Shown> {
        let index = *self.visible.get(row)?;
        let console = self.project.read(cx).console().clone();
        let (time, line) = console.lines(index..index + 1).into_iter().next()?;
        Some(Shown::new(time, line))
    }

    pub fn selection(&self) -> Option<TextSelection> {
        self.selection
    }

    /// The selected text, as copying takes it.
    pub fn selected_text(&self, cx: &App) -> Option<String> {
        let selection = self.selection.filter(|selection| !selection.is_empty())?;
        Some(selection.text(|row| {
            Cow::Owned(
                self.shown(row as usize, cx)
                    .expect("the selected rows are shown")
                    .text,
            )
        }))
    }

    /// The place of the text under `position`. While `dragging`, a position above or below
    /// the lines is the start of the first one or the end of the last.
    pub fn place_at(
        &self,
        position: Point<Pixels>,
        dragging: bool,
        window: &mut Window,
        cx: &App,
    ) -> Option<Place> {
        let last = self.visible.len().checked_sub(1)?;
        let handle = self.scroll_handle();
        let bounds = handle.bounds();
        let scrolled = handle.offset();
        let theme = cx.theme();
        let row = ((position.y - bounds.top() - LIST_PADDING - scrolled.y)
            / theme.code_line_height)
            .floor();
        let row = if row < 0. {
            return dragging.then(|| Place::new(0, 0));
        } else if row as usize > last {
            let end = self.shown(last, cx)?.text.len();
            return dragging.then(|| Place::new(last as u32, end));
        } else {
            row as usize
        };
        let shown = self.shown(row, cx)?;
        let x = position.x - bounds.left() - scrolled.x - shown.indent;
        let offset = if x <= px(0.) || shown.text.is_empty() {
            0
        } else {
            let runs = shown.runs(None, cx.theme());
            window
                .text_system()
                .shape_line(shown.text.into(), theme.code_font_size, &runs, None)
                .closest_index_for_x(x)
        };
        Some(Place::new(row as u32, offset))
    }

    /// Starts selecting where the mouse went down: stretching the selection with shift, a
    /// word on a double click, a line on a triple click.
    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let Some(place) = self.place_at(event.position, false, window, cx) else {
            self.selection = None;
            cx.notify();
            return;
        };
        self.selecting = true;
        let text = || {
            self.shown(place.row as usize, cx)
                .expect("the row under the mouse is shown")
                .text
        };
        self.selection = Some(match self.selection {
            Some(selection) if event.modifiers.shift => TextSelection::new(selection.anchor, place),
            _ if event.click_count == 2 => {
                let word = word_at(&text(), place.offset);
                TextSelection::new(
                    Place::new(place.row, word.start),
                    Place::new(place.row, word.end),
                )
            }
            _ if event.click_count >= 3 => {
                let end = if (place.row as usize) + 1 < self.visible.len() {
                    Place::new(place.row + 1, 0)
                } else {
                    Place::new(place.row, text().len())
                };
                TextSelection::new(Place::new(place.row, 0), end)
            }
            _ => TextSelection::at(place),
        });
        cx.notify();
    }

    /// Stretches the selection to where the mouse is, scrolling when it is past the top or the
    /// bottom of the lines.
    fn drag(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if let Some(place) = self.place_at(position, true, window, cx)
            && let Some(selection) = &mut self.selection
        {
            selection.head = place;
        }
        let handle = self.scroll_handle();
        let bounds = handle.bounds();
        let overshoot = if position.y < bounds.top() {
            position.y - bounds.top()
        } else if position.y > bounds.bottom() {
            position.y - bounds.bottom()
        } else {
            px(0.)
        };
        if overshoot != px(0.) {
            let offset = handle.offset();
            let y = (offset.y - overshoot)
                .max(-handle.max_offset().y)
                .min(px(0.));
            handle.set_offset(point(offset.x, y));
        }
        cx.notify();
    }

    fn copy(&mut self, _: &ui::Copy, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text(cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all(&mut self, _: &ui::SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.visible.len().checked_sub(1) else {
            return;
        };
        let end = self
            .shown(last, cx)
            .expect("the last row is shown")
            .text
            .len();
        self.selection = Some(TextSelection::new(
            Place::new(0, 0),
            Place::new(last as u32, end),
        ));
        cx.notify();
    }

    fn render_line(&self, row: usize, theme: &Theme, cx: &App) -> AnyElement {
        let Some(shown) = self.shown(row, cx) else {
            return div().h(theme.code_line_height).into_any_element();
        };
        let selected = self
            .selection
            .and_then(|selection| selection.covers(row as u32, shown.text.len()));
        let runs = shown.runs(selected, theme);
        div()
            .h(theme.code_line_height)
            .pl(shown.indent)
            .pr(px(16.))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .font_family(theme.mono_font.clone())
            .text_size(theme.code_font_size)
            .child(StyledText::new(shown.text).with_runs(runs))
            .into_any_element()
    }

    /// Where the mouse selects text: over the lines, and anywhere while its button is down.
    fn render_mouse_area(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let selecting = self.selecting;
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.set_cursor_style(CursorStyle::IBeam, &hitbox);
                let pressed = view.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    pressed
                        .update(cx, |this, cx| this.press(event, window, cx))
                        .ok();
                });
                if !selecting {
                    return;
                }
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.pressed_button != Some(MouseButton::Left)
                    {
                        return;
                    }
                    moved
                        .update(cx, |this, cx| this.drag(event.position, window, cx))
                        .ok();
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        view.update(cx, |this, cx| {
                            this.selecting = false;
                            cx.notify();
                        })
                        .ok();
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Render for ConsoleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.visible.len();
        let scroll_handle = self.scroll_handle();
        let vertical = ui::vertical_scrollbar("console-scrollbar", &scroll_handle, window, cx);
        let horizontal =
            ui::horizontal_scrollbar("console-scrollbar-x", &scroll_handle, window, cx);
        let toolbar = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .w(px(36.))
            .py(px(6.))
            .border_r_1()
            .border_color(theme.border)
            .child(
                Button::new("console-to-end")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowDownToLine)
                    .tooltip(t().scroll_to_end)
                    .disabled(count == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scroll_to_end();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("clear-console")
                    .ghost()
                    .small()
                    .icon(IconName::Trash2)
                    .tooltip(t().clear_console)
                    .disabled(count == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
            );
        let body = if count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.text_muted)
                .child(t().console_empty)
                .into_any_element()
        } else {
            let longest = self.longest.map(|(row, _)| row);
            div()
                .id("console-body")
                .debug_selector(|| "console-body".into())
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(
                    uniform_list(
                        "console-lines",
                        count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|row| this.render_line(row, &theme, cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .with_width_from_item(longest)
                    .track_scroll(&self.scroll)
                    .size_full()
                    .py(LIST_PADDING),
                )
                .child(self.render_mouse_area(cx))
                .child(vertical)
                .child(horizontal)
                .into_any_element()
        };
        let mut context = KeyContext::default();
        context.add("Console");
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .size_full()
            .flex()
            .child(toolbar)
            .child(body)
    }
}
