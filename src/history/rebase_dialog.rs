use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, IntoElement, KeyBinding, KeyContext, Pixels, Render, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, actions, div, prelude::*, px,
    uniform_list,
};
use rustc_hash::FxHashMap;
use ui::{ActiveTheme, Button, IconName, InputField, TextInput, TextInputEvent, Theme};
use vcs::ObjectId;

use super::{HistoryCommand, RebaseAction, RebaseStep, operations};
use crate::format::short_hash;
use crate::i18n::{fill, t};
use crate::log::details::DetailsPanel;
use crate::log::model::LogData;
use crate::log::view::CommitKey;
use crate::project::Project;

const ROW_HEIGHT: Pixels = px(26.);

actions!(rebase_dialog, [MoveCommitUp, MoveCommitDown]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-up", MoveCommitUp, Some("RebaseList")),
        KeyBinding::new("alt-down", MoveCommitDown, Some("RebaseList")),
    ]);
}

/// One commit of the rebase as the dialog shows it.
#[derive(Clone, Debug)]
pub struct RebaseEntry {
    pub commit: ObjectId,
    pub subject: SharedString,
    pub author: SharedString,
    pub action: RebaseAction,
    /// The message the user typed for the commit, once they did.
    pub typed: Option<String>,
}

fn action_label(action: RebaseAction) -> &'static str {
    match action {
        RebaseAction::Pick => t().action_pick,
        RebaseAction::Reword => t().action_reword,
        RebaseAction::Edit => t().action_edit,
        RebaseAction::Squash => t().action_squash,
        RebaseAction::Fixup => t().action_fixup,
        RebaseAction::Drop => t().action_drop,
    }
}

fn action_colors(action: RebaseAction, theme: &Theme) -> (Hsla, Hsla) {
    match action {
        RebaseAction::Pick => (theme.control, theme.text_secondary),
        RebaseAction::Reword => (theme.accent_soft, theme.accent_text),
        RebaseAction::Edit => (theme.warning_soft, theme.warning_text),
        RebaseAction::Squash | RebaseAction::Fixup => (theme.success_soft, theme.success_text),
        RebaseAction::Drop => (theme.danger_soft, theme.danger_text),
    }
}

fn is_kept(action: RebaseAction) -> bool {
    !action.joins() && action != RebaseAction::Drop
}

/// Lets the user choose what happens to each commit of the current branch from a commit on,
/// reorder them and edit messages, then runs the rebase.
pub struct RebaseDialog {
    project: Entity<Project>,
    data: Arc<LogData>,
    repo: usize,
    base: ObjectId,
    branch: String,
    /// Newest first, as the log shows them.
    entries: Vec<RebaseEntry>,
    selected: usize,
    messages: FxHashMap<ObjectId, String>,
    message: Entity<TextInput>,
    /// The commit whose message the editor shows, which keeps what is typed.
    editing: Option<ObjectId>,
    details: Entity<DetailsPanel>,
    pushed: bool,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for RebaseDialog {}

impl Focusable for RebaseDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl RebaseDialog {
    /// `line` holds the commits from the base up to `HEAD`, oldest first.
    pub fn new(
        project: Entity<Project>,
        data: Arc<LogData>,
        repo: usize,
        line: &[ObjectId],
        pushed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let branch = project.read(cx).repos()[repo]
            .refs
            .head
            .branch()
            .unwrap_or("HEAD")
            .to_owned();
        let entries = line
            .iter()
            .rev()
            .map(|id| {
                let node = data
                    .node_of(repo, id)
                    .expect("the commits to rebase are in the graph");
                let (_, row) = data.commit(node);
                RebaseEntry {
                    commit: *id,
                    subject: row.subject.to_owned().into(),
                    author: row.author.name.clone().into(),
                    action: RebaseAction::Pick,
                    typed: None,
                }
            })
            .collect();
        let message = cx.new(|cx| TextInput::new(window, cx).multiline());
        let subscription = cx.subscribe(&message, |this, input, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Changed
                && let Some(commit) = this.editing
                && let Some(entry) = this.entries.iter_mut().find(|entry| entry.commit == commit)
            {
                entry.typed = Some(input.read(cx).text().to_string());
                cx.notify();
            }
        });
        let details = cx.new(|cx| DetailsPanel::new(project.clone(), cx));
        let mut dialog = Self {
            project,
            data,
            repo,
            base: line[0],
            branch,
            entries,
            selected: 0,
            messages: FxHashMap::default(),
            message,
            editing: None,
            details,
            pushed,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        };
        dialog.select(0, cx);
        dialog
    }

    pub fn entries(&self) -> &[RebaseEntry] {
        &self.entries
    }

    pub fn details(&self) -> &Entity<DetailsPanel> {
        &self.details
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The editor of the message the selected commit's group ends with.
    pub fn message_input(&self) -> &Entity<TextInput> {
        &self.message
    }

    /// Replaces the message the editor shows, as typing it would.
    pub fn set_message(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(commit) = self.editing else {
            return;
        };
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.commit == commit) {
            entry.typed = Some(text.to_owned());
        }
        self.message
            .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
        cx.notify();
    }

    /// Chooses the commit at `index`, newest first.
    pub fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.select(index, cx);
    }

    /// The whole message of `commit`, read once.
    fn message_of(&mut self, commit: ObjectId, cx: &App) -> String {
        if let Some(message) = self.messages.get(&commit) {
            return message.clone();
        }
        let gix = self.project.read(cx).repos()[self.repo].repo.gix();
        let message = vcs::history::details(&gix, commit)
            .expect("the commits to rebase can be read")
            .message;
        self.messages.insert(commit, message.clone());
        message
    }

    /// The kept commit the entry at `index` belongs to: itself when kept, else the nearest
    /// older kept commit it joins into; `None` for a dropped commit.
    fn group_head(&self, index: usize) -> Option<usize> {
        match self.entries[index].action {
            RebaseAction::Drop => None,
            action if action.joins() => {
                (index + 1..self.entries.len()).find(|older| is_kept(self.entries[*older].action))
            }
            _ => Some(index),
        }
    }

    /// The entries that join into the kept commit at `head`, oldest first.
    fn group_members(&self, head: usize) -> Vec<usize> {
        let mut members = Vec::new();
        for index in (0..head).rev() {
            match self.entries[index].action {
                RebaseAction::Drop => {}
                action if action.joins() => members.push(index),
                _ => break,
            }
        }
        members
    }

    /// The message the kept commit at `head` ends with, when it changes: what the user typed,
    /// else its message followed by those of the commits squashed into it.
    fn group_message(&mut self, head: usize, cx: &App) -> Option<String> {
        let entry = self.entries[head].clone();
        let squashed: Vec<ObjectId> = self
            .group_members(head)
            .into_iter()
            .filter(|index| self.entries[*index].action == RebaseAction::Squash)
            .map(|index| self.entries[index].commit)
            .collect();
        if entry.action != RebaseAction::Reword && squashed.is_empty() {
            return None;
        }
        if let Some(typed) = entry.typed {
            return Some(typed);
        }
        let mut message = self.message_of(entry.commit, cx);
        for commit in squashed {
            message.push_str("\n\n");
            message.push_str(&self.message_of(commit, cx));
        }
        Some(message)
    }

    /// Shows the selected commit's changes and the message its group ends with.
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.entries.len() {
            return;
        }
        self.selected = index;
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        let key = CommitKey {
            repo: self.repo,
            id: self.entries[index].commit,
        };
        let data = self.data.clone();
        self.details
            .update(cx, |details, cx| details.show(vec![key], data, cx));
        self.refresh_editor(cx);
        cx.notify();
    }

    fn refresh_editor(&mut self, cx: &mut Context<Self>) {
        let head = self.group_head(self.selected);
        let message = head.and_then(|head| self.group_message(head, cx));
        self.editing = head
            .filter(|_| message.is_some())
            .map(|head| self.entries[head].commit);
        let text = message.unwrap_or_default();
        self.message
            .update(cx, |input, cx| input.set_text(text, cx));
    }

    /// Whether the entry at `index` has an older kept commit to join.
    fn can_join(&self, index: usize) -> bool {
        self.entries[index + 1..]
            .iter()
            .any(|entry| entry.action != RebaseAction::Drop)
    }

    /// Turns commits with nothing older to join into commits that stay.
    fn normalize(&mut self) {
        let mut kept_before = false;
        for entry in self.entries.iter_mut().rev() {
            match entry.action {
                RebaseAction::Drop => {}
                action if action.joins() && !kept_before => {
                    entry.action = RebaseAction::Pick;
                    kept_before = true;
                }
                _ => kept_before = true,
            }
        }
    }

    pub fn set_action(&mut self, action: RebaseAction, cx: &mut Context<Self>) {
        let index = self.selected;
        if action.joins() && !self.can_join(index) {
            return;
        }
        let before = self.group_head(index);
        let entry = &mut self.entries[index];
        if entry.action == RebaseAction::Reword && action != RebaseAction::Reword {
            entry.typed = None;
        }
        entry.action = action;
        self.normalize();
        // Groups that gained or lost a squashed commit start from the combined messages.
        for head in [before, self.group_head(index)].into_iter().flatten() {
            if self.entries[head].action != RebaseAction::Reword {
                self.entries[head].typed = None;
            }
        }
        self.refresh_editor(cx);
        cx.notify();
    }

    pub fn move_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        let target = self.selected as isize + delta;
        if target < 0 || target as usize >= self.entries.len() {
            return;
        }
        let target = target as usize;
        self.entries.swap(self.selected, target);
        self.normalize();
        for entry in &mut self.entries {
            if entry.action != RebaseAction::Reword {
                entry.typed = None;
            }
        }
        self.select(target, cx);
    }

    /// The steps for git, oldest first.
    pub fn steps(&mut self, cx: &App) -> Vec<RebaseStep> {
        let mut steps = Vec::with_capacity(self.entries.len());
        for index in (0..self.entries.len()).rev() {
            let (commit, action) = (self.entries[index].commit, self.entries[index].action);
            let message = if is_kept(action) {
                self.group_message(index, cx)
            } else {
                None
            };
            steps.push(RebaseStep {
                commit,
                action,
                message,
            });
        }
        steps
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let command = HistoryCommand::Rebase {
            repo: self.repo,
            base: self.base,
            steps: Some(self.steps(cx)),
        };
        self.project.update(cx, |project, cx| {
            project.run_operation(
                command.title(),
                move |context| operations::run(context, command),
                cx,
            );
        });
        cx.emit(DismissEvent);
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        range
            .filter(|index| *index < self.entries.len())
            .map(|index| self.render_row(index, &theme, cx))
            .collect()
    }

    fn render_row(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let entry = &self.entries[index];
        let selected = self.selected == index;
        let (pill_background, pill_text) = action_colors(entry.action, theme);
        let dropped = entry.action == RebaseAction::Drop;
        let subject: SharedString = match (&entry.typed, entry.action) {
            (Some(typed), RebaseAction::Reword) => {
                typed.lines().next().unwrap_or_default().to_owned().into()
            }
            _ => entry.subject.clone(),
        };
        div()
            .w_full()
            .h(ROW_HEIGHT)
            .px(px(6.))
            .child(
                div()
                    .id(("rebase-row", index))
                    .debug_selector(move || format!("rebase-row-{index}"))
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(6.))
                    .rounded(px(5.))
                    .when(selected, |this| this.bg(theme.selected))
                    .when(!selected, |this| this.hover(|style| style.bg(theme.hover)))
                    .child(
                        div().flex_none().w(px(56.)).flex().justify_center().child(
                            div()
                                .px(px(6.))
                                .rounded(px(4.))
                                .bg(pill_background)
                                .text_size(px(11.))
                                .text_color(pill_text)
                                .child(action_label(entry.action)),
                        ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme.mono_font.clone())
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(short_hash(&entry.commit, 8)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(entry.action.joins(), |this| this.pl(px(16.)))
                            .text_color(if dropped {
                                theme.text_muted
                            } else {
                                theme.text
                            })
                            .when(dropped, |this| this.line_through())
                            .child(subject),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(110.))
                            .truncate()
                            .text_color(theme.text_secondary)
                            .child(entry.author.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.select(index, cx)
                    })),
            )
            .into_any_element()
    }

    fn action_button(
        &self,
        id: &'static str,
        action: RebaseAction,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id)
            .small()
            .label(action_label(action))
            .disabled(!enabled)
            .on_click(cx.listener(move |this, _, _, cx| this.set_action(action, cx)))
    }
}

impl Render for RebaseDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut dialog_context = KeyContext::default();
        dialog_context.add("Dialog");
        let mut list_context = KeyContext::default();
        list_context.add("List");
        list_context.add("RebaseList");
        let selected = self.selected;
        let can_join = self.can_join(selected);
        let last = self.entries.len() - 1;
        let editing = self.editing.is_some();
        let scroll_handle = self.scroll.0.borrow().base_handle.clone();
        let scrollbar = ui::vertical_scrollbar("rebase-scrollbar", &scroll_handle, window, cx);
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(20.))
            .pb(px(10.))
            .child(self.action_button("rebase-pick", RebaseAction::Pick, true, cx))
            .child(self.action_button("rebase-reword", RebaseAction::Reword, true, cx))
            .child(self.action_button("rebase-edit", RebaseAction::Edit, true, cx))
            .child(self.action_button("rebase-squash", RebaseAction::Squash, can_join, cx))
            .child(self.action_button("rebase-fixup", RebaseAction::Fixup, can_join, cx))
            .child(self.action_button("rebase-drop", RebaseAction::Drop, true, cx))
            .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(theme.border))
            .child(
                Button::new("rebase-up")
                    .small()
                    .ghost()
                    .icon(IconName::ArrowUp)
                    .tooltip(t().move_up)
                    .shortcut("⌥↑")
                    .disabled(selected == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.move_selected(-1, cx))),
            )
            .child(
                Button::new("rebase-down")
                    .small()
                    .ghost()
                    .icon(IconName::ArrowDown)
                    .tooltip(t().move_down)
                    .shortcut("⌥↓")
                    .disabled(selected == last)
                    .on_click(cx.listener(|this, _, _, cx| this.move_selected(1, cx))),
            );
        let list = div()
            .key_context(list_context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &ui::SelectNext, _, cx| {
                let next = this.selected + 1;
                this.select(next, cx)
            }))
            .on_action(cx.listener(|this, _: &ui::SelectPrevious, _, cx| {
                let previous = this.selected.saturating_sub(1);
                this.select(previous, cx)
            }))
            .on_action(cx.listener(|this, _: &MoveCommitUp, _, cx| this.move_selected(-1, cx)))
            .on_action(cx.listener(|this, _: &MoveCommitDown, _, cx| this.move_selected(1, cx)))
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list(
                    "rebase-rows",
                    self.entries.len(),
                    cx.processor(Self::render_rows),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .py(px(4.)),
            )
            .child(scrollbar);
        let editor = div()
            .flex_none()
            .border_t_1()
            .border_color(theme.border)
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(if editing {
                        t().rebase_message
                    } else {
                        t().rebase_message_hint
                    }),
            )
            .when(editing, |this| {
                this.child(InputField::new(&self.message).height(px(96.)))
            });
        ui::dialog_panel(
            fill(
                t().rebase_title,
                &[("count", &self.entries.len()), ("name", &self.branch)],
            ),
            px(900.),
            cx,
        )
        .key_context(dialog_context)
        .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
        .child(toolbar)
        .child(
            div()
                .flex()
                .h(px(420.))
                .mx(px(20.))
                .border_1()
                .border_color(theme.border)
                .rounded(px(6.))
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(list)
                        .child(editor),
                )
                .child(
                    div()
                        .w(px(300.))
                        .flex_none()
                        .h_full()
                        .border_l_1()
                        .border_color(theme.border)
                        .child(self.details.clone()),
                ),
        )
        .child(
            ui::dialog_footer()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(theme.warning_text)
                        .when(self.pushed, |this| this.child(t().pushed_warning)),
                )
                .child(
                    Button::new("rebase-cancel")
                        .label(t().cancel)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                )
                .child(
                    Button::new("rebase-confirm")
                        .primary()
                        .label(t().start_rebase)
                        .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                ),
        )
    }
}
