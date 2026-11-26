use std::sync::Arc;

use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Image, IntoElement,
    KeyContext, Pixels, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};

use crate::actions::{Cancel, Confirm, SelectNext, SelectPrevious};
use crate::{
    ActiveTheme, CheckState, Checkbox, Icon, IconName, InputField, TextInput, TextInputEvent,
    popover_panel,
};

#[derive(Clone, Debug)]
pub struct PickerOption {
    pub value: SharedString,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub icon: Option<IconName>,
    /// A picture in its own colors in place of the icon, such as the mark of a kind of file.
    pub image: Option<Arc<Image>>,
}

impl PickerOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            detail: None,
            icon: None,
            image: None,
        }
    }

    pub fn image(mut self, image: Arc<Image>) -> Self {
        self.image = Some(image);
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerEvent {
    /// The chosen values, in the order of the options.
    Changed(Vec<SharedString>),
}

const ROW_HEIGHT: Pixels = px(26.);

/// A searchable list of options in a popover, where the user ticks one or several.
pub struct Picker {
    search: Entity<TextInput>,
    options: Vec<PickerOption>,
    chosen: Vec<SharedString>,
    multiple: bool,
    visible: Vec<usize>,
    highlighted: Option<usize>,
    empty_text: SharedString,
    width: Pixels,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PickerEvent> for Picker {}
impl EventEmitter<DismissEvent> for Picker {}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Picker {
    pub fn new(
        options: Vec<PickerOption>,
        chosen: Vec<SharedString>,
        multiple: bool,
        placeholder: impl Into<SharedString>,
        empty_text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder.into();
        let search = cx.new(|cx| TextInput::new(window, cx).with_placeholder(placeholder));
        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => this.refilter(cx),
                TextInputEvent::Submitted => this.toggle_highlighted(cx),
                _ => {}
            }),
        ];
        let mut picker = Self {
            search,
            options,
            chosen,
            multiple,
            visible: Vec::new(),
            highlighted: None,
            empty_text: empty_text.into(),
            width: px(300.),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        picker.refilter(cx);
        picker.highlight_chosen();
        picker
    }

    /// Where a single choice is already made, starts on it, scrolled into view, as a list
    /// that picks one thing opens at the thing picked.
    fn highlight_chosen(&mut self) {
        if self.multiple {
            return;
        }
        let Some(row) = self.visible.iter().position(|option| {
            self.chosen
                .first()
                .is_some_and(|chosen| self.options[*option].value == *chosen)
        }) else {
            return;
        };
        self.highlighted = Some(row);
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// Lets the picker accept a value typed into the search that is not among the options.
    pub fn typed_value(&self, cx: &App) -> SharedString {
        self.search.read(cx).text().trim().to_owned().into()
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().trim().to_lowercase();
        self.visible = self
            .options
            .iter()
            .enumerate()
            .filter(|(_, option)| {
                query.is_empty()
                    || option.label.to_lowercase().contains(&query)
                    || option
                        .detail
                        .as_ref()
                        .is_some_and(|detail| detail.to_lowercase().contains(&query))
            })
            .map(|(index, _)| index)
            .collect();
        self.highlighted = (!self.visible.is_empty()).then_some(0);
        cx.notify();
    }

    fn toggle(&mut self, option: usize, cx: &mut Context<Self>) {
        let value = self.options[option].value.clone();
        if self.multiple {
            if let Some(position) = self.chosen.iter().position(|chosen| *chosen == value) {
                self.chosen.remove(position);
            } else {
                self.chosen.push(value);
            }
        } else {
            self.chosen = vec![value];
        }
        let order: Vec<SharedString> = self
            .options
            .iter()
            .filter(|option| self.chosen.contains(&option.value))
            .map(|option| option.value.clone())
            .collect();
        self.chosen = order.clone();
        cx.emit(PickerEvent::Changed(order));
        if !self.multiple {
            cx.emit(DismissEvent);
        }
        cx.notify();
    }

    fn toggle_highlighted(&mut self, cx: &mut Context<Self>) {
        if let Some(highlighted) = self.highlighted
            && let Some(option) = self.visible.get(highlighted).copied()
        {
            self.toggle(option, cx);
        }
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let next = match self.highlighted {
            Some(index) => {
                (index as isize + delta).rem_euclid(self.visible.len() as isize) as usize
            }
            None => 0,
        };
        self.highlighted = Some(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.visible.len();
        let height = (ROW_HEIGHT * count.min(10) as f32).max(ROW_HEIGHT);
        let mut context = KeyContext::default();
        context.add("Picker");
        popover_panel(cx)
            .key_context(context)
            .w(self.width)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_highlight(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_highlight(-1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, _, cx| this.toggle_highlighted(cx)))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .child(
                div().p(px(6.)).child(
                    InputField::new(&self.search)
                        .icon(IconName::Search)
                        .height(px(28.)),
                ),
            )
            .child(match count {
                0 => div()
                    .px(px(12.))
                    .py(px(10.))
                    .text_color(theme.text_muted)
                    .child(self.empty_text.clone())
                    .into_any_element(),
                _ => div()
                    .h(height)
                    .px(px(4.))
                    .pb(px(4.))
                    .child(
                        uniform_list(
                            "picker-options",
                            count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                let theme = cx.theme().clone();
                                range
                                    .map(|row| {
                                        let index = this.visible[row];
                                        let option = &this.options[index];
                                        let chosen = this.chosen.contains(&option.value);
                                        let highlighted = this.highlighted == Some(row);
                                        div()
                                            .id(("picker-option", row))
                                            .debug_selector(move || format!("picker-option-{row}"))
                                            .w_full()
                                            .h(ROW_HEIGHT)
                                            .px(px(8.))
                                            .rounded(px(4.))
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .when(highlighted, |this| this.bg(theme.hover))
                                            .when(this.multiple, |this| {
                                                this.child(Checkbox::new(
                                                    ("picker-check", row),
                                                    CheckState::from_bool(chosen),
                                                ))
                                            })
                                            .when(!this.multiple, |this| {
                                                this.child(div().w(px(14.)).flex_none().when(
                                                    chosen,
                                                    |this| {
                                                        this.child(
                                                            Icon::new(IconName::Check)
                                                                .size(px(14.)),
                                                        )
                                                    },
                                                ))
                                            })
                                            .when_some(option.icon, |this, icon| {
                                                this.child(
                                                    Icon::new(icon)
                                                        .size(px(14.))
                                                        .text_color(theme.text_muted),
                                                )
                                            })
                                            .when_some(option.image.clone(), |this, image| {
                                                this.child(img(image).flex_none().size(px(14.)))
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(option.label.clone()),
                                            )
                                            .when_some(option.detail.clone(), |this, detail| {
                                                this.child(
                                                    div()
                                                        .flex_none()
                                                        .max_w(px(140.))
                                                        .truncate()
                                                        .text_size(px(12.))
                                                        .text_color(theme.text_muted)
                                                        .child(detail),
                                                )
                                            })
                                            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                                if this.highlighted != Some(row) {
                                                    this.highlighted = Some(row);
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle(index, cx)
                                            }))
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    )
                    .into_any_element(),
            })
    }
}
