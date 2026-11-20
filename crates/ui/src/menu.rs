use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyContext, MouseButton, Pixels, Render, SharedString, Subscription,
    Window, anchored, canvas, deferred, div, prelude::*, px,
};

use crate::actions::{Cancel, Collapse, Confirm, Expand, SelectNext, SelectPrevious};
use crate::{ActiveTheme, Icon, IconName};

pub type MenuHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub enum MenuItem {
    Entry {
        label: SharedString,
        icon: Option<IconName>,
        shortcut: Option<SharedString>,
        checked: Option<bool>,
        disabled: bool,
        /// Why the entry can't be picked, shown while the pointer is over it.
        reason: Option<SharedString>,
        handler: MenuHandler,
    },
    Submenu {
        label: SharedString,
        icon: Option<IconName>,
        items: Vec<MenuItem>,
    },
    Header(SharedString),
    Separator,
}

impl MenuItem {
    fn is_selectable(&self) -> bool {
        match self {
            MenuItem::Entry { disabled, .. } => !disabled,
            MenuItem::Submenu { items, .. } => !items.is_empty(),
            MenuItem::Header(_) | MenuItem::Separator => false,
        }
    }
}

/// Collects the items of a menu.
#[derive(Default)]
pub struct MenuBuilder {
    items: Vec<MenuItem>,
}

impl MenuBuilder {
    pub fn entry(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.items.push(MenuItem::Entry {
            label: label.into(),
            icon: None,
            shortcut: None,
            checked: None,
            disabled: false,
            reason: None,
            handler: Rc::new(handler),
        });
        self
    }

    /// Adds an entry that can't be picked when there is a `reason`, which shows while the
    /// pointer is over it.
    pub fn entry_unless(
        mut self,
        label: impl Into<SharedString>,
        icon: Option<IconName>,
        shortcut: Option<&str>,
        reason: Option<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.items.push(MenuItem::Entry {
            label: label.into(),
            icon,
            shortcut: shortcut.map(|shortcut| SharedString::from(shortcut.to_owned())),
            checked: None,
            disabled: reason.is_some(),
            reason,
            handler: Rc::new(handler),
        });
        self
    }

    /// Adds an entry with every option spelled out.
    pub fn item(mut self, item: MenuItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn entry_with(
        mut self,
        label: impl Into<SharedString>,
        icon: Option<IconName>,
        shortcut: Option<&str>,
        disabled: bool,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.items.push(MenuItem::Entry {
            label: label.into(),
            icon,
            shortcut: shortcut.map(|shortcut| SharedString::from(shortcut.to_owned())),
            checked: None,
            disabled,
            reason: None,
            handler: Rc::new(handler),
        });
        self
    }

    pub fn toggle(
        mut self,
        label: impl Into<SharedString>,
        checked: bool,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.items.push(MenuItem::Entry {
            label: label.into(),
            icon: None,
            shortcut: None,
            checked: Some(checked),
            disabled: false,
            reason: None,
            handler: Rc::new(handler),
        });
        self
    }

    pub fn submenu(
        mut self,
        label: impl Into<SharedString>,
        build: impl FnOnce(MenuBuilder) -> MenuBuilder,
    ) -> Self {
        self.items.push(MenuItem::Submenu {
            label: label.into(),
            icon: None,
            items: build(MenuBuilder::default()).items,
        });
        self
    }

    pub fn header(mut self, label: impl Into<SharedString>) -> Self {
        self.items.push(MenuItem::Header(label.into()));
        self
    }

    pub fn separator(mut self) -> Self {
        if !matches!(self.items.last(), None | Some(MenuItem::Separator)) {
            self.items.push(MenuItem::Separator);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// A list of commands in a floating panel: context menus, dropdowns and their submenus.
pub struct Menu {
    items: Vec<MenuItem>,
    focus_handle: FocusHandle,
    highlighted: Option<usize>,
    submenu: Option<(usize, Entity<Menu>, Subscription)>,
    item_bounds: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    min_width: Pixels,
}

impl EventEmitter<DismissEvent> for Menu {}

impl Focusable for Menu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Menu {
    pub fn build(
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(MenuBuilder) -> MenuBuilder,
    ) -> Entity<Menu> {
        let items = build(MenuBuilder::default()).items;
        Self::from_items(items, window, cx)
    }

    fn from_items(mut items: Vec<MenuItem>, _: &mut Window, cx: &mut App) -> Entity<Menu> {
        while matches!(items.last(), Some(MenuItem::Separator)) {
            items.pop();
        }
        cx.new(|cx| Menu {
            item_bounds: Rc::new(RefCell::new(vec![Bounds::default(); items.len()])),
            items,
            focus_handle: cx.focus_handle(),
            highlighted: None,
            submenu: None,
            min_width: px(200.),
        })
    }

    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = width;
        self
    }

    /// The label of each entry and submenu, top to bottom, with whether it can be picked.
    pub fn entries(&self) -> Vec<(SharedString, bool)> {
        self.items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Entry {
                    label, disabled, ..
                } => Some((label.clone(), !disabled)),
                MenuItem::Submenu { label, items, .. } => Some((label.clone(), !items.is_empty())),
                MenuItem::Header(_) | MenuItem::Separator => None,
            })
            .collect()
    }

    /// Why the entry labeled `label` can't be picked, when it says.
    pub fn reason(&self, label: &str) -> Option<SharedString> {
        self.items.iter().find_map(|item| match item {
            MenuItem::Entry {
                label: text,
                reason,
                ..
            } if text.as_ref() == label => reason.clone(),
            _ => None,
        })
    }

    /// Picks the entry labeled `label`, as clicking it would. Panics when no entry has that
    /// label.
    pub fn pick(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = self
            .items
            .iter()
            .position(|item| match item {
                MenuItem::Entry { label: text, .. } | MenuItem::Submenu { label: text, .. } => {
                    text.as_ref() == label
                }
                MenuItem::Header(_) | MenuItem::Separator => false,
            })
            .unwrap_or_else(|| panic!("the menu has no entry labeled {label}"));
        self.activate(index, window, cx);
    }

    /// Highlights the first item that can be picked, for menus opened from the keyboard.
    pub fn highlight_first(&mut self, cx: &mut Context<Self>) {
        self.highlighted = None;
        self.move_highlight(1, cx);
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_highlight(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_highlight(-1, cx);
    }

    fn move_highlight(&mut self, direction: isize, cx: &mut Context<Self>) {
        let count = self.items.len() as isize;
        if count == 0 {
            return;
        }
        let mut index = self
            .highlighted
            .map_or(if direction > 0 { -1 } else { count }, |index| {
                index as isize
            });
        for _ in 0..count {
            index = (index + direction).rem_euclid(count);
            if self.items[index as usize].is_selectable() {
                self.highlighted = Some(index as usize);
                self.submenu = None;
                cx.notify();
                return;
            }
        }
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.highlighted {
            self.activate(index, window, cx);
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn expand(&mut self, _: &Expand, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.highlighted
            && matches!(self.items[index], MenuItem::Submenu { .. })
        {
            self.open_submenu(index, true, window, cx);
        }
    }

    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        cx.propagate();
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match &self.items[index] {
            MenuItem::Entry {
                disabled: false,
                handler,
                ..
            } => {
                let handler = handler.clone();
                cx.emit(DismissEvent);
                handler(window, cx);
            }
            MenuItem::Submenu { .. } => self.open_submenu(index, true, window, cx),
            _ => {}
        }
    }

    fn open_submenu(
        &mut self,
        index: usize,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .submenu
            .as_ref()
            .is_some_and(|(open, _, _)| *open == index)
        {
            if focus && let Some((_, menu, _)) = &self.submenu {
                menu.update(cx, |menu, cx| {
                    menu.move_highlight(1, cx);
                    window.focus(&menu.focus_handle, cx);
                });
            }
            return;
        }
        let MenuItem::Submenu { items, .. } = &mut self.items[index] else {
            return;
        };
        let items = std::mem::take(items);
        let submenu = Menu::from_items(items, window, cx);
        let subscription =
            cx.subscribe_in(&submenu, window, |this, _, _: &DismissEvent, window, cx| {
                this.restore_submenu(window, cx);
                cx.emit(DismissEvent);
            });
        if focus {
            submenu.update(cx, |menu, cx| {
                menu.move_highlight(1, cx);
                window.focus(&menu.focus_handle, cx);
            });
        }
        self.restore_submenu(window, cx);
        self.submenu = Some((index, submenu, subscription));
        cx.notify();
    }

    /// Gives the items of an open submenu back to their entry before it closes.
    fn restore_submenu(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((index, menu, _)) = self.submenu.take() {
            let items = menu.update(cx, |menu, _| std::mem::take(&mut menu.items));
            if let MenuItem::Submenu { items: slot, .. } = &mut self.items[index] {
                *slot = items;
            }
        }
    }

    fn hover(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.highlighted == Some(index) {
            return;
        }
        self.highlighted = self.items[index].is_selectable().then_some(index);
        if matches!(self.items[index], MenuItem::Submenu { .. }) {
            self.open_submenu(index, false, window, cx);
        } else {
            self.restore_submenu(window, cx);
        }
        cx.notify();
    }

    /// Whether any item shows an icon, so items without one keep its place and labels line up.
    fn has_icons(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item,
                MenuItem::Entry { icon: Some(_), .. } | MenuItem::Submenu { icon: Some(_), .. }
            )
        })
    }

    fn render_item(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let icon_slot = self.has_icons();
        let item_bounds = self.item_bounds.clone();
        let measure = canvas(
            move |bounds, _, _| {
                if let Some(slot) = item_bounds.borrow_mut().get_mut(index) {
                    *slot = bounds;
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        match &self.items[index] {
            MenuItem::Separator => div()
                .my(px(4.))
                .mx(px(-4.))
                .h(px(1.))
                .bg(theme.border)
                .into_any_element(),
            MenuItem::Header(label) => div()
                .px(px(8.))
                .pt(px(6.))
                .pb(px(2.))
                .text_size(px(11.))
                .text_color(theme.text_muted)
                .child(label.clone())
                .into_any_element(),
            MenuItem::Entry {
                label,
                icon,
                shortcut,
                checked,
                disabled,
                reason,
                ..
            } => {
                let highlighted = self.highlighted == Some(index);
                let disabled = *disabled;
                let reason = reason.clone();
                div()
                    .id(("menu-item", index))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .text_size(px(13.))
                    .text_color(if disabled {
                        theme.text_disabled
                    } else {
                        theme.text
                    })
                    .when(highlighted, |this| this.bg(theme.hover))
                    .child(measure)
                    .when_some(*checked, |this, checked| {
                        this.child(div().w(px(14.)).flex_none().when(checked, |this| {
                            this.child(Icon::new(IconName::Check).size(px(14.)))
                        }))
                    })
                    .when_some(*icon, |this, icon| {
                        this.child(
                            Icon::new(icon)
                                .size(px(14.))
                                .text_color(theme.text_secondary),
                        )
                    })
                    .when(icon.is_none() && icon_slot, |this| {
                        this.child(div().flex_none().w(px(14.)))
                    })
                    .child(div().flex_1().whitespace_nowrap().child(label.clone()))
                    .when_some(shortcut.clone(), |this, shortcut| {
                        this.child(
                            div()
                                .text_color(theme.text_muted)
                                .text_size(px(12.))
                                .child(shortcut),
                        )
                    })
                    .on_mouse_move(
                        cx.listener(move |this, _, window, cx| this.hover(index, window, cx)),
                    )
                    .when(!disabled, |this| {
                        this.on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.activate(index, window, cx)
                            }),
                        )
                    })
                    .when_some(reason, |this, reason| {
                        this.tooltip(crate::Tooltip::text(reason))
                    })
                    .into_any_element()
            }
            MenuItem::Submenu { label, icon, .. } => {
                let highlighted = self.highlighted == Some(index);
                div()
                    .id(("menu-item", index))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .text_size(px(13.))
                    .text_color(theme.text)
                    .when(highlighted, |this| this.bg(theme.hover))
                    .child(measure)
                    .when_some(*icon, |this, icon| {
                        this.child(
                            Icon::new(icon)
                                .size(px(14.))
                                .text_color(theme.text_secondary),
                        )
                    })
                    .when(icon.is_none() && icon_slot, |this| {
                        this.child(div().flex_none().w(px(14.)))
                    })
                    .child(div().flex_1().whitespace_nowrap().child(label.clone()))
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size(px(14.))
                            .text_color(theme.text_muted),
                    )
                    .on_mouse_move(
                        cx.listener(move |this, _, window, cx| this.hover(index, window, cx)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_submenu(index, true, window, cx)
                    }))
                    .into_any_element()
            }
        }
    }
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let items: Vec<AnyElement> = (0..self.items.len())
            .map(|index| self.render_item(index, cx))
            .collect();
        let submenu = self.submenu.as_ref().map(|(index, menu, _)| {
            let target = self
                .item_bounds
                .borrow()
                .get(*index)
                .copied()
                .unwrap_or_default();
            deferred(
                anchored()
                    .attach(target, Anchor::TopRight)
                    .offset(gpui::point(px(4.), px(-5.)))
                    .child(menu.clone()),
            )
            .with_priority(2)
        });
        let mut context = KeyContext::default();
        context.add("Menu");
        div()
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::collapse))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.submenu.is_none() {
                    cx.emit(DismissEvent);
                }
            }))
            .flex()
            .flex_col()
            .min_w(self.min_width)
            .p(px(4.))
            .rounded(px(8.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow(theme.popover_shadow())
            .font_family(theme.font.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(items)
            .children(submenu)
    }
}
