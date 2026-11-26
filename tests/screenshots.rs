mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, AppContext as _, HeadlessAppContext, Modifiers, MouseMoveEvent, Pixels,
    PlatformInput, Point, WindowHandle, point, px, size,
};
use paralog::about::{About, GitVersion};
use paralog::branches::dialogs::{BlockedDialog, NewBranchDialog};
use paralog::branches::{BranchCommand, Mode, RefTarget};
use paralog::diff::model::{UnifiedRow, unified_rows};
use paralog::diff::paint::{SelectEvent, Target};
use paralog::diff::selection::Pane;
use paralog::file_history::FileCommand;
use paralog::history::dialogs::{MessageDialog, ResetDialog};
use paralog::history::rebase_dialog::RebaseDialog;
use paralog::history::{HistoryCommand, RebaseAction};
use paralog::i18n::{Locale, set_locale};
use paralog::log::model::RefKind;
use paralog::log::view::FilterKind;
use paralog::merge::conflicts::ConflictsDialog;
use paralog::project::{Notice, Project, Report};
use paralog::remote::RemoteCommand;
use paralog::remote::dialogs::{CredentialsDialog, PullDialog, PullOption, UpdateProjectDialog};
use paralog::remote::push::PushDialog;
use paralog::settings::dialog::{Category, SettingsDialog};
use paralog::stash::StashCommand;
use paralog::text_selection::Place;
use paralog::welcome::{Page, Welcome};
use paralog::workspace::{Tab, Workspace};
use support::Fixture;
use ui::ThemeMode;

struct Variant {
    suffix: &'static str,
    locale: Locale,
    mode: ThemeMode,
}

const VARIANTS: [Variant; 3] = [
    Variant {
        suffix: "light",
        locale: Locale::ZhCn,
        mode: ThemeMode::Light,
    },
    Variant {
        suffix: "dark",
        locale: Locale::ZhCn,
        mode: ThemeMode::Dark,
    },
    Variant {
        suffix: "en",
        locale: Locale::En,
        mode: ThemeMode::Light,
    },
];

struct Harness {
    cx: HeadlessAppContext,
    output: PathBuf,
    written: usize,
    /// The folder of the settings the app keeps while the screenshots are taken.
    _settings: tempfile::TempDir,
}

impl Harness {
    /// Opens the project in `path` the way it looks the first time, in the language and
    /// palette of `variant`.
    fn open(&mut self, path: &Path, variant: &Variant) -> WindowHandle<Workspace> {
        set_locale(variant.locale);
        let mode = variant.mode;
        let root = path.canonicalize().expect("the repository exists");
        self.cx.update(|cx| {
            paralog::settings::update(cx, |settings| {
                settings.theme = mode;
                settings.remote.incoming = paralog::settings::IncomingCheck::None;
                settings.forget(&root);
            })
        });
        let project = self
            .cx
            .update(|cx| Project::open(path, cx))
            .expect("the repository opens");
        let window = self
            .cx
            .open_window(size(px(1280.), px(760.)), |window, cx| {
                cx.new(|cx| Workspace::new(project.clone(), window, cx))
            })
            .expect("a headless window opens");
        self.settle(Duration::from_secs(60), |cx| {
            window
                .read(cx)
                .is_ok_and(|workspace| workspace.log().read(cx).snapshot().is_some())
        });
        window
    }

    /// Runs tasks until `ready` holds.
    fn settle(&mut self, limit: Duration, ready: impl Fn(&gpui::App) -> bool) {
        let started = Instant::now();
        loop {
            self.cx.run_until_parked();
            if self.cx.update(|cx| ready(cx)) {
                self.cx.run_until_parked();
                return;
            }
            assert!(started.elapsed() < limit, "the window never became ready");
            self.cx.advance_clock(Duration::from_millis(50));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn capture(&mut self, window: impl Into<AnyWindowHandle>, name: &str) {
        let image = self
            .cx
            .capture_screenshot(window.into())
            .expect("the window renders to an image");
        image
            .save(self.output.join(format!("{name}.png")))
            .expect("the screenshot can be written");
        self.written += 1;
    }

    /// Moves the pointer to `position` in `window`.
    fn move_pointer(&mut self, window: impl Into<AnyWindowHandle>, position: Point<Pixels>) {
        self.cx
            .update_window(window.into(), |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window is open");
        self.cx.run_until_parked();
    }

    /// Rests the pointer on `control` of the comparison beside the local changes, long
    /// enough for its tooltip to show.
    fn hover_control(&mut self, window: WindowHandle<Workspace>, control: Target) {
        let area = self
            .cx
            .update(|cx| {
                let preview = window
                    .read(cx)
                    .expect("the window is open")
                    .commit_panel()
                    .read(cx)
                    .preview()
                    .clone();
                preview.read(cx).control_bounds(control)
            })
            .expect("the control is in view");
        self.move_pointer(window, area.center());
        self.cx.advance_clock(Duration::from_millis(600));
        self.cx.run_until_parked();
    }

    fn close(&mut self, window: impl Into<AnyWindowHandle>) {
        self.cx
            .update_window(window.into(), |_, window, _| window.remove_window())
            .expect("the window is still open");
        self.cx.run_until_parked();
    }

    /// Opens the welcome window in the language and palette of `variant`.
    fn open_welcome(&mut self, variant: &Variant) -> WindowHandle<Welcome> {
        set_locale(variant.locale);
        let mode = variant.mode;
        self.cx
            .update(|cx| paralog::settings::update(cx, |settings| settings.theme = mode));
        let window = self
            .cx
            .open_window(size(px(820.), px(560.)), |window, cx| {
                cx.new(|cx| Welcome::new(window, cx))
            })
            .expect("a headless window opens");
        self.cx.run_until_parked();
        window
    }
}

/// Closes dialog `T` if it is open.
fn dismiss<T: gpui::EventEmitter<gpui::DismissEvent>>(
    harness: &mut Harness,
    window: WindowHandle<Workspace>,
) {
    harness
        .cx
        .update(|cx| {
            window.update(cx, |workspace, _, cx| {
                if let Some(dialog) = workspace.modal_view::<T>() {
                    dialog.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
                }
            })
        })
        .expect("the window is open");
    harness.cx.run_until_parked();
}

fn main() {
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|argument| !argument.starts_with('-'))
        .collect();
    let wanted = |name: &str| {
        filters.is_empty()
            || filters
                .iter()
                .any(|filter| name.starts_with(filter.as_str()))
    };
    if wanted("time-zones") {
        // The secondary time zone shows only away from it, so the computer is in New York,
        // as a traveller from Beijing finds it.
        // SAFETY: no other thread runs yet to read the environment.
        unsafe { std::env::set_var("TZ", "America/New_York") };
    }
    let output = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("screenshots");
    std::fs::create_dir_all(&output).expect("the screenshot folder can be created");

    let text_system = gpui_platform::current_platform(true).text_system();
    let cx = HeadlessAppContext::with_platform(text_system, Arc::new(()), || {
        gpui_platform::current_headless_renderer()
    });
    let settings = tempfile::tempdir().expect("a temporary folder can be created");
    let settings_file = settings.path().join("settings.json");
    let mut harness = Harness {
        cx,
        output,
        written: 0,
        _settings: settings,
    };
    harness.cx.update(|cx| paralog::init(cx, settings_file));
    support::hermetic_git();

    let fixture = Fixture::project();
    if wanted("log") {
        for variant in &VARIANTS {
            let window = harness.open(fixture.path(), variant);
            harness.capture(window, &format!("log-{}", variant.suffix));
            harness.close(window);
        }
    }
    if wanted("diff") {
        for variant in &VARIANTS[..2] {
            let window = harness.open(fixture.path(), variant);
            let row = harness.cx.update(|cx| {
                let workspace = window.read(cx).unwrap();
                let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
                (0..snapshot.len())
                    .find(|row| {
                        snapshot.commit(*row).1.subject
                            == "fix: exit with an error code when the config is broken"
                    })
                    .unwrap()
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        workspace
                            .log()
                            .update(cx, |log, cx| log.reveal_row(row, cx));
                    })
                })
                .unwrap();
            harness.settle(Duration::from_secs(10), |cx| {
                let workspace = window.read(cx).unwrap();
                let details = workspace.log().read(cx).details().read(cx);
                !details.is_loading() && !details.files().is_empty()
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let details = workspace.log().read(cx).details().clone();
                        details.update(cx, |details, cx| {
                            let file = details
                                .files()
                                .iter()
                                .position(|file| file.path == support::GO_SERVICE_PATH)
                                .unwrap();
                            let row = details.row_of_file(file).unwrap();
                            details.open_row(row, cx);
                        });
                    })
                })
                .unwrap();
            harness.settle(Duration::from_secs(10), |cx| {
                let workspace = window.read(cx).unwrap();
                workspace
                    .active_diff()
                    .is_some_and(|diff| !diff.read(cx).is_loading())
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("diff-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let diff = workspace.active_diff().unwrap().clone();
                        diff.update(cx, |diff, cx| {
                            diff.set_mode(paralog::diff::paint::DiffMode::Unified, cx)
                        });
                    })
                })
                .unwrap();
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("diff-unified-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let diff = workspace.active_diff().unwrap().clone();
                        diff.update(cx, |diff, cx| {
                            let changed = unified_rows(diff.layout())
                                .iter()
                                .position(|row| matches!(row, UnifiedRow::Removed { .. }))
                                .unwrap() as u32;
                            diff.select(
                                SelectEvent::Press {
                                    pane: Pane::Unified,
                                    place: Place::new(changed - 2, 4),
                                    extend: false,
                                    clicks: 1,
                                },
                                cx,
                            );
                            diff.select(
                                SelectEvent::Drag {
                                    place: Place::new(changed + 2, 18),
                                    overshoot: px(0.),
                                },
                                cx,
                            );
                            diff.select(SelectEvent::Release, cx);
                        });
                    })
                })
                .unwrap();
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("diff-selection-{}", variant.suffix));
            harness.close(window);
        }
    }
    if wanted("filter") {
        for variant in &VARIANTS[..2] {
            let window = harness.open(fixture.path(), variant);
            harness.capture(window, "scratch");
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.log().update(cx, |log, cx| {
                            let mut filters = log.filters().clone();
                            filters.users = vec!["kirk@example.com".into()];
                            log.set_filters(filters, cx);
                            log.open_filter(FilterKind::Branch, window, cx);
                        });
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(10), |cx| {
                window
                    .read(cx)
                    .is_ok_and(|workspace| !workspace.log().read(cx).is_filtering())
            });
            harness.capture(window, &format!("filter-{}", variant.suffix));
            harness.close(window);
        }
    }
    if wanted("changes") {
        let edited = Fixture::project();
        edited.edit_working_tree();
        for variant in &VARIANTS {
            let window = harness.open(edited.path(), variant);
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace.project().read(cx).changes().read(cx).is_loaded()
                })
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.activate(Tab::Changes, window, cx);
                        workspace.commit_panel().update(cx, |panel, cx| {
                            panel.message().update(cx, |input, cx| {
                                input.set_text("fix(wechat): verify the callback signature", cx)
                            });
                            let entry = panel
                                .entries()
                                .iter()
                                .position(|entry| entry.key.path == support::GO_SERVICE_PATH)
                                .expect("the edited Go service is listed");
                            panel.choose_entry(entry, cx);
                        })
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    let panel = workspace.commit_panel().read(cx);
                    panel.preview().read(cx).text_diff().is_some()
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("changes-{}", variant.suffix));
            harness.hover_control(window, Target::Revert(0));
            harness.capture(window, "scratch");
            harness.capture(window, &format!("changes-control-tip-{}", variant.suffix));
            harness.hover_control(window, Target::Include(1));
            harness.capture(window, "scratch");
            harness.capture(
                window,
                &format!("changes-control-include-{}", variant.suffix),
            );
            harness.move_pointer(window, point(px(4.), px(4.)));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let preview = workspace.commit_panel().read(cx).preview().clone();
                        preview.update(cx, |preview, cx| {
                            preview.set_mode(paralog::diff::paint::DiffMode::Unified, cx)
                        });
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(
                window,
                &format!("changes-preview-unified-{}", variant.suffix),
            );
            harness.hover_control(window, Target::Revert(0));
            harness.capture(window, "scratch");
            harness.capture(
                window,
                &format!("changes-control-tip-unified-{}", variant.suffix),
            );
            harness.move_pointer(window, point(px(4.), px(4.)));

            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        workspace.commit_panel().update(cx, |panel, cx| {
                            let entry = panel
                                .entries()
                                .iter()
                                .position(|entry| entry.key.path == support::GO_SERVICE_PATH)
                                .expect("the edited Go service is listed");
                            panel.open_diff(entry, cx);
                        })
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .active_diff()
                        .is_some_and(|diff| diff.read(cx).text_diff().is_some())
                })
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let diff = workspace.active_diff().unwrap().clone();
                        diff.update(cx, |diff, cx| diff.toggle_hunk(1, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("changes-diff-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let diff = workspace.active_diff().unwrap().clone();
                        diff.update(cx, |diff, cx| {
                            diff.set_mode(paralog::diff::paint::DiffMode::Unified, cx)
                        });
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("changes-unified-{}", variant.suffix));
            harness.close(window);
        }
    }
    if wanted("branches") {
        for variant in &VARIANTS[..2] {
            let fixture = Fixture::project();
            fixture.git(&["switch", "-q", "feat/login"]);
            fixture.git(&["switch", "-q", "main"]);
            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.show_branches(point(px(240.), px(36.)), window, cx);
                        let popup = workspace.branch_popup().expect("the popup opens");
                        popup.update(cx, |popup, cx| popup.pick("feat/wechat", window, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("branch-popup-{}", variant.suffix));

            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_branch_command(
                            BranchCommand::NewBranch {
                                repos: vec![0],
                                start: Some("origin/main".into()),
                            },
                            window,
                            cx,
                        );
                        let dialog = workspace
                            .modal_view::<NewBranchDialog>()
                            .expect("the dialog opens");
                        let name = dialog.read(cx).name().clone();
                        name.update(cx, |input, cx| input.set_text("feat/login", cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("new-branch-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        if let Some(dialog) = workspace.modal_view::<NewBranchDialog>() {
                            dialog.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
                        }
                    })
                })
                .expect("the window is open");

            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_branch_command(
                            BranchCommand::Compare(RefTarget::new(
                                RefKind::Local,
                                "feat/wechat",
                                vec![0],
                            )),
                            window,
                            cx,
                        );
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .active_compare()
                        .is_some_and(|compare| compare.read(cx).details().read(cx).info().is_some())
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("compare-{}", variant.suffix));
            harness.close(window);

            let diverged = Fixture::diverged();
            let window = harness.open(diverged.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_branch_command(
                            BranchCommand::Checkout {
                                target: RefTarget::new(RefKind::Local, "other", vec![0]),
                                mode: Mode::Plain,
                            },
                            window,
                            cx,
                        );
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window
                    .read(cx)
                    .is_ok_and(|workspace| workspace.modal_view::<BlockedDialog>().is_some())
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("blocked-{}", variant.suffix));
            harness.close(window);
        }
    }
    if wanted("console") {
        for variant in &VARIANTS[..2] {
            // The operations change the repository, so each round gets its own.
            let fixture = Fixture::project();
            let window = harness.open(fixture.path(), variant);
            let project = harness
                .cx
                .update(|cx| window.read(cx).map(|workspace| workspace.project().clone()))
                .expect("the window is open");
            harness.cx.update(|cx| {
                project.update(cx, |project, cx| {
                    project.run_operation(
                        "删除分支",
                        |context| {
                            context.git(0, |git| git.args(["branch", "-d", "feat/wechat"]))?;
                            Ok(Report::default())
                        },
                        cx,
                    );
                    project.run_operation(
                        "合并",
                        |context| {
                            context.git(0, |git| {
                                git.args([
                                    "merge",
                                    "--no-ff",
                                    "feat/wechat",
                                    "-m",
                                    "Merge branch 'feat/wechat'",
                                ])
                            })?;
                            Ok(Notice::new("已将 feat/wechat 合并到 main").into())
                        },
                        cx,
                    );
                    project.run_operation(
                        "新建标记",
                        |context| {
                            context.git(0, |git| {
                                git.args([
                                    "tag",
                                    "-a",
                                    "v0.3.0",
                                    "-m",
                                    "v0.3.0: payments move to one service on stripe 23, the trace \
                                     view ships with the new palette, wechat pay callbacks verify \
                                     their signatures and the config errors exit with a code",
                                ])
                            })?;
                            Ok(Notice::new("已新建标记 v0.3.0").into())
                        },
                        cx,
                    );
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("operation-running-{}", variant.suffix));
            harness.settle(Duration::from_secs(30), |cx| {
                let project = project.read(cx);
                project.running().is_none() && project.loading().is_none()
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("operation-notices-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.activate(Tab::Console, window, cx)
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("console-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("stash") {
        for variant in &VARIANTS[..2] {
            let fixture = Fixture::project();
            fixture.write("src/main.rs", "fn main() {\n    run();\n}\n");
            fixture.write("docs/plan.md", "# 计划\n\n- 先做退款\n");
            fixture.git(&["stash", "push", "--include-untracked", "-m", "退款做到一半"]);
            fixture.write("src/payments.rs", "pub fn refund() {}\n");
            fixture.git(&["stash", "push", "-m", "try another refund flow"]);
            fixture.write("README.md", "# Project\n\nNotes to stash.\n");
            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.activate(Tab::Stash, window, cx);
                        workspace.stash_panel().update(cx, |panel, cx| {
                            panel.toggle(1, cx);
                            panel.select(2, cx);
                        });
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("stash-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_stash_command(
                            StashCommand::Save {
                                repos: vec![0],
                                spec: None,
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("stash-dialog-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("welcome") {
        let parent = tempfile::tempdir().expect("a temporary folder can be created");
        let projects = support::named_projects(parent.path());
        harness.cx.update(|cx| {
            paralog::settings::update(cx, |settings| {
                settings.projects.clear();
                for (index, path) in projects.iter().enumerate().rev() {
                    settings.opened(path, index as i64);
                }
            })
        });
        for variant in &VARIANTS {
            let window = harness.open_welcome(variant);
            harness.settle(Duration::from_secs(10), |cx| {
                window.read(cx).is_ok_and(|welcome| {
                    projects
                        .iter()
                        .filter(|path| path.exists())
                        .all(|path| welcome.checkout(path).is_some())
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("welcome-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |welcome, window, cx| {
                        welcome.open_menu(1, point(px(560.), px(170.)), window, cx)
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("welcome-menu-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |welcome, window, cx| {
                        welcome.show_page(Page::Customize, window, cx)
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("welcome-customize-{}", variant.suffix));
            harness.close(window);
        }
        harness
            .cx
            .update(|cx| paralog::settings::update(cx, |settings| settings.projects.clear()));
        let window = harness.open_welcome(&VARIANTS[0]);
        harness.capture(window, "scratch");
        harness.capture(window, "welcome-empty-light");
        harness.close(window);
    }

    if wanted("settings") {
        for variant in &VARIANTS[..2] {
            let fixture = Fixture::project();
            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.open_settings(window, cx)
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("settings-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let dialog = workspace.modal_view::<SettingsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| {
                            dialog.select(Category::Code, cx);
                            dialog.set_code_theme(ui::CodeTheme::One, cx);
                        });
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("settings-code-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let dialog = workspace.modal_view::<SettingsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| {
                            dialog.select(Category::Git, cx);
                            dialog.test_git(cx);
                        });
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(10), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .modal_view::<SettingsDialog>()
                        .is_some_and(|dialog| {
                            !matches!(
                                dialog.read(cx).check(),
                                paralog::settings::dialog::GitCheck::Testing
                            )
                        })
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("settings-git-{}", variant.suffix));
            for (category, name) in [
                (Category::Changelists, "changelists"),
                (Category::Confirmation, "confirmation"),
                (Category::FileColors, "file-colors"),
                (Category::Log, "log"),
            ] {
                harness
                    .cx
                    .update(|cx| {
                        window.update(cx, |workspace, _, cx| {
                            let dialog = workspace.modal_view::<SettingsDialog>().unwrap();
                            dialog.update(cx, |dialog, cx| dialog.select(category, cx));
                        })
                    })
                    .expect("the window is open");
                harness.cx.run_until_parked();
                harness.capture(window, "scratch");
                harness.capture(window, &format!("settings-{name}-{}", variant.suffix));
            }
            harness.close(window);
        }
    }

    if wanted("time-zones") {
        let beijing: chrono_tz::Tz = "Asia/Shanghai".parse().unwrap();
        harness.cx.update(|cx| {
            paralog::settings::update(cx, |settings| settings.secondary_time_zone = Some(beijing))
        });
        for variant in &VARIANTS {
            let fixture = Fixture::project();
            let window = harness.open(fixture.path(), variant);
            harness.capture(window, "scratch");
            harness.capture(window, &format!("time-zones-log-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.open_settings(window, cx);
                        let dialog = workspace.modal_view::<SettingsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| dialog.select(Category::System, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("time-zones-settings-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        let dialog = workspace.modal_view::<SettingsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| dialog.open_time_zones(window, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("time-zones-picker-{}", variant.suffix));
            harness.close(window);
        }
        harness.cx.update(|cx| {
            paralog::settings::update(cx, |settings| settings.secondary_time_zone = None)
        });
    }

    if wanted("file-history") {
        for variant in &VARIANTS[..2] {
            let fixture = Fixture::project();
            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_file_command(
                            FileCommand::ShowHistory {
                                repo: 0,
                                path: "src/main.rs".into(),
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace.active_file_history().is_some_and(|view| {
                        let view = view.read(cx);
                        !view.is_loading()
                            && view
                                .preview()
                                .is_some_and(|preview| !preview.read(cx).is_loading())
                    })
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("file-history-{}", variant.suffix));

            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_file_command(
                            FileCommand::Annotate {
                                repo: 0,
                                path: "src/main.rs".into(),
                                revision: None,
                                line: None,
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .active_annotate()
                        .is_some_and(|view| view.read(cx).annotation().is_some())
                })
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let view = workspace.active_annotate().unwrap().clone();
                        view.update(cx, |view, cx| {
                            view.toggle_highlight(2, cx);
                            view.hover(Some((2, point(px(560.), px(176.)))), cx);
                        });
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(5), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .active_annotate()
                        .is_some_and(|view| view.read(cx).shows_card())
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("annotate-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("worktrees") {
        for variant in &VARIANTS[..2] {
            let (fixture, _origin) = Fixture::with_origin();
            let root = fixture.path().canonicalize().unwrap();
            let name = root.file_name().unwrap().to_string_lossy().into_owned();
            let beside = |branch: &str| {
                root.parent()
                    .unwrap()
                    .join(format!("{name}-{}", branch.replace('/', "-")))
            };
            let (cart, hotfix, gone) = (beside("feat/cart"), beside("hotfix"), beside("old"));
            fixture.git(&[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat/cart",
                cart.to_str().unwrap(),
            ]);
            fixture.git(&[
                "worktree",
                "add",
                "-q",
                "-b",
                "hotfix",
                hotfix.to_str().unwrap(),
            ]);
            fixture.git(&["worktree", "add", "-q", "-b", "old", gone.to_str().unwrap()]);
            fixture.git(&["worktree", "lock", hotfix.to_str().unwrap()]);
            std::fs::remove_dir_all(&gone).unwrap();
            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.activate(Tab::Worktrees, window, cx)
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(10), |cx| {
                window
                    .read(cx)
                    .is_ok_and(|workspace| !workspace.worktrees().read(cx).is_loading())
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("worktrees-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_worktree_command(
                            paralog::worktrees::WorktreeCommand::New {
                                repo: 0,
                                branch: None,
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("worktree-new-{}", variant.suffix));
            harness.close(window);
            for path in [cart, hotfix] {
                std::fs::remove_dir_all(path).ok();
            }

            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_remote_command(
                            RemoteCommand::ManageRemotes {
                                repo: None,
                                adding: false,
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("remotes-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        let dialog = workspace
                            .modal_view::<paralog::remote::remotes::RemotesDialog>()
                            .unwrap();
                        dialog.update(cx, |dialog, cx| dialog.edit(None, window, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("remote-add-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("clone") {
        for variant in &VARIANTS[..2] {
            harness.cx.update(|cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                    "https://example.com/acme/shop.git".to_owned(),
                ))
            });
            let window = harness.open_welcome(variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |welcome, window, cx| {
                        welcome.open_clone_dialog(window, cx)
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("clone-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("looks") {
        let looks = [
            (
                "solarized",
                ThemeMode::Dark,
                ui::Accent::Teal,
                ui::CodeTheme::Solarized,
                15.,
            ),
            (
                "github",
                ThemeMode::Light,
                ui::Accent::Green,
                ui::CodeTheme::Github,
                13.,
            ),
            (
                "catppuccin",
                ThemeMode::Dark,
                ui::Accent::Purple,
                ui::CodeTheme::Catppuccin,
                14.,
            ),
        ];
        for (name, mode, accent, code_theme, size) in looks {
            let variant = Variant {
                suffix: name,
                locale: Locale::ZhCn,
                mode,
            };
            harness.cx.update(|cx| {
                paralog::settings::update(cx, |settings| {
                    settings.accent = accent;
                    settings.code_theme = code_theme;
                    settings.code_font_size = size;
                })
            });
            let window = harness.open(fixture.path(), &variant);
            let row = harness.cx.update(|cx| {
                let workspace = window.read(cx).unwrap();
                let snapshot = workspace.log().read(cx).snapshot().unwrap().clone();
                (0..snapshot.len())
                    .find(|row| {
                        snapshot.commit(*row).1.subject
                            == "fix: exit with an error code when the config is broken"
                    })
                    .unwrap()
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        workspace
                            .log()
                            .update(cx, |log, cx| log.reveal_row(row, cx));
                    })
                })
                .unwrap();
            harness.settle(Duration::from_secs(10), |cx| {
                let workspace = window.read(cx).unwrap();
                let details = workspace.log().read(cx).details().read(cx);
                !details.is_loading() && !details.files().is_empty()
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let details = workspace.log().read(cx).details().clone();
                        details.update(cx, |details, cx| {
                            let file = details
                                .files()
                                .iter()
                                .position(|file| file.path == support::GO_SERVICE_PATH)
                                .unwrap();
                            let row = details.row_of_file(file).unwrap();
                            details.open_row(row, cx);
                        });
                    })
                })
                .unwrap();
            harness.settle(Duration::from_secs(10), |cx| {
                let workspace = window.read(cx).unwrap();
                workspace
                    .active_diff()
                    .is_some_and(|diff| !diff.read(cx).is_loading())
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("look-{name}"));
            harness.close(window);
        }
        harness.cx.update(|cx| {
            paralog::settings::update(cx, |settings| {
                settings.accent = ui::Accent::default();
                settings.code_theme = ui::CodeTheme::default();
                settings.code_font_size = ui::DEFAULT_CODE_FONT_SIZE;
            })
        });
        for variant in &VARIANTS[..1] {
            let window = harness.open_welcome(variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |welcome, window, cx| {
                        welcome.show_page(Page::Customize, window, cx)
                    })
                })
                .unwrap();
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("customize-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("changelists") {
        let edited = Fixture::project();
        edited.edit_working_tree();
        for variant in &VARIANTS[..2] {
            let window = harness.open(edited.path(), variant);
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace.project().read(cx).changes().read(cx).is_loaded()
                })
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        let changes = workspace.project().read(cx).changes().clone();
                        changes.update(cx, |changes, cx| {
                            let login = changes.create_changelist("登录改版", false, cx);
                            changes.move_to_changelist(
                                &[paralog::changes::model::FileKey::new(
                                    0,
                                    support::GO_SERVICE_PATH,
                                )],
                                login,
                                cx,
                            );
                        });
                        let files = vec![paralog::changes::model::FileKey::new(0, "README.md")];
                        workspace.ask_about_changelist(
                            paralog::changes::panel::ChangelistRequest::Move(files),
                            window,
                            cx,
                        );
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("changelists-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("revision") {
        for variant in &VARIANTS[..2] {
            let window = harness.open(fixture.path(), variant);
            let head = harness.cx.update(|cx| {
                let workspace = window.read(cx).unwrap();
                workspace.log().read(cx).snapshot().unwrap().commit(0).1.id
            });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.open_revision(0, head, window, cx)
                    })
                })
                .unwrap();
            let loaded = |cx: &gpui::App| {
                let workspace = window.read(cx).unwrap();
                workspace
                    .active_revision()
                    .is_some_and(|view| !view.read(cx).is_loading())
            };
            harness.settle(Duration::from_secs(10), loaded);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        let view = workspace.active_revision().unwrap().clone();
                        view.update(cx, |view, cx| {
                            let folder = view.row_of("services/testenv").unwrap();
                            view.activate(folder, window, cx);
                            let file = view.row_of(support::GO_SERVICE_PATH).unwrap();
                            view.activate(file, window, cx);
                        });
                    })
                })
                .unwrap();
            harness.settle(Duration::from_secs(10), loaded);
            harness.capture(window, "scratch");
            harness.capture(window, &format!("revision-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("about") {
        for variant in &VARIANTS {
            set_locale(variant.locale);
            let mode = variant.mode;
            harness
                .cx
                .update(|cx| paralog::settings::update(cx, |settings| settings.theme = mode));
            let window = harness
                .cx
                .open_window(size(px(340.), px(300.)), |window, cx| {
                    cx.new(|cx| About::new(window, cx))
                })
                .expect("a headless window opens");
            harness.settle(Duration::from_secs(10), |cx| {
                window
                    .read(cx)
                    .is_ok_and(|about| about.git() != &GitVersion::Reading)
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("about-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("merge") {
        for variant in &VARIANTS[..2] {
            let fixture = Fixture::stopped_merge();
            let window = harness.open(fixture.path(), variant);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_history_command(
                            HistoryCommand::ResolveConflicts { repo: 0 },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("conflicts-{}", variant.suffix));
            dismiss::<ConflictsDialog>(&mut harness, window);

            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, window, cx| {
                        workspace.run_history_command(
                            HistoryCommand::MergeFile {
                                repo: 0,
                                path: "src/lib.rs".to_owned(),
                            },
                            window,
                            cx,
                        )
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .active_merge()
                        .is_some_and(|merge| merge.read(cx).is_ready())
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("merge-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let merge = workspace.active_merge().unwrap().clone();
                        merge.update(cx, |merge, cx| merge.apply(0, true, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("merge-applied-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("history") {
        for variant in &VARIANTS[..2] {
            let (fixture, _origin) = Fixture::with_origin();
            fixture.git(&["switch", "-q", "-c", "other"]);
            fixture.commit(
                "src/helper.rs",
                "pub fn help() {}",
                "feat(other): add a helper",
            );
            fixture.git(&["switch", "-q", "main"]);
            fixture.commit(
                "src/config.rs",
                "pub struct Config;",
                "feat: parse the config",
            );
            fixture.commit("src/main.rs", "// exit", "fix(cli): 保持退出码不变");
            fixture.commit("README.md", "flags", "docs: describe the flags");
            let base = fixture.git(&["rev-parse", "HEAD~2"]);
            let base = vcs::ObjectId::from_hex(base.as_bytes()).expect("git prints hashes");
            let window = harness.open(fixture.path(), variant);
            let update = |harness: &mut Harness,
                          change: &dyn Fn(
                &mut Workspace,
                &mut gpui::Window,
                &mut gpui::Context<Workspace>,
            )| {
                harness
                    .cx
                    .update(|cx| {
                        window.update(cx, |workspace, window, cx| change(workspace, window, cx))
                    })
                    .expect("the window is open");
                harness.cx.run_until_parked();
            };

            update(&mut harness, &|workspace, window, cx| {
                workspace.log().update(cx, |log, cx| {
                    log.reveal_row(1, cx);
                    log.open_commit_menu(point(px(620.), px(250.)), window, cx);
                });
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("commit-menu-{}", variant.suffix));
            update(&mut harness, &|workspace, _, cx| {
                let menu = workspace
                    .log()
                    .read(cx)
                    .context_menu()
                    .expect("the menu is open");
                menu.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
            });

            update(&mut harness, &|workspace, window, cx| {
                workspace.run_history_command(
                    HistoryCommand::Reset {
                        repo: 0,
                        commit: base,
                        mode: None,
                    },
                    window,
                    cx,
                )
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("reset-{}", variant.suffix));
            dismiss::<ResetDialog>(&mut harness, window);

            let head = fixture.git(&["rev-parse", "HEAD"]);
            let head = vcs::ObjectId::from_hex(head.as_bytes()).expect("git prints hashes");
            update(&mut harness, &|workspace, window, cx| {
                workspace.run_history_command(
                    HistoryCommand::Squash {
                        repo: 0,
                        commits: vec![base, head],
                        message: None,
                    },
                    window,
                    cx,
                )
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("squash-{}", variant.suffix));
            dismiss::<MessageDialog>(&mut harness, window);

            update(&mut harness, &|workspace, window, cx| {
                workspace.run_history_command(
                    HistoryCommand::Rebase {
                        repo: 0,
                        base,
                        steps: None,
                    },
                    window,
                    cx,
                );
                let dialog = workspace.modal_view::<RebaseDialog>().expect("it opens");
                dialog.update(cx, |dialog, cx| {
                    dialog.choose(1, cx);
                    dialog.set_action(RebaseAction::Squash, cx);
                    dialog.choose(0, cx);
                    dialog.set_action(RebaseAction::Drop, cx);
                    dialog.choose(1, cx);
                });
            });
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .modal_view::<RebaseDialog>()
                        .is_some_and(|dialog| {
                            let details = dialog.read(cx).details().read(cx);
                            details.info().is_some()
                        })
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("rebase-{}", variant.suffix));
            update(&mut harness, &|workspace, _, cx| {
                let dialog = workspace.modal_view::<RebaseDialog>().expect("it is open");
                dialog.update(cx, |dialog, cx| {
                    for index in 0..dialog.entries().len() {
                        dialog.choose(index, cx);
                        dialog.set_action(RebaseAction::Pick, cx);
                    }
                    dialog.choose(1, cx);
                    dialog.set_action(RebaseAction::Edit, cx);
                    dialog.confirm(cx);
                });
            });
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    let project = workspace.project().read(cx);
                    project.running().is_none()
                        && project.loading().is_none()
                        && project.repos()[0].refs.operation.is_some()
                })
            });
            update(&mut harness, &|workspace, window, cx| {
                workspace.show_branches(point(px(240.), px(36.)), window, cx)
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("rebase-paused-{}", variant.suffix));
            harness.close(window);
        }
    }

    if wanted("remote") {
        paralog::remote::askpass::start(Path::new(env!("CARGO_BIN_EXE_paralog")))
            .expect("prompts can be served");
        for variant in &VARIANTS[..2] {
            let (fixture, _origin) = Fixture::with_origin();
            fixture.git(&["switch", "-q", "-c", "feat/pay"]);
            fixture.commit(
                "src/pay.rs",
                "pub fn pay() {}",
                "feat(pay): accept card payments",
            );
            fixture.commit(
                "src/pay.rs",
                "pub fn refund() {}",
                "feat(pay): 支持部分退款",
            );
            fixture.commit("src/pay.rs", "// verify", "fix(pay): 回调先校验签名再入账");
            let window = harness.open(fixture.path(), variant);
            let run = |harness: &mut Harness, command: RemoteCommand| {
                harness
                    .cx
                    .update(|cx| {
                        window.update(cx, |workspace, window, cx| {
                            workspace.run_command(command.into(), window, cx)
                        })
                    })
                    .expect("the window is open");
            };
            run(
                &mut harness,
                RemoteCommand::Push {
                    repos: vec![0],
                    branch: None,
                    up_to: None,
                },
            );
            harness.settle(Duration::from_secs(20), |cx| {
                window.read(cx).is_ok_and(|workspace| {
                    workspace
                        .modal_view::<PushDialog>()
                        .is_some_and(|dialog| dialog.read(cx).details().read(cx).info().is_some())
                })
            });
            harness.capture(window, "scratch");
            harness.capture(window, &format!("push-{}", variant.suffix));
            dismiss::<PushDialog>(&mut harness, window);

            run(&mut harness, RemoteCommand::Pull { repos: vec![0] });
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let dialog = workspace.modal_view::<PullDialog>().expect("it opens");
                        dialog.update(cx, |dialog, cx| dialog.toggle(PullOption::Rebase, cx));
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("pull-{}", variant.suffix));
            dismiss::<PullDialog>(&mut harness, window);

            run(
                &mut harness,
                RemoteCommand::UpdateProject {
                    repos: vec![0],
                    rebase: None,
                },
            );
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("update-{}", variant.suffix));
            dismiss::<UpdateProjectDialog>(&mut harness, window);

            let folder = fixture.path().to_owned();
            let git = std::thread::spawn(move || {
                let command = vcs::command::GitCommand::new(&folder)
                    .args(["credential", "fill"])
                    .stdin("protocol=https\nhost=git.example.com\n\n");
                vcs::command::run(&command, "pay", &vcs::command::Console::default())
                    .expect("git runs")
            });
            let prompt = |harness: &mut Harness, secret: bool| {
                harness.settle(Duration::from_secs(20), |cx| {
                    window.read(cx).is_ok_and(|workspace| {
                        workspace
                            .modal_view::<CredentialsDialog>()
                            .is_some_and(|dialog| {
                                dialog.read(cx).input().read(cx).is_masked() == secret
                            })
                    })
                });
            };
            prompt(&mut harness, false);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let dialog = workspace.modal_view::<CredentialsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| {
                            dialog
                                .input()
                                .update(cx, |input, cx| input.set_text("kirk", cx));
                            dialog.confirm(cx);
                        });
                    })
                })
                .expect("the window is open");
            prompt(&mut harness, true);
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let dialog = workspace.modal_view::<CredentialsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| {
                            dialog
                                .input()
                                .update(cx, |input, cx| input.set_text("password", cx))
                        });
                    })
                })
                .expect("the window is open");
            harness.cx.run_until_parked();
            harness.capture(window, "scratch");
            harness.capture(window, &format!("credentials-{}", variant.suffix));
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        let dialog = workspace.modal_view::<CredentialsDialog>().unwrap();
                        dialog.update(cx, |dialog, cx| dialog.cancel(cx));
                    })
                })
                .expect("the window is open");
            git.join().expect("git ends");
            harness.close(window);
        }
    }

    // A large repository given from outside, to see the log at scale and time it.
    if let Some(big) = std::env::var_os("PARALOG_SCREENSHOT_REPO")
        && wanted("big")
    {
        let started = Instant::now();
        let window = harness.open(Path::new(&big), &VARIANTS[1]);
        println!(
            "first screen of {} after {:?}",
            PathBuf::from(&big).display(),
            started.elapsed()
        );
        harness.capture(window, "big-top");
        let rows = harness.cx.update(|cx| {
            window
                .read(cx)
                .map(|workspace| {
                    workspace
                        .log()
                        .read(cx)
                        .snapshot()
                        .map_or(0, |snapshot| snapshot.len())
                })
                .unwrap()
        });
        let middle = rows / 2;
        harness
            .cx
            .update(|cx| {
                window.update(cx, |workspace, _, cx| {
                    workspace
                        .log()
                        .update(cx, |log, cx| log.reveal_row(middle, cx));
                })
            })
            .expect("the window is open");
        harness.cx.run_until_parked();
        let frame = Instant::now();
        harness.capture(window, "big-middle");
        println!(
            "{rows} rows; frame at row {middle} rendered in {:?}",
            frame.elapsed()
        );
        for text in [
            "parser login",
            "21053",
            "^fix: speed up the (parser|cache) [a-z]+$",
        ] {
            let started = Instant::now();
            harness
                .cx
                .update(|cx| {
                    window.update(cx, |workspace, _, cx| {
                        workspace.log().update(cx, |log, cx| {
                            let mut filters = log.filters().clone();
                            filters.regex = text.starts_with('^');
                            filters.text = text.into();
                            log.set_filters(filters, cx);
                        });
                    })
                })
                .expect("the window is open");
            harness.settle(Duration::from_secs(60), |cx| {
                window
                    .read(cx)
                    .is_ok_and(|workspace| !workspace.log().read(cx).is_filtering())
            });
            let found = harness.cx.update(|cx| {
                window
                    .read(cx)
                    .map(|workspace| {
                        workspace
                            .log()
                            .read(cx)
                            .snapshot()
                            .map_or(0, |snapshot| snapshot.len())
                    })
                    .unwrap()
            });
            println!(
                "filter {text:?}: {found} commits in {:?}",
                started.elapsed()
            );
        }
        harness.capture(window, "big-filtered");
        harness.close(window);
    }

    assert!(harness.written > 0, "nothing matched {filters:?}");
    println!(
        "wrote {} screenshots to {}",
        harness.written,
        harness.output.display()
    );
}
