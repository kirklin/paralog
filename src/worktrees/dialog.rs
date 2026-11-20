use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext as _, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, IntoElement, KeyContext, PathPromptOptions, Pixels, Render, SharedString,
    Subscription, Task, Window, canvas, div, prelude::*, px,
};
use ui::{
    ActiveTheme, Button, CheckState, Checkbox, Icon, IconName, InputField, MODAL_PRIORITY, Picker,
    PickerEvent, PickerOption, Popup, Radio, TextInput, TextInputEvent,
};
use vcs::refs::Head;

use super::WorktreeCommand;
use crate::i18n::{fill, t};
use crate::project::Project;

/// The working tree the user asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeChosen(pub WorktreeCommand);

/// Asks where to add a working tree and what it checks out: a new branch, or a branch no
/// working tree has checked out yet.
pub struct NewWorktreeDialog {
    repo: usize,
    /// The root of the main working tree; new ones go beside it.
    main_root: PathBuf,
    /// Local branches, and whether a working tree has each checked out.
    branches: Vec<(String, bool)>,
    new_branch: bool,
    name: Entity<TextInput>,
    /// What the new branch starts from, or the branch to check out.
    base: String,
    path: Entity<TextInput>,
    /// Whether the user wrote the path, so it no longer follows the branch.
    path_written: bool,
    open: bool,
    picker_bounds: Bounds<Pixels>,
    popup: Option<Popup>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _prompt: Option<Task<()>>,
}

impl EventEmitter<DismissEvent> for NewWorktreeDialog {}
impl EventEmitter<WorktreeChosen> for NewWorktreeDialog {}

impl Focusable for NewWorktreeDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl NewWorktreeDialog {
    /// The dialog for repository `repo` of `project`, checking out `branch` when no working
    /// tree has it checked out, or starting a new branch from it otherwise.
    pub fn new(
        project: &Entity<Project>,
        repo: usize,
        branch: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = project.read(cx).repos()[repo].clone();
        let worktrees =
            vcs::worktree::worktrees(&state.repo.gix()).expect("the working trees can be read");
        let taken: Vec<String> = worktrees
            .iter()
            .filter_map(|worktree| match &worktree.head {
                Some(Head::Branch { name, .. } | Head::Unborn { name }) => Some(name.clone()),
                _ => None,
            })
            .collect();
        let branches: Vec<(String, bool)> = state
            .refs
            .branches
            .iter()
            .map(|branch| (branch.name.clone(), taken.contains(&branch.name)))
            .collect();
        let main_root = worktrees
            .iter()
            .find(|worktree| worktree.main)
            .map(|worktree| worktree.path.clone())
            .unwrap_or_else(|| state.repo.root().to_path_buf());
        let current = state.refs.head.branch().map(str::to_owned);
        let free = branch.as_ref().is_some_and(|branch| {
            branches
                .iter()
                .any(|(name, taken)| name == branch && !taken)
        });
        let base = branch.or(current).unwrap_or_default();
        let name =
            cx.new(|cx| TextInput::new(window, cx).with_placeholder(t().branch_name_placeholder));
        let path = cx.new(|cx| TextInput::new(window, cx));
        let subscriptions = vec![
            cx.subscribe(&name, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => this.follow_branch(cx),
                TextInputEvent::Submitted => this.confirm(cx),
                _ => {}
            }),
            cx.subscribe(&path, |this, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => {
                    this.path_written = true;
                    cx.notify()
                }
                TextInputEvent::Submitted => this.confirm(cx),
                _ => {}
            }),
        ];
        let mut dialog = Self {
            repo,
            main_root,
            branches,
            new_branch: !free,
            name,
            base,
            path,
            path_written: false,
            open: true,
            picker_bounds: Bounds::default(),
            popup: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
            _prompt: None,
        };
        dialog.follow_branch(cx);
        if dialog.new_branch {
            window.focus(&dialog.name.focus_handle(cx), cx);
        }
        dialog
    }

    pub fn name(&self) -> &Entity<TextInput> {
        &self.name
    }

    pub fn path(&self) -> &Entity<TextInput> {
        &self.path
    }

    pub fn is_new_branch(&self) -> bool {
        self.new_branch
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn set_new_branch(&mut self, new_branch: bool, cx: &mut Context<Self>) {
        self.new_branch = new_branch;
        if !new_branch
            && self.is_taken(&self.base)
            && let Some((free, _)) = self.branches.iter().find(|(_, taken)| !taken)
        {
            self.base = free.clone();
        }
        self.follow_branch(cx);
    }

    pub fn set_base(&mut self, base: String, cx: &mut Context<Self>) {
        self.base = base;
        self.follow_branch(cx);
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }

    fn is_taken(&self, branch: &str) -> bool {
        self.branches
            .iter()
            .any(|(name, taken)| name == branch && *taken)
    }

    /// The branch the working tree will have checked out.
    fn branch(&self, cx: &App) -> String {
        if self.new_branch {
            self.name.read(cx).text().trim().to_owned()
        } else {
            self.base.clone()
        }
    }

    /// Puts the working tree beside the main one, named after its branch, until the user
    /// writes a path of their own.
    fn follow_branch(&mut self, cx: &mut Context<Self>) {
        if !self.path_written {
            let branch = self.branch(cx);
            let path = default_path(&self.main_root, &branch);
            self.path.update(cx, |input, cx| {
                input.set_text(path.display().to_string(), cx)
            });
        }
        cx.notify();
    }

    /// Why the working tree can't be added yet.
    pub fn problem(&self, cx: &App) -> Option<SharedString> {
        let branch = self.branch(cx);
        if branch.is_empty() {
            return Some(t().branch_name_required.into());
        }
        if self.new_branch {
            if !vcs::refs::is_valid_branch_name(&branch) {
                return Some(fill(t().invalid_branch_name, &[("name", &branch)]).into());
            }
            if self.branches.iter().any(|(name, _)| *name == branch) {
                return Some(fill(t().branch_exists, &[("name", &branch)]).into());
            }
        } else if self.is_taken(&branch) {
            return Some(fill(t().branch_in_worktree, &[("name", &branch)]).into());
        }
        let path = PathBuf::from(self.path.read(cx).text().trim());
        if path.as_os_str().is_empty() {
            return Some(t().worktree_path_required.into());
        }
        let occupied = path.is_file()
            || path
                .read_dir()
                .is_ok_and(|mut entries| entries.next().is_some());
        occupied.then(|| fill(t().folder_not_empty, &[("path", &path.display())]).into())
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.problem(cx).is_some() {
            cx.notify();
            return;
        }
        let command = WorktreeCommand::Add {
            repo: self.repo,
            path: PathBuf::from(self.path.read(cx).text().trim()),
            branch: self.branch(cx),
            new_branch: self.new_branch,
            start: (self.new_branch && !self.base.is_empty()).then(|| self.base.clone()),
            open: self.open,
        };
        cx.emit(WorktreeChosen(command));
        cx.emit(DismissEvent);
    }

    /// Asks the system for the folder to put the working tree in.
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
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| {
                let branch = this.branch(cx);
                let name = default_path(&this.main_root, &branch);
                let path = folder.join(name.file_name().unwrap_or_default());
                this.path.update(cx, |input, cx| {
                    input.set_text(path.display().to_string(), cx)
                });
                this.path_written = true;
                cx.notify();
            })
            .ok();
        }));
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options: Vec<PickerOption> = self
            .branches
            .iter()
            .filter(|(_, taken)| self.new_branch || !taken)
            .map(|(name, _)| {
                PickerOption::new(name.clone(), name.clone()).icon(IconName::GitBranch)
            })
            .collect();
        let chosen = vec![SharedString::from(self.base.clone())];
        let picker = cx.new(|cx| {
            Picker::new(
                options,
                chosen,
                false,
                t().search_branches,
                t().no_search_results,
                window,
                cx,
            )
        });
        let subscription = cx.subscribe(&picker, |this, _, event: &PickerEvent, cx| {
            let PickerEvent::Changed(values) = event;
            if let Some(value) = values.first() {
                this.set_base(value.to_string(), cx);
            }
        });
        self.popup = Some(
            Popup::below(
                picker,
                self.picker_bounds,
                |this: &mut NewWorktreeDialog| &mut this.popup,
                window,
                cx,
            )
            .keep(subscription),
        );
        cx.notify();
    }
}

/// Where a working tree for `branch` goes by default: beside the main working tree, named
/// after both.
fn default_path(main_root: &Path, branch: &str) -> PathBuf {
    let name = main_root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let suffix: String = branch
        .chars()
        .map(|character| if character == '/' { '-' } else { character })
        .collect();
    let folder = if suffix.is_empty() {
        name
    } else {
        format!("{name}-{suffix}")
    };
    main_root.parent().unwrap_or(main_root).join(folder)
}

impl Render for NewWorktreeDialog {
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
        let view = cx.entity();
        let dropdown = div()
            .id("worktree-base")
            .debug_selector(|| "worktree-base".to_owned())
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(8.))
            .min_w(px(200.))
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.field)
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, cx| view.update(cx, |this, _| this.picker_bounds = bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(Icon::new(IconName::GitBranch).size(px(13.)))
            .child(div().flex_1().truncate().child(self.base.clone()))
            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
            .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx)));
        ui::dialog_panel(t().new_worktree, px(520.), cx)
            .key_context(context)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &ui::Cancel, _, cx| cx.emit(DismissEvent)))
            .on_action(cx.listener(|this, _: &ui::Confirm, _, cx| this.confirm(cx)))
            .child(
                ui::dialog_body()
                    .child(
                        div()
                            .flex()
                            .gap(px(18.))
                            .child(
                                Radio::new("worktree-new-branch", self.new_branch)
                                    .label(t().create_new_branch)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.set_new_branch(true, cx)),
                                    ),
                            )
                            .child(
                                Radio::new("worktree-existing-branch", !self.new_branch)
                                    .label(t().checkout_existing_branch)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.set_new_branch(false, cx)
                                        }),
                                    ),
                            ),
                    )
                    .when(self.new_branch, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(label(t().branch_name))
                                .child(div().flex_1().child(InputField::new(&self.name))),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(label(if self.new_branch {
                                t().based_on
                            } else {
                                t().branch_label
                            }))
                            .child(dropdown),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(label(t().location))
                            .child(div().flex_1().child(InputField::new(&self.path)))
                            .child(
                                Button::new("worktree-choose-folder")
                                    .label(t().choose_ellipsis)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.choose_folder(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        Checkbox::new("worktree-open", CheckState::from_bool(self.open))
                            .label(t().open_after_creating)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let open = !this.open;
                                this.set_open(open, cx)
                            })),
                    )
                    .children(problem.clone().map(|problem| {
                        div()
                            .debug_selector(|| "worktree-problem".to_owned())
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(problem)
                    })),
            )
            .child(
                ui::dialog_footer()
                    .child(
                        Button::new("worktree-cancel")
                            .label(t().cancel)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    )
                    .child(
                        Button::new("worktree-create")
                            .primary()
                            .label(t().create)
                            .disabled(problem.is_some())
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    ),
            )
            .children(
                self.popup
                    .as_ref()
                    .map(|popup| popup.render_above(MODAL_PRIORITY)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_a_working_tree_beside_the_main_one_named_after_its_branch() {
        assert_eq!(
            default_path(Path::new("/work/shop"), "feat/cart"),
            PathBuf::from("/work/shop-feat-cart")
        );
        assert_eq!(
            default_path(Path::new("/work/shop"), ""),
            PathBuf::from("/work/shop")
        );
    }
}
