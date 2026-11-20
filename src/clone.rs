use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyContext, PathPromptOptions, Render, SharedString, Subscription, Task, Window,
    div, prelude::*, px,
};
use ui::{ActiveTheme, Button, InputField, TextInput, TextInputEvent};

use crate::i18n::{fill, t};

/// The repository the user asked to clone, and the folder to clone it into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloneRequested {
    pub url: String,
    pub folder: PathBuf,
}

/// Asks for the address of a repository and the folder to clone it into.
pub struct CloneDialog {
    url: Entity<TextInput>,
    folder: Entity<TextInput>,
    /// The folder new clones go into, unless the user writes another.
    parent: PathBuf,
    /// Whether the user wrote the folder, so it no longer follows the address.
    folder_written: bool,
    focus_handle: FocusHandle,
    _subscriptions: [Subscription; 2],
    _prompt: Option<Task<()>>,
}

impl EventEmitter<DismissEvent> for CloneDialog {}
impl EventEmitter<CloneRequested> for CloneDialog {}

impl Focusable for CloneDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CloneDialog {
    /// The dialog cloning into a folder of `parent`, with the address the clipboard holds
    /// when it holds one.
    pub fn new(parent: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .map(|text| text.trim().to_owned())
            .filter(|text| looks_like_a_repository(text))
            .unwrap_or_default();
        let url = cx.new(|cx| {
            TextInput::new(window, cx)
                .with_placeholder(t().clone_url_placeholder)
                .with_text(copied)
        });
        let folder = cx.new(|cx| TextInput::new(window, cx));
        let subscriptions = [
            cx.subscribe(&url, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => this.follow_url(cx),
                TextInputEvent::Submitted => this.confirm(cx),
                _ => {}
            }),
            cx.subscribe(&folder, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => {
                    this.folder_written = true;
                    cx.notify()
                }
                TextInputEvent::Submitted => this.confirm(cx),
                _ => {}
            }),
        ];
        window.focus(&url.focus_handle(cx), cx);
        let mut dialog = Self {
            url,
            folder,
            parent,
            folder_written: false,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
            _prompt: None,
        };
        dialog.follow_url(cx);
        dialog
    }

    pub fn url(&self) -> &Entity<TextInput> {
        &self.url
    }

    pub fn folder(&self) -> &Entity<TextInput> {
        &self.folder
    }

    /// Names the folder after the repository, until the user writes a folder of their own.
    fn follow_url(&mut self, cx: &mut Context<Self>) {
        if !self.folder_written {
            let url = self.url.read(cx).text().trim().to_owned();
            let folder = self.parent.join(name_of(&url));
            self.folder.update(cx, |input, cx| {
                input.set_text(folder.display().to_string(), cx)
            });
        }
        cx.notify();
    }

    /// Why the repository can't be cloned yet.
    pub fn problem(&self, cx: &App) -> Option<SharedString> {
        if self.url.read(cx).text().trim().is_empty() {
            return Some(t().clone_url_required.into());
        }
        let folder = PathBuf::from(self.folder.read(cx).text().trim());
        if folder.as_os_str().is_empty() {
            return Some(t().worktree_path_required.into());
        }
        let occupied = folder.is_file()
            || folder
                .read_dir()
                .is_ok_and(|mut entries| entries.next().is_some());
        occupied.then(|| fill(t().folder_not_empty, &[("path", &folder.display())]).into())
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.problem(cx).is_some() {
            cx.notify();
            return;
        }
        cx.emit(CloneRequested {
            url: self.url.read(cx).text().trim().to_owned(),
            folder: PathBuf::from(self.folder.read(cx).text().trim()),
        });
        cx.emit(DismissEvent);
    }

    /// Asks the system for the folder to clone into.
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t().choose.into()),
        });
        self._prompt = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(parent) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                this.parent = parent;
                this.folder_written = false;
                this.follow_url(cx);
            })
            .ok();
        }));
    }
}

/// The folder name a clone of `url` gets: its last part without `.git`.
pub fn name_of(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    let last = trimmed.rsplit(['/', ':', '\\']).next().unwrap_or(trimmed);
    let name = last.strip_suffix(".git").unwrap_or(last);
    name.to_owned()
}

/// Whether `text` reads like the address of a repository rather than other copied text.
pub fn looks_like_a_repository(text: &str) -> bool {
    !text.is_empty()
        && !text.contains(char::is_whitespace)
        && (["https://", "http://", "ssh://", "git://", "git@", "file://"]
            .iter()
            .any(|scheme| text.starts_with(scheme))
            || text.ends_with(".git"))
}

/// The folder new clones go into: the one used last, or the one holding the most recent
/// project, or the home folder.
pub fn default_parent(cx: &App) -> PathBuf {
    let settings = crate::settings::get(cx);
    settings
        .clone_folder
        .clone()
        .or_else(|| {
            settings
                .projects
                .first()
                .and_then(|project| project.path.parent().map(Path::to_path_buf))
        })
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()))
        .expect("the home folder is known")
}

impl Render for CloneDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut context = KeyContext::default();
        context.add("Dialog");
        let problem = self.problem(cx);
        let label = |text: &'static str| {
            div()
                .flex_none()
                .w(px(76.))
                .text_color(theme.text_secondary)
                .child(text)
        };
        ui::dialog_panel(t().clone_title, px(560.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(label(t().clone_url))
                            .child(div().flex_1().child(InputField::new(&self.url))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(label(t().clone_folder))
                            .child(div().flex_1().child(InputField::new(&self.folder)))
                            .child(
                                Button::new("clone-choose-folder")
                                    .label(t().choose_ellipsis)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_folder(window, cx)
                                    })),
                            ),
                    )
                    .children(problem.clone().map(|problem| {
                        div()
                            .debug_selector(|| "clone-problem".to_owned())
                            .pl(px(84.))
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(problem)
                    })),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("clone-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("clone-confirm")
                            .primary()
                            .label(t().clone)
                            .disabled(problem.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_folder_after_the_repository() {
        assert_eq!(name_of("https://github.com/acme/shop.git"), "shop");
        assert_eq!(name_of("git@github.com:acme/shop.git"), "shop");
        assert_eq!(name_of("git@example.com:shop"), "shop");
        assert_eq!(name_of("https://example.com/acme/shop/"), "shop");
        assert_eq!(name_of("/srv/git/shop.git"), "shop");
        assert_eq!(name_of(""), "");
    }

    #[test]
    fn tells_an_address_from_other_copied_text() {
        assert!(looks_like_a_repository("https://github.com/acme/shop.git"));
        assert!(looks_like_a_repository("git@github.com:acme/shop.git"));
        assert!(looks_like_a_repository("/srv/git/shop.git"));
        assert!(!looks_like_a_repository("hello world"));
        assert!(!looks_like_a_repository("notes.txt"));
    }
}
