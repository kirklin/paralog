pub mod appearance;
pub mod dialog;
pub mod gpg;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono_tz::Tz;
use gpui::{
    App, BorrowAppContext as _, Bounds, Global, Pixels, Task, Window, WindowBounds, point, px, size,
};
use serde::{Deserialize, Serialize};
use ui::{
    Accent, Appearance, CodeTheme, DEFAULT_CODE_FONT_SIZE, FileStatus, Look, StatusColor,
    StatusColors, ThemeMode,
};
use vcs::graph::SortMode;

use crate::i18n::Locale;
use crate::log::model::RefKind;

/// How many projects the welcome window keeps listing.
pub const RECENT_PROJECTS: usize = 50;
/// How many commit messages a project keeps to pick from again.
pub const RECENT_MESSAGES: usize = 20;
/// How long settings that change often, such as the size of a window, wait before they are
/// written.
pub const QUIET_TIME: Duration = Duration::from_millis(500);

/// What the user chose for the whole app, and how they left each project they opened.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeMode,
    /// The main color of the interface.
    pub accent: Accent,
    /// The colors source code is drawn in.
    pub code_theme: CodeTheme,
    /// The size source code is drawn at.
    pub code_font_size: f32,
    /// The language of the interface; the system's when unset.
    pub language: Option<Locale>,
    /// The time zone the user lives by, whose times show beside the device's wherever the
    /// two read differently.
    pub secondary_time_zone: Option<Tz>,
    /// The Git program; `git` from the search path when unset.
    pub git: Option<PathBuf>,
    /// Whether the projects open when the app quit open again when it starts.
    pub reopen_projects: bool,
    /// Whether the next start opens `open_projects` whatever `reopen_projects` says, as it
    /// does after a restart.
    pub reopen_once: bool,
    /// The projects that were open when the app quit, in the order their windows opened.
    pub open_projects: Vec<PathBuf>,
    /// The projects opened, most recent first.
    pub projects: Vec<RecentProject>,
    /// The folder the last clone went into.
    pub clone_folder: Option<PathBuf>,
    /// How commits are made and what they warn about.
    pub commit: CommitSettings,
    pub push: PushSettings,
    pub remote: RemoteSettings,
    /// How the log shows commits.
    pub log: LogSettings,
    /// How the history of a file shows its commits.
    pub file_history: FileHistorySettings,
    /// The colors of the names of files by their status.
    pub file_colors: FileColors,
    /// What the app asks before or after some operations.
    pub confirm: ConfirmSettings,
    pub changelists: ChangelistSettings,
}

/// What happens once a patch file is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AfterPatch {
    /// Asks whether to show the file.
    #[default]
    Ask,
    Nothing,
    /// Shows the file in its folder.
    Reveal,
}

/// What the app asks before or after some operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfirmSettings {
    /// Asks before dropping commits that aren't pushed; dropping pushed ones always asks.
    pub drop_commits: bool,
    pub after_patch: AfterPatch,
}

impl Default for ConfirmSettings {
    fn default() -> Self {
        Self {
            drop_commits: true,
            after_patch: AfterPatch::Ask,
        }
    }
}

/// How the app sorts changes into changelists by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChangelistSettings {
    /// Gathers what a cherry-pick or a revert leaves to resolve in a changelist of its own,
    /// and offers one for the changes of an undone commit.
    pub create_automatically: bool,
}

/// Which columns a list of commits shows beside the subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Columns {
    pub author: bool,
    pub hash: bool,
    pub date: bool,
    /// Whether and how each commit is signed.
    pub signature: bool,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            author: true,
            hash: false,
            date: true,
            signature: false,
        }
    }
}

/// Where the difference of the chosen file shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviewPlace {
    #[default]
    Bottom,
    Right,
}

/// How the log shows commits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogSettings {
    /// Shows one label for the references of a commit, named after the first.
    pub compact_references: bool,
    /// Writes the names of tags on their labels; a tag shows only its mark otherwise.
    pub tag_names: bool,
    /// Dates commits by when they were committed in place of when they were written.
    pub commit_time: bool,
    /// Puts the labels of references left of the subject.
    pub references_left: bool,
    /// Lists the changes of a merge commit against each of its parents too.
    pub changes_from_parents: bool,
    /// Shows the difference of the chosen file of the chosen commit.
    pub diff_preview: bool,
    pub diff_preview_place: PreviewPlace,
    pub columns: Columns,
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            compact_references: true,
            tag_names: false,
            commit_time: false,
            references_left: false,
            changes_from_parents: false,
            diff_preview: false,
            diff_preview_place: PreviewPlace::Bottom,
            columns: Columns::default(),
        }
    }
}

/// How the history of a file shows its commits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileHistorySettings {
    /// Shows the details of the chosen commit below the list.
    pub details: bool,
    /// Names the file of each commit, for a file that was renamed or moved.
    pub file_names: bool,
    pub diff_preview: bool,
    pub diff_preview_place: PreviewPlace,
    pub columns: Columns,
}

impl Default for FileHistorySettings {
    fn default() -> Self {
        Self {
            details: false,
            file_names: false,
            diff_preview: true,
            diff_preview_place: PreviewPlace::Right,
            columns: Columns::default(),
        }
    }
}

/// How commits are made and what they warn about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommitSettings {
    /// Commits what the index holds, listing staged and unstaged changes apart, in place of
    /// changelists.
    pub staging_area: bool,
    /// With the staging area, commits every tracked change when nothing is staged.
    pub commit_all: bool,
    /// Warns before committing files with CRLF line separators that Git keeps as they are.
    pub warn_crlf: bool,
    /// Warns before committing on a detached `HEAD` or in the middle of a rebase.
    pub warn_detached_head: bool,
    /// Warns before committing files larger than `large_file_limit` megabytes.
    pub warn_large_files: bool,
    pub large_file_limit: u32,
    /// Warns before committing names that Windows doesn't allow.
    pub warn_bad_file_names: bool,
    /// Picks commits already pushed to a protected branch with `-x`, which notes where they
    /// came from.
    pub cherry_pick_suffix: bool,
}

impl Default for CommitSettings {
    fn default() -> Self {
        Self {
            staging_area: false,
            commit_all: true,
            warn_crlf: true,
            warn_detached_head: true,
            warn_large_files: true,
            large_file_limit: 50,
            warn_bad_file_names: true,
            cherry_pick_suffix: true,
        }
    }
}

/// How pushes go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PushSettings {
    /// Brings in the remote's commits and pushes again, without asking, when the remote turns
    /// down a push of the current branch.
    pub update_when_rejected: bool,
    /// Shows the push dialog after committing with "commit and push".
    pub dialog_after_commit: bool,
    /// Shows it then only for pushes to protected branches.
    pub dialog_only_protected: bool,
}

impl Default for PushSettings {
    fn default() -> Self {
        Self {
            update_when_rejected: false,
            dialog_after_commit: true,
            dialog_only_protected: false,
        }
    }
}

/// How the app learns what the remotes have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IncomingCheck {
    /// Fetches from every remote now and then.
    Fetch,
    /// Asks the remotes for their branches now and then, without fetching.
    #[default]
    LsRemote,
    None,
}

/// Which tags fetching brings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FetchTags {
    /// As the Git configuration says.
    #[default]
    Auto,
    /// Every tag, removing local tags the remote no longer has.
    Sync,
    Always,
    Never,
}

impl FetchTags {
    pub const ALL: [FetchTags; 4] = [Self::Auto, Self::Sync, Self::Always, Self::Never];

    /// The option of `git fetch` that brings these tags.
    pub fn flag(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Sync => Some("--prune-tags"),
            Self::Always => Some("--tags"),
            Self::Never => Some("--no-tags"),
        }
    }
}

/// What a stash is compared with when its differences show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StashDiff {
    /// The file in the working tree now.
    #[default]
    Local,
    /// The commit the stash was made on.
    Parent,
}

/// How the app works with remotes and stashes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSettings {
    pub incoming: IncomingCheck,
    pub fetch_tags: FetchTags,
    pub stash_diff: StashDiff,
    /// How many times a fetch the user ran offered to fetch automatically.
    pub auto_fetch_offers: u8,
}

/// How many times a fetch the user runs offers to fetch automatically.
pub const MAX_AUTO_FETCH_OFFERS: u8 = 3;

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: Accent::default(),
            code_theme: CodeTheme::default(),
            code_font_size: DEFAULT_CODE_FONT_SIZE,
            language: None,
            secondary_time_zone: None,
            git: None,
            reopen_projects: true,
            reopen_once: false,
            open_projects: Vec::new(),
            projects: Vec::new(),
            clone_folder: None,
            commit: CommitSettings::default(),
            push: PushSettings::default(),
            remote: RemoteSettings::default(),
            log: LogSettings::default(),
            file_history: FileHistorySettings::default(),
            file_colors: FileColors::default(),
            confirm: ConfirmSettings::default(),
            changelists: ChangelistSettings::default(),
        }
    }
}

impl Settings {
    /// The state project `root` was left in.
    pub fn project(&self, root: &Path) -> Option<&ProjectState> {
        self.projects
            .iter()
            .find(|project| project.path == root)
            .map(|project| &project.state)
    }

    /// The state of project `root`, listing the project last when it is not listed yet.
    pub fn project_mut(&mut self, root: &Path) -> &mut ProjectState {
        let position = match self
            .projects
            .iter()
            .position(|project| project.path == root)
        {
            Some(position) => position,
            None => {
                self.projects.push(RecentProject::new(root, now()));
                self.projects.len() - 1
            }
        };
        &mut self.projects[position].state
    }

    /// Puts project `root` first among the recent ones, keeping its state, and lets the
    /// oldest ones go past [`RECENT_PROJECTS`].
    pub fn opened(&mut self, root: &Path, at: i64) {
        let mut project = match self
            .projects
            .iter()
            .position(|project| project.path == root)
        {
            Some(position) => self.projects.remove(position),
            None => RecentProject::new(root, at),
        };
        project.opened = at;
        self.projects.insert(0, project);
        self.projects.truncate(RECENT_PROJECTS);
    }

    /// Takes project `root` off the list of recent ones, with its state.
    pub fn forget(&mut self, root: &Path) {
        self.projects.retain(|project| project.path != root);
    }
}

/// A project the user opened and how they left it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecentProject {
    pub path: PathBuf,
    /// When it was last opened, in seconds since 1970.
    pub opened: i64,
    #[serde(default)]
    pub state: ProjectState,
}

impl RecentProject {
    fn new(path: &Path, opened: i64) -> Self {
        Self {
            path: path.to_path_buf(),
            opened,
            state: ProjectState::default(),
        }
    }
}

/// How the user left a project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectState {
    pub window: Option<SavedWindow>,
    pub layout: Layout,
    /// The branches and tags marked as favorites; the main line when never changed.
    pub favorites: Option<Vec<Favorite>>,
    /// The commit messages used, most recent first.
    pub messages: Vec<String>,
    /// The commit message being written.
    pub draft: String,
    /// How updating the project brings in remote commits; asked each time when unset.
    pub update: Option<UpdateMethod>,
    /// The Git program of this project alone; the app's when unset.
    pub git: Option<PathBuf>,
    /// The branches whose history is not rewritten, as regular expressions that match the
    /// whole name of a branch, the name of the remote left out; `master` and `main` when
    /// never set.
    pub protected_branches: Option<Vec<String>>,
    /// The changelists in their order; one list of every change when there are none.
    pub changelists: Vec<SavedChangelist>,
    /// What becomes of a changelist left without files once it isn't the active one.
    pub empty_changelist: EmptyChangelist,
}

/// What becomes of a changelist left without files once it isn't the active one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EmptyChangelist {
    /// Asks whether to delete it.
    #[default]
    Ask,
    Keep,
    Remove,
}

/// A changelist as kept between runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedChangelist {
    pub id: u32,
    pub name: String,
    /// Whether new changes join this list.
    pub active: bool,
    pub files: Vec<SavedFile>,
}

/// A changed file of a changelist.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFile {
    /// The folder of the file's repository from the project's folder, empty for the
    /// project's own repository.
    pub repo: String,
    /// The file's path in its repository.
    pub path: String,
}

/// A branch or tag marked as a favorite.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    pub kind: RefKind,
    pub name: String,
}

/// How updating the project brings remote commits into the current branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateMethod {
    Merge,
    Rebase,
}

impl UpdateMethod {
    pub fn from_rebase(rebase: bool) -> Self {
        if rebase { Self::Rebase } else { Self::Merge }
    }

    pub fn rebases(self) -> bool {
        self == Self::Rebase
    }
}

/// The tabs a project window always has, as kept for the next time it opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SavedTab {
    Changes,
    Stash,
    #[default]
    Log,
    Console,
    Worktrees,
}

/// Which tab and panels a project window shows and how wide they are.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// The tab shown last.
    pub tab: SavedTab,
    /// Whether the local changes show the difference of the chosen file beside them.
    pub diff_preview: bool,
    /// How wide the list of local changes is while the difference shows beside it.
    pub changes_width: f32,
    pub branches_open: bool,
    pub branches_width: f32,
    pub details_width: f32,
    pub sort: SortMode,
    pub long_edges: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            tab: SavedTab::Log,
            diff_preview: true,
            changes_width: crate::changes::panel::CHANGES_WIDTH.into(),
            branches_open: true,
            branches_width: crate::log::view::BRANCHES_WIDTH.into(),
            details_width: crate::log::view::DETAILS_WIDTH.into(),
            sort: SortMode::Standard,
            long_edges: false,
        }
    }
}

/// Where a window was and whether it filled the screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub state: WindowState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowState {
    #[default]
    Normal,
    Maximized,
    FullScreen,
}

impl SavedWindow {
    pub fn new(bounds: WindowBounds) -> Self {
        let (state, area) = match bounds {
            WindowBounds::Windowed(area) => (WindowState::Normal, area),
            WindowBounds::Maximized(area) => (WindowState::Maximized, area),
            WindowBounds::Fullscreen(area) => (WindowState::FullScreen, area),
        };
        Self {
            x: area.origin.x.into(),
            y: area.origin.y.into(),
            width: area.size.width.into(),
            height: area.size.height.into(),
            state,
        }
    }

    /// Where the window is when it does not fill the screen.
    pub fn area(&self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }

    pub fn bounds(&self) -> WindowBounds {
        let area = self.area();
        match self.state {
            WindowState::Normal => WindowBounds::Windowed(area),
            WindowState::Maximized => WindowBounds::Maximized(area),
            WindowState::FullScreen => WindowBounds::Fullscreen(area),
        }
    }
}

/// The settings and the file they are kept in.
pub struct SettingsStore {
    file: PathBuf,
    settings: Settings,
    /// Writes changes that wait for a quiet moment.
    pending: Option<Task<()>>,
}

impl Global for SettingsStore {}

impl SettingsStore {
    /// Reads the settings in `file`, starting from the defaults when it does not exist yet.
    pub fn load(file: PathBuf) -> Result<Self> {
        let settings = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("{} holds settings", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("{} can be read", file.display()));
            }
        };
        Ok(Self {
            file,
            settings,
            pending: None,
        })
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Writes the settings to a file beside the settings file, then puts it in its place, so
    /// a crash never leaves half of them.
    fn write(&self) {
        let folder = self
            .file
            .parent()
            .expect("the settings file is in a folder");
        std::fs::create_dir_all(folder)
            .unwrap_or_else(|error| panic!("{} can be created: {error}", folder.display()));
        let text = serde_json::to_vec_pretty(&self.settings).expect("the settings are JSON");
        let written = self.file.with_extension("json.new");
        std::fs::write(&written, text)
            .unwrap_or_else(|error| panic!("{} can be written: {error}", written.display()));
        std::fs::rename(&written, &self.file)
            .unwrap_or_else(|error| panic!("{} can be replaced: {error}", self.file.display()));
    }
}

/// The settings file in the folder the system keeps for the settings of apps.
pub fn default_file() -> PathBuf {
    directories::ProjectDirs::from("hk", "kirk", "paralog")
        .expect("the home folder is known")
        .config_dir()
        .join("settings.json")
}

/// Reads the settings in `file` and runs the Git program they name.
pub fn init(file: PathBuf, cx: &mut App) {
    let store = SettingsStore::load(file).expect("the settings can be read");
    vcs::command::set_program(store.settings.git.clone());
    cx.set_global(store);
}

pub fn get(cx: &App) -> &Settings {
    &cx.global::<SettingsStore>().settings
}

/// Changes the settings and writes them at once.
pub fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    cx.update_global(|store: &mut SettingsStore, _| {
        change(&mut store.settings);
        store.pending = None;
        store.write();
    });
}

/// Changes the settings and writes them once they stop changing for [`QUIET_TIME`], for
/// changes that come many times a second, such as moving a window.
pub fn update_soon(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let write = cx.spawn(async move |cx| {
        cx.background_executor().timer(QUIET_TIME).await;
        cx.update(flush);
    });
    cx.update_global(|store: &mut SettingsStore, _| {
        change(&mut store.settings);
        store.pending = Some(write);
    });
}

/// Writes the changes that wait for a quiet moment now.
pub fn flush(cx: &mut App) {
    cx.update_global(|store: &mut SettingsStore, _| {
        if store.pending.take().is_some() {
            store.write();
        }
    });
}

/// How the user left project `root`, or how a project starts out.
pub fn project(cx: &App, root: &Path) -> ProjectState {
    get(cx).project(root).cloned().unwrap_or_default()
}

pub fn update_project(cx: &mut App, root: &Path, change: impl FnOnce(&mut ProjectState)) {
    update(cx, |settings| change(settings.project_mut(root)));
}

pub fn update_project_soon(cx: &mut App, root: &Path, change: impl FnOnce(&mut ProjectState)) {
    let root = root.to_path_buf();
    update_soon(cx, move |settings| change(settings.project_mut(&root)));
}

/// Paints `window` in the palette the settings ask for.
pub fn apply_theme(window: &Window, cx: &mut App) {
    let look = get(cx).look(window.appearance());
    ui::set_look(look, cx);
}

impl Settings {
    /// The look the settings ask for, in a window of `appearance`.
    pub fn look(&self, appearance: gpui::WindowAppearance) -> Look {
        let appearance = Appearance::resolve(self.theme, appearance);
        Look {
            appearance,
            accent: self.accent,
            code_theme: self.code_theme,
            code_font_size: self.code_font_size,
            status_colors: self.file_colors.of(appearance),
        }
    }
}

/// The colors the user chose for file statuses, in the light and the dark palette.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileColors {
    pub light: BTreeMap<FileStatus, StatusColor>,
    pub dark: BTreeMap<FileStatus, StatusColor>,
}

impl FileColors {
    pub fn of(&self, appearance: Appearance) -> StatusColors {
        let mut colors = StatusColors::default();
        for (status, color) in self.chosen(appearance) {
            colors.set(*status, Some(*color));
        }
        colors
    }

    pub fn chosen(&self, appearance: Appearance) -> &BTreeMap<FileStatus, StatusColor> {
        match appearance {
            Appearance::Light => &self.light,
            Appearance::Dark => &self.dark,
        }
    }

    pub fn chosen_mut(&mut self, appearance: Appearance) -> &mut BTreeMap<FileStatus, StatusColor> {
        match appearance {
            Appearance::Light => &mut self.light,
            Appearance::Dark => &mut self.dark,
        }
    }
}

/// The time now, in seconds since 1970.
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_most_recent_projects_first_with_their_state() {
        let mut settings = Settings::default();
        settings.opened(Path::new("/work/a"), 10);
        settings.opened(Path::new("/work/b"), 20);
        settings.project_mut(Path::new("/work/a")).draft = "fix: the thing".into();
        settings.opened(Path::new("/work/a"), 30);
        let paths: Vec<&Path> = settings.projects.iter().map(|p| p.path.as_path()).collect();
        assert_eq!(paths, [Path::new("/work/a"), Path::new("/work/b")]);
        assert_eq!(settings.projects[0].opened, 30);
        assert_eq!(settings.projects[0].state.draft, "fix: the thing");

        settings.project_mut(Path::new("/work/c")).layout.long_edges = true;
        assert_eq!(
            settings.projects[2].path,
            Path::new("/work/c"),
            "listed last"
        );

        settings.forget(Path::new("/work/a"));
        assert!(settings.project(Path::new("/work/a")).is_none());
    }

    #[test]
    fn lists_no_more_than_the_limit() {
        let mut settings = Settings::default();
        for index in 0..RECENT_PROJECTS + 5 {
            settings.opened(&PathBuf::from(format!("/work/{index}")), index as i64);
        }
        assert_eq!(settings.projects.len(), RECENT_PROJECTS);
        assert_eq!(
            settings.projects[0].path,
            PathBuf::from(format!("/work/{}", RECENT_PROJECTS + 4))
        );
    }

    #[test]
    fn writes_what_it_reads_and_fills_in_what_older_files_lack() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("deeper").join("settings.json");
        let mut store = SettingsStore::load(file.clone()).unwrap();
        assert_eq!(store.settings, Settings::default());

        store.settings.theme = ThemeMode::Dark;
        store.settings.language = Some(Locale::En);
        store.settings.opened(Path::new("/work/a"), 7);
        let state = store.settings.project_mut(Path::new("/work/a"));
        state.window = Some(SavedWindow::new(WindowBounds::Maximized(Bounds::new(
            point(px(10.), px(20.)),
            size(px(800.), px(600.)),
        ))));
        state.favorites = Some(vec![Favorite {
            kind: RefKind::Remote,
            name: "origin/main".into(),
        }]);
        state.update = Some(UpdateMethod::Rebase);
        state.layout.sort = SortMode::Date;
        store.write();
        assert!(!file.with_extension("json.new").exists());
        let read = SettingsStore::load(file.clone()).unwrap();
        assert_eq!(read.settings, store.settings);

        std::fs::write(
            &file,
            r#"{"theme":"light","projects":[{"path":"/work/old","opened":3}]}"#,
        )
        .unwrap();
        let old = SettingsStore::load(file.clone()).unwrap();
        assert_eq!(old.settings.theme, ThemeMode::Light);
        assert!(old.settings.reopen_projects);
        assert_eq!(
            old.settings.project(Path::new("/work/old")),
            Some(&ProjectState::default())
        );

        std::fs::write(&file, "{ not json").unwrap();
        let broken = SettingsStore::load(file.clone()).err().unwrap();
        assert!(format!("{broken:#}").contains("holds settings"));
    }

    #[test]
    fn keeps_where_a_window_was_and_how_it_filled_the_screen() {
        let area = Bounds::new(point(px(-1200.), px(40.)), size(px(1000.), px(700.)));
        for bounds in [
            WindowBounds::Windowed(area),
            WindowBounds::Maximized(area),
            WindowBounds::Fullscreen(area),
        ] {
            assert_eq!(SavedWindow::new(bounds).bounds(), bounds);
        }
    }
}
