use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Task, Window, deferred,
    div, prelude::*, px,
};

use crate::{ActiveTheme, Button, Icon, IconName};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Info,
    Error,
}

pub type ToastHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A link under a notice's text; clicking it runs `handler` and closes the notice.
#[derive(Clone)]
pub struct ToastAction {
    pub label: SharedString,
    pub handler: ToastHandler,
}

impl ToastAction {
    pub fn new(
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            handler: Rc::new(handler),
        }
    }
}

#[derive(Clone)]
struct Toast {
    id: usize,
    kind: ToastKind,
    title: SharedString,
    detail: Option<SharedString>,
    actions: Vec<ToastAction>,
}

/// Lines of a notice's detail shown before the rest is cut.
const DETAIL_LINES: usize = 8;

/// Short notices about finished work, stacked in the bottom right corner. Errors stay until
/// closed; the rest leave by themselves.
pub struct Toasts {
    toasts: Vec<Toast>,
    next_id: usize,
    timers: Vec<(usize, Task<()>)>,
}

impl Toasts {
    pub fn new() -> Self {
        Self {
            toasts: Vec::new(),
            next_id: 0,
            timers: Vec::new(),
        }
    }

    pub fn show(
        &mut self,
        kind: ToastKind,
        title: impl Into<SharedString>,
        detail: Option<SharedString>,
        actions: Vec<ToastAction>,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        self.toasts.push(Toast {
            id,
            kind,
            title: title.into(),
            detail: detail.map(|detail| shorten(&detail)),
            actions,
        });
        while self.toasts.len() > 4 {
            let removed = self.toasts.remove(0);
            self.timers.retain(|(timer, _)| *timer != removed.id);
        }
        if kind != ToastKind::Error {
            let timer = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(6)).await;
                this.update(cx, |this, cx| this.dismiss(id, cx)).ok();
            });
            self.timers.push((id, timer));
        }
        cx.notify();
    }

    pub fn dismiss(&mut self, id: usize, cx: &mut Context<Self>) {
        self.toasts.retain(|toast| toast.id != id);
        self.timers.retain(|(timer, _)| *timer != id);
        cx.notify();
    }

    /// The titles shown, oldest first.
    pub fn titles(&self) -> Vec<SharedString> {
        self.toasts
            .iter()
            .map(|toast| toast.title.clone())
            .collect()
    }

    /// The kind, title and detail of each notice shown, oldest first.
    pub fn shown(&self) -> Vec<(ToastKind, SharedString, Option<SharedString>)> {
        self.toasts
            .iter()
            .map(|toast| (toast.kind, toast.title.clone(), toast.detail.clone()))
            .collect()
    }
}

impl Default for Toasts {
    fn default() -> Self {
        Self::new()
    }
}

fn shorten(detail: &str) -> SharedString {
    let lines: Vec<&str> = detail.trim_end().lines().collect();
    if lines.len() <= DETAIL_LINES {
        return SharedString::from(detail.trim_end().to_owned());
    }
    format!("{}\n…", lines[..DETAIL_LINES].join("\n")).into()
}

impl Render for Toasts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let toasts: Vec<AnyElement> = self
            .toasts
            .iter()
            .map(|toast| {
                let (icon, color) = match toast.kind {
                    ToastKind::Success => (IconName::CircleCheck, theme.success_text),
                    ToastKind::Info => (IconName::Info, theme.accent_text),
                    ToastKind::Error => (IconName::CircleAlert, theme.danger_text),
                };
                let id = toast.id;
                let actions: Vec<AnyElement> = toast
                    .actions
                    .iter()
                    .enumerate()
                    .map(|(index, action)| {
                        let handler = action.handler.clone();
                        let label = action.label.clone();
                        div()
                            .id(("toast-action", id * 8 + index))
                            .debug_selector(move || format!("toast-action-{label}"))
                            .text_size(px(12.))
                            .text_color(theme.accent_text)
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .child(action.label.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.dismiss(id, cx);
                                handler(window, cx);
                            }))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .id(("toast", id))
                    .debug_selector(move || format!("toast-{id}"))
                    .w(px(360.))
                    .flex()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .shadow(theme.popover_shadow())
                    .child(Icon::new(icon).size(px(16.)).text_color(color).mt(px(1.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(div().text_color(theme.text).child(toast.title.clone()))
                            .when_some(toast.detail.clone(), |this, detail| {
                                this.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme.text_secondary)
                                        .whitespace_normal()
                                        .child(detail),
                                )
                            })
                            .when(!actions.is_empty(), |this| {
                                this.child(div().flex().gap(px(14.)).mt(px(4.)).children(actions))
                            }),
                    )
                    .child(
                        Button::new(("toast-close", id))
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx))),
                    )
                    .into_any_element()
            })
            .collect();
        deferred(
            div()
                .absolute()
                .bottom(px(20.))
                .right(px(20.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .font_family(theme.font.clone())
                .text_size(px(13.))
                .children(toasts),
        )
        .with_priority(2)
    }
}

/// Opens a notice from anywhere that can reach the window's toasts.
pub fn notify(
    toasts: &Entity<Toasts>,
    kind: ToastKind,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    cx: &mut App,
) {
    let title = title.into();
    toasts.update(cx, |toasts, cx| {
        toasts.show(kind, title, detail, Vec::new(), cx)
    });
}
