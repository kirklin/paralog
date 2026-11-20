use chrono::{Local, TimeZone};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement,
    ListHorizontalSizingBehavior, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use ui::{ActiveTheme, Button, IconName, Theme};
use vcs::command::{ConsoleLine, Stream};

use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};

const ROW_HEIGHT: gpui::Pixels = px(20.);

/// Every git command the app ran for the project, with what it printed.
pub struct ConsoleView {
    project: Entity<Project>,
    /// Positions of the console lines worth showing.
    visible: Vec<usize>,
    /// The shown row with the most text and its length, which sets the width to scroll.
    longest: Option<(usize, usize)>,
    seen: usize,
    scroll: UniformListScrollHandle,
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
        let handle = self.scroll.0.borrow().base_handle.clone();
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
        cx.notify();
    }

    fn render_line(&self, row: usize, theme: &Theme, cx: &App) -> AnyElement {
        let index = self.visible[row];
        let console = self.project.read(cx).console().clone();
        let Some((time, line)) = console.lines(index..index + 1).into_iter().next() else {
            return div().h(ROW_HEIGHT).into_any_element();
        };
        let base = div()
            .h(ROW_HEIGHT)
            .pl(px(12.))
            .pr(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .whitespace_nowrap()
            .font_family(theme.mono_font.clone())
            .text_size(px(12.));
        match line {
            ConsoleLine::Command { repo, text } => {
                let clock = Local
                    .timestamp_opt(time, 0)
                    .single()
                    .map(|time| time.format("%H:%M:%S").to_string())
                    .unwrap_or_default();
                base.child(div().text_color(theme.text_muted).child(clock))
                    .child(div().text_color(theme.brand).child(format!("[{repo}]")))
                    .child(
                        div()
                            .text_color(theme.text)
                            .font_weight(FontWeight::MEDIUM)
                            .child(text),
                    )
                    .into_any_element()
            }
            ConsoleLine::Output { stream, text } => {
                let lower = text.to_ascii_lowercase();
                let alarming = lower.starts_with("error")
                    || lower.starts_with("fatal")
                    || lower.contains("[rejected]");
                let color = if alarming {
                    theme.danger_text
                } else if stream == Stream::Stderr {
                    theme.text_muted
                } else {
                    theme.text_secondary
                };
                base.pl(px(28.))
                    .text_color(color)
                    .child(SharedString::from(text))
                    .into_any_element()
            }
            ConsoleLine::Finished { code, duration } => base
                .pl(px(28.))
                .text_color(theme.danger_text)
                .child(fill(
                    t().command_failed,
                    &[
                        ("code", &code),
                        ("seconds", &format!("{:.1}", duration.as_secs_f32())),
                    ],
                ))
                .into_any_element(),
        }
    }
}

impl Render for ConsoleView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.visible.len();
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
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
                    .py(px(6.)),
                )
                .child(vertical)
                .child(horizontal)
                .into_any_element()
        };
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .child(toolbar)
            .child(body)
    }
}
