use gpui::{
    App, ClipboardItem, Context, FocusHandle, Focusable, FontWeight, IntoElement, KeyBinding,
    KeyContext, Render, SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, IconName};

use crate::i18n::{fill, t};
use crate::menus::CloseWindow;
use crate::settings::{self, SettingsStore};
use crate::welcome::logo;

pub fn bind_keys(cx: &mut App) {
    let context = Some("About");
    cx.bind_keys([
        KeyBinding::new("cmd-w", CloseWindow, context),
        KeyBinding::new("escape", CloseWindow, context),
    ]);
}

/// What the about window knows of the Git program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitVersion {
    Reading,
    Found(String),
    /// Running the program failed.
    Failed,
}

/// The window that tells the version of the app and of the Git program it runs.
pub struct About {
    focus_handle: FocusHandle,
    git: GitVersion,
    copied: bool,
    _read: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl About {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let program = vcs::command::program();
        let version = cx.background_spawn(async move { vcs::command::version(&program) });
        let read = cx.spawn(async move |this, cx| {
            let git = match version.await {
                Ok(version) => GitVersion::Found(version),
                Err(_) => GitVersion::Failed,
            };
            this.update(cx, |this, cx| {
                this.git = git;
                cx.notify();
            })
            .ok();
        });
        let subscriptions = vec![
            cx.observe_global_in::<SettingsStore>(window, |_, window, cx| {
                settings::apply_theme(window, cx)
            }),
            cx.observe_window_appearance(window, |_, window, cx| settings::apply_theme(window, cx)),
        ];
        Self {
            focus_handle,
            git: GitVersion::Reading,
            copied: false,
            _read: read,
            _subscriptions: subscriptions,
        }
    }

    pub fn git(&self) -> &GitVersion {
        &self.git
    }

    /// The lines the window shows about the versions, as they are copied.
    pub fn details(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{} {}",
            t().app_name,
            fill(t().version, &[("version", &env!("CARGO_PKG_VERSION"))])
        )];
        match &self.git {
            GitVersion::Reading => {}
            GitVersion::Found(version) => {
                lines.push(fill(t().git_version, &[("version", version)]))
            }
            GitVersion::Failed => lines.push(t().git_failed.to_owned()),
        }
        lines
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.details().join("\n")));
        self.copied = true;
        cx.notify();
    }
}

impl Focusable for About {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("About");
        let git: SharedString = match &self.git {
            GitVersion::Reading => t().reading_git.into(),
            GitVersion::Found(version) => fill(t().git_version, &[("version", version)]).into(),
            GitVersion::Failed => t().git_failed.into(),
        };
        div()
            .id("about")
            .key_context(context)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.panel)
            .text_color(theme.text)
            .font_family(theme.font.clone())
            .text_size(px(13.))
            .child(ui::title_bar_space().flex_none().h(px(40.)))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .px(px(24.))
                    .child(logo(px(64.)))
                    .child(
                        div()
                            .mt(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(18.))
                            .child(t().app_name),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .text_color(theme.text_secondary)
                            .child(fill(
                                t().version,
                                &[("version", &env!("CARGO_PKG_VERSION"))],
                            )),
                    )
                    .child(
                        div()
                            .id("about-git")
                            .debug_selector(|| "about-git".into())
                            .mt(px(2.))
                            .text_color(theme.text_muted)
                            .child(git),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(t().copyright),
                    ),
            )
            .child(
                div().flex().justify_center().pt(px(14.)).pb(px(20.)).child(
                    Button::new("about-copy")
                        .small()
                        .icon(if self.copied {
                            IconName::Check
                        } else {
                            IconName::Copy
                        })
                        .label(if self.copied { t().copied } else { t().copy })
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                ),
            )
    }
}
