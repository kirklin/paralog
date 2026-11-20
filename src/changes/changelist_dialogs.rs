use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, KeyContext, Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use ui::{ActiveTheme, Button, CheckState, Checkbox, InputField, Radio, TextInput, TextInputEvent};

use super::lists::Changelists;
use super::model::{FileKey, LocalChanges};
use crate::i18n::{fill, t};

/// Why `name` can't name a changelist other than `editing`, if it can't; an empty name has
/// nothing to say yet.
fn name_problem(lists: &Changelists, name: &str, editing: Option<u32>) -> Option<SharedString> {
    let taken = lists
        .named(name)
        .is_some_and(|list| Some(list.id) != editing);
    taken.then(|| fill(t().changelist_exists, &[("name", &name.trim())]).into())
}

/// Asks for the name of a new changelist, or a new name for one; a new list can take files
/// and become the active one.
pub struct ChangelistDialog {
    changes: Entity<LocalChanges>,
    /// The list being renamed; a new list is made when absent.
    editing: Option<u32>,
    /// Files to move into the new list.
    files: Vec<FileKey>,
    name: Entity<TextInput>,
    make_active: bool,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for ChangelistDialog {}

impl Focusable for ChangelistDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl ChangelistDialog {
    pub fn new(
        changes: Entity<LocalChanges>,
        editing: Option<u32>,
        files: Vec<FileKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let current = editing.and_then(|id| {
            changes
                .read(cx)
                .changelists()
                .get(id)
                .map(|list| list.name.clone())
        });
        let name = cx.new(|cx| {
            let mut input =
                TextInput::new(window, cx).with_placeholder(t().changelist_name_placeholder);
            if let Some(current) = current {
                input.set_text(current, cx);
                input.select_all_text(cx);
            }
            input
        });
        let subscription = cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Submitted => this.confirm(cx),
            _ => cx.notify(),
        });
        Self {
            changes,
            editing,
            files,
            name,
            make_active: false,
            _subscription: subscription,
        }
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    pub fn set_make_active(&mut self, make_active: bool, cx: &mut Context<Self>) {
        self.make_active = make_active;
        cx.notify();
    }

    /// Whether the new list becomes the active one.
    pub fn makes_active(&self) -> bool {
        self.make_active
    }

    /// Fills in `name` for a new list that becomes the active one, for the user to take or
    /// change.
    pub fn suggest(&mut self, name: &str, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| {
            input.set_text(name.to_owned(), cx);
            input.select_all_text(cx);
        });
        self.make_active = true;
        cx.notify();
    }

    pub fn problem(&self, cx: &App) -> Option<SharedString> {
        let name = self.name.read(cx).text();
        name_problem(self.changes.read(cx).changelists(), name, self.editing)
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).text().trim().to_owned();
        if name.is_empty() || self.problem(cx).is_some() {
            return;
        }
        let (editing, files, make_active) = (self.editing, self.files.clone(), self.make_active);
        self.changes.update(cx, |changes, cx| match editing {
            Some(id) => changes.rename_changelist(id, &name, cx),
            None => {
                let id = changes.create_changelist(&name, make_active, cx);
                if !files.is_empty() {
                    changes.move_to_changelist(&files, id, cx);
                }
            }
        });
        cx.emit(DismissEvent);
    }
}

impl Render for ChangelistDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let problem = self.problem(cx);
        let empty = self.name.read(cx).text().trim().is_empty();
        let renaming = self.editing.is_some();
        let title = if renaming {
            t().rename_changelist
        } else {
            t().new_changelist
        };
        ui::dialog_panel(title, px(420.), cx)
            .key_context(context)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .child(
                ui::dialog_body()
                    .when(!self.files.is_empty(), |this| {
                        this.child(
                            div()
                                .text_color(cx.theme().text_secondary)
                                .child(fill(t().move_files_to, &[("count", &self.files.len())])),
                        )
                    })
                    .child(InputField::new(&self.name))
                    .when_some(problem.clone(), |this, problem| {
                        this.child(
                            div()
                                .debug_selector(|| "dialog-problem".to_owned())
                                .text_size(px(12.))
                                .text_color(cx.theme().danger_text)
                                .child(problem),
                        )
                    })
                    .when(!renaming, |this| {
                        this.child(
                            Checkbox::new(
                                "changelist-make-active",
                                CheckState::from_bool(self.make_active),
                            )
                            .label(t().set_active_changelist)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let make_active = !this.make_active;
                                this.set_make_active(make_active, cx)
                            })),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("changelist-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("changelist-confirm")
                            .primary()
                            .label(if renaming { t().rename } else { t().create })
                            .disabled(empty || problem.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

/// Where the files go: a list there is, or a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Existing(u32),
    New,
}

/// Asks which changelist files go to: one of the lists, or a new one named here.
pub struct MoveToChangelistDialog {
    changes: Entity<LocalChanges>,
    files: Vec<FileKey>,
    target: Target,
    name: Entity<TextInput>,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for MoveToChangelistDialog {}

impl Focusable for MoveToChangelistDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.target {
            Target::New => self.name.focus_handle(cx),
            Target::Existing(_) => self.focus_handle.clone(),
        }
    }
}

impl MoveToChangelistDialog {
    pub fn new(
        changes: Entity<LocalChanges>,
        files: Vec<FileKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The first list the files are not in already, or a new one.
        let lists = changes.read(cx).changelists();
        let current = files.first().map(|key| lists.list_of(key));
        let target = lists
            .lists()
            .iter()
            .find(|list| Some(list.id) != current)
            .map_or(Target::New, |list| Target::Existing(list.id));
        let name = cx
            .new(|cx| TextInput::new(window, cx).with_placeholder(t().changelist_name_placeholder));
        let subscription = cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| match event {
            TextInputEvent::Submitted => this.confirm(cx),
            TextInputEvent::Focused => this.set_target(Target::New, cx),
            _ => cx.notify(),
        });
        Self {
            changes,
            files,
            target,
            name,
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    pub fn target(&self) -> Target {
        self.target
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    pub fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        self.target = target;
        cx.notify();
    }

    pub fn problem(&self, cx: &App) -> Option<SharedString> {
        match self.target {
            Target::Existing(_) => None,
            Target::New => {
                let name = self.name.read(cx).text();
                name_problem(self.changes.read(cx).changelists(), name, None)
            }
        }
    }

    fn ready(&self, cx: &App) -> bool {
        match self.target {
            Target::Existing(_) => true,
            Target::New => {
                !self.name.read(cx).text().trim().is_empty() && self.problem(cx).is_none()
            }
        }
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let files = self.files.clone();
        let target = self.target;
        let name = self.name.read(cx).text().trim().to_owned();
        self.changes.update(cx, |changes, cx| {
            let id = match target {
                Target::Existing(id) => id,
                Target::New => changes.create_changelist(&name, false, cx),
            };
            changes.move_to_changelist(&files, id, cx);
        });
        cx.emit(DismissEvent);
    }
}

impl Render for MoveToChangelistDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add("Dialog");
        let theme = cx.theme().clone();
        let lists = self.changes.read(cx).changelists().clone();
        let problem = self.problem(cx);
        let ready = self.ready(cx);
        let choices = lists.lists().iter().map(|list| {
            let id = list.id;
            let label = if id == lists.active() {
                format!("{}（{}）", list.name, t().active_changelist)
            } else {
                list.name.clone()
            };
            Radio::new(
                ("changelist-choice", id as usize),
                self.target == Target::Existing(id),
            )
            .label(label)
            .on_click(cx.listener(move |this, _, _, cx| this.set_target(Target::Existing(id), cx)))
        });
        ui::dialog_panel(t().move_to_changelist, px(420.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(fill(t().move_files_to, &[("count", &self.files.len())])),
                    )
                    .children(choices)
                    .child(
                        Radio::new("changelist-choice-new", self.target == Target::New)
                            .label(t().new_changelist)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_target(Target::New, cx)),
                            ),
                    )
                    .child(div().pl(px(22.)).child(InputField::new(&self.name)))
                    .when_some(problem, |this, problem| {
                        this.child(
                            div()
                                .debug_selector(|| "dialog-problem".to_owned())
                                .text_size(px(12.))
                                .text_color(theme.danger_text)
                                .child(problem),
                        )
                    }),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("move-changelist-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("move-changelist-confirm")
                            .primary()
                            .label(t().move_files)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
    }
}
