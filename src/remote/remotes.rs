use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyContext, Render, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use ui::{ActiveTheme, Button, IconName, InputField, Radio, TextInput, TextInputEvent};
use vcs::refs::Remote;

use super::RemoteCommand;
use crate::i18n::{fill, t};
use crate::project::{Project, ProjectEvent};

/// What the dialog shows: the remotes, a remote being written, or a removal to confirm.
enum Mode {
    List,
    /// Adding a remote, or changing remote `original`.
    Edit {
        original: Option<String>,
        name: Entity<TextInput>,
        url: Entity<TextInput>,
        _subscriptions: [Subscription; 2],
    },
    Remove(String),
}

/// The remotes of a repository, to add, change and remove.
pub struct RemotesDialog {
    project: Entity<Project>,
    repo: usize,
    mode: Mode,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

/// A remote command the dialog asks to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRequested(pub RemoteCommand);

impl EventEmitter<DismissEvent> for RemotesDialog {}
impl EventEmitter<RemoteRequested> for RemotesDialog {}

impl Focusable for RemotesDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.mode {
            Mode::Edit { name, .. } => name.focus_handle(cx),
            Mode::List | Mode::Remove(_) => self.focus_handle.clone(),
        }
    }
}

impl RemotesDialog {
    pub fn new(
        project: Entity<Project>,
        repo: usize,
        adding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&project, |_, _, event: &ProjectEvent, cx| {
            if let ProjectEvent::HistoryChanged = event {
                cx.notify();
            }
        });
        let mut dialog = Self {
            project,
            repo,
            mode: Mode::List,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        };
        if adding {
            dialog.edit(None, window, cx);
        }
        dialog
    }

    pub fn repo(&self) -> usize {
        self.repo
    }

    /// The remotes of the chosen repository, as last read.
    pub fn remotes(&self, cx: &App) -> Vec<Remote> {
        self.project.read(cx).repos()[self.repo]
            .refs
            .remotes
            .clone()
    }

    pub fn is_editing(&self) -> bool {
        matches!(self.mode, Mode::Edit { .. })
    }

    /// The name and address fields of the remote being written.
    pub fn inputs(&self) -> Option<(Entity<TextInput>, Entity<TextInput>)> {
        match &self.mode {
            Mode::Edit { name, url, .. } => Some((name.clone(), url.clone())),
            Mode::List | Mode::Remove(_) => None,
        }
    }

    pub fn set_repo(&mut self, repo: usize, cx: &mut Context<Self>) {
        self.repo = repo;
        self.mode = Mode::List;
        cx.notify();
    }

    /// Starts writing a new remote, or changing remote `original`.
    pub fn edit(&mut self, original: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let existing = original.as_ref().and_then(|original| {
            self.remotes(cx)
                .into_iter()
                .find(|remote| remote.name == *original)
        });
        let name_text = existing
            .as_ref()
            .map(|remote| remote.name.clone())
            .unwrap_or_else(|| {
                if self.remotes(cx).is_empty() {
                    "origin".to_owned()
                } else {
                    String::new()
                }
            });
        let url_text = existing
            .and_then(|remote| remote.fetch_url)
            .unwrap_or_default();
        let name = cx.new(|cx| {
            TextInput::new(window, cx)
                .with_placeholder(t().remote_name_placeholder)
                .with_text(name_text)
        });
        let url = cx.new(|cx| {
            TextInput::new(window, cx)
                .with_placeholder(t().remote_url_placeholder)
                .with_text(url_text)
        });
        let watch = |input: &Entity<TextInput>, cx: &mut Context<Self>| {
            cx.subscribe(input, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Submitted => this.save(cx),
                _ => cx.notify(),
            })
        };
        let subscriptions = [watch(&name, cx), watch(&url, cx)];
        window.focus(&name.focus_handle(cx), cx);
        self.mode = Mode::Edit {
            original,
            name,
            url,
            _subscriptions: subscriptions,
        };
        cx.notify();
    }

    /// Asks before removing remote `name`.
    pub fn ask_to_remove(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::Remove(name);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn back_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::List;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Why the remote being written can't be saved yet.
    pub fn problem(&self, cx: &App) -> Option<SharedString> {
        let Mode::Edit {
            original,
            name,
            url,
            ..
        } = &self.mode
        else {
            return None;
        };
        let name = name.read(cx).text().trim().to_owned();
        let url = url.read(cx).text().trim().to_owned();
        if name.is_empty() || url.is_empty() {
            return Some(t().remote_needs_name_and_url.into());
        }
        if !vcs::refs::is_valid_branch_name(&name) || name.contains('/') {
            return Some(fill(t().invalid_remote_name, &[("name", &name)]).into());
        }
        let taken = self
            .remotes(cx)
            .iter()
            .any(|remote| remote.name == name && original.as_deref() != Some(name.as_str()));
        taken.then(|| fill(t().remote_exists, &[("name", &name)]).into())
    }

    /// Saves the remote being written, when it can be.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.problem(cx).is_some() {
            cx.notify();
            return;
        }
        let Mode::Edit {
            original,
            name,
            url,
            ..
        } = &self.mode
        else {
            return;
        };
        let name = name.read(cx).text().trim().to_owned();
        let url = url.read(cx).text().trim().to_owned();
        let command = match original {
            Some(original) => RemoteCommand::EditRemote {
                repo: self.repo,
                old_name: original.clone(),
                name,
                url,
            },
            None => RemoteCommand::AddRemote {
                repo: self.repo,
                name,
                url,
            },
        };
        cx.emit(RemoteRequested(command));
        self.mode = Mode::List;
        cx.notify();
    }

    pub fn remove(&mut self, cx: &mut Context<Self>) {
        if let Mode::Remove(name) = &self.mode {
            cx.emit(RemoteRequested(RemoteCommand::RemoveRemote {
                repo: self.repo,
                name: name.clone(),
            }));
        }
        self.mode = Mode::List;
        cx.notify();
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let remotes = self.remotes(cx);
        let rows = remotes.into_iter().enumerate().map(|(index, remote)| {
            let edited = remote.name.clone();
            let removed = remote.name.clone();
            let urls = match (&remote.fetch_url, &remote.push_url) {
                (Some(fetch), Some(push)) if fetch != push => format!("{fetch}  ↑ {push}"),
                (Some(fetch), _) => fetch.clone(),
                (None, Some(push)) => push.clone(),
                (None, None) => String::new(),
            };
            div()
                .id(("remote-row", index))
                .debug_selector(move || format!("remote-row-{index}"))
                .group("remote-row")
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(40.))
                .px(px(10.))
                .rounded(theme.radius)
                .hover(|style| style.bg(theme.hover))
                .child(
                    div()
                        .flex_none()
                        .w(px(110.))
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(remote.name.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme.text_secondary)
                        .child(urls),
                )
                .child(
                    Button::new(("remote-edit", index))
                        .ghost()
                        .small()
                        .icon(IconName::Pencil)
                        .tooltip(t().edit_remote)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit(Some(edited.clone()), window, cx)
                        })),
                )
                .child(
                    Button::new(("remote-remove", index))
                        .ghost()
                        .small()
                        .icon(IconName::Trash2)
                        .tooltip(t().remove_remote)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.ask_to_remove(removed.clone(), window, cx)
                        })),
                )
        });
        let count = self.remotes(cx).len();
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows)
            .when(count == 0, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(64.))
                        .text_color(theme.text_muted)
                        .child(t().no_remote),
                )
            })
    }

    fn render_edit(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let Mode::Edit { name, url, .. } = &self.mode else {
            return None;
        };
        let theme = cx.theme().clone();
        let problem = self.problem(cx);
        let label = |text: &'static str| {
            div()
                .flex_none()
                .w(px(64.))
                .text_color(theme.text_secondary)
                .child(text)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(label(t().remote_name))
                        .child(div().flex_1().child(InputField::new(name))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(label(t().remote_url))
                        .child(div().flex_1().child(InputField::new(url))),
                )
                .children(problem.map(|problem| {
                    div()
                        .debug_selector(|| "remote-problem".to_owned())
                        .pl(px(72.))
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(problem)
                })),
        )
    }
}

impl Render for RemotesDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let names: Vec<SharedString> = self
            .project
            .read(cx)
            .repos()
            .iter()
            .map(|state| SharedString::from(state.repo.name().to_owned()))
            .collect();
        let chooser = (names.len() > 1).then(|| {
            div().flex().flex_wrap().gap(px(14.)).pb(px(4.)).children(
                names.into_iter().enumerate().map(|(index, name)| {
                    Radio::new(("remote-repo", index), self.repo == index)
                        .label(name)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_repo(index, cx)))
                }),
            )
        });
        let editing = self.is_editing();
        let removing = match &self.mode {
            Mode::Remove(name) => Some(name.clone()),
            Mode::List | Mode::Edit { .. } => None,
        };
        let title = match &self.mode {
            Mode::Edit {
                original: Some(_), ..
            } => t().edit_remote,
            Mode::Edit { original: None, .. } => t().add_remote,
            Mode::List | Mode::Remove(_) => t().manage_remotes,
        };
        let body = match &self.mode {
            Mode::List => self.render_list(cx).into_any_element(),
            Mode::Edit { .. } => self
                .render_edit(cx)
                .expect("the dialog is editing")
                .into_any_element(),
            Mode::Remove(name) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(fill(t().remove_remote_title, &[("name", name)])),
                )
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .child(t().remove_remote_detail),
                )
                .into_any_element(),
        };
        let footer = if editing {
            ui::dialog_footer()
                .child(
                    Button::new("remote-cancel")
                        .label(t().cancel)
                        .on_click(cx.listener(|this, _, window, cx| this.back_to_list(window, cx))),
                )
                .child(
                    Button::new("remote-save")
                        .primary()
                        .label(t().save)
                        .disabled(self.problem(cx).is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                )
        } else if removing.is_some() {
            ui::dialog_footer()
                .child(
                    Button::new("remote-cancel")
                        .label(t().cancel)
                        .on_click(cx.listener(|this, _, window, cx| this.back_to_list(window, cx))),
                )
                .child(
                    Button::new("remote-confirm-remove")
                        .danger()
                        .label(t().remove)
                        .on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
                )
        } else {
            ui::dialog_footer()
                .child(
                    Button::new("remote-add")
                        .icon(IconName::Plus)
                        .label(t().add_remote)
                        .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx))),
                )
                .child(div().flex_1())
                .child(
                    Button::new("remote-done")
                        .primary()
                        .label(t().done)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
        };
        ui::dialog_panel(title, px(560.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ui::Cancel, window, cx| {
                if matches!(this.mode, Mode::List) {
                    cx.emit(DismissEvent)
                } else {
                    this.back_to_list(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| match this.mode {
                Mode::Edit { .. } => this.save(cx),
                Mode::Remove(_) => this.remove(cx),
                Mode::List => cx.emit(DismissEvent),
            }))
            .child(ui::dialog_body().children(chooser).child(body))
            .child(footer)
    }
}
