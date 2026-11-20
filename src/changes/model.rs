use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AppContext as _, Context, EventEmitter, Task};
use rustc_hash::{FxHashMap, FxHashSet};
use vcs::partial::HunkKey;
use vcs::refs::Operation;
use vcs::status::{LocalChange, Status};

use super::lists::Changelists;
use crate::project::RepoState;

/// A file in one of the project's repositories.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileKey {
    pub repo: usize,
    pub path: String,
}

impl FileKey {
    pub fn new(repo: usize, path: impl Into<String>) -> Self {
        Self {
            repo,
            path: path.into(),
        }
    }
}

/// How much of a changed file goes into the next commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inclusion {
    Excluded,
    Whole,
    /// Some of its blocks of changes are left out.
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalChangesEvent {
    /// The working trees were read again.
    StatusChanged,
    /// What goes into the next commit changed.
    InclusionChanged,
    /// The changelists, or which list a file is in, changed.
    ChangelistsChanged,
}

/// The changes in the working trees of the project and which of them the next commit takes.
/// Tracked changes go in unless left out; untracked files stay out unless put in.
pub struct LocalChanges {
    statuses: Vec<Arc<Status>>,
    /// Repositories in the middle of a merge, whose commit must take every change.
    merging: Vec<bool>,
    loaded: bool,
    error: Option<String>,
    show_ignored: bool,
    excluded: FxHashSet<FileKey>,
    added: FxHashSet<FileKey>,
    left_out: FxHashMap<FileKey, Vec<HunkKey>>,
    lists: Changelists,
    /// The tracked changes as last read, to tell which are new.
    seen: FxHashSet<FileKey>,
    cancel: Arc<AtomicBool>,
    refreshing: bool,
    _refresh: Option<Task<()>>,
}

impl EventEmitter<LocalChangesEvent> for LocalChanges {}

impl Default for LocalChanges {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalChanges {
    pub fn new() -> Self {
        Self {
            statuses: Vec::new(),
            merging: Vec::new(),
            loaded: false,
            error: None,
            show_ignored: false,
            excluded: FxHashSet::default(),
            added: FxHashSet::default(),
            left_out: FxHashMap::default(),
            lists: Changelists::new(crate::i18n::t().changes_group),
            seen: FxHashSet::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            refreshing: false,
            _refresh: None,
        }
    }

    /// Whether the working trees were read at least once.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_refreshing(&self) -> bool {
        self.refreshing
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn statuses(&self) -> &[Arc<Status>] {
        &self.statuses
    }

    pub fn shows_ignored(&self) -> bool {
        self.show_ignored
    }

    pub fn is_merging(&self, repo: usize) -> bool {
        self.merging.get(repo).copied().unwrap_or(false)
    }

    /// The tracked change of `key`, if the file has one.
    pub fn change(&self, key: &FileKey) -> Option<&LocalChange> {
        let status = self.statuses.get(key.repo)?;
        let position = status
            .changes
            .binary_search_by(|change| change.path.as_str().cmp(&key.path))
            .ok()?;
        Some(&status.changes[position])
    }

    pub fn is_untracked(&self, key: &FileKey) -> bool {
        self.statuses
            .get(key.repo)
            .is_some_and(|status| status.untracked.binary_search(&key.path).is_ok())
    }

    /// Reads the working trees of `repos` again, reading ignored files too when asked to.
    pub fn refresh(&mut self, repos: Vec<RepoState>, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        self.refreshing = true;
        let show_ignored = self.show_ignored;
        let merging: Vec<bool> = repos
            .iter()
            .map(|state| state.refs.operation == Some(Operation::Merge))
            .collect();
        let read = cx.background_spawn({
            let cancel = cancel.clone();
            async move {
                let mut statuses = Vec::with_capacity(repos.len());
                for state in &repos {
                    statuses.push(Arc::new(vcs::status::read(
                        &state.repo,
                        show_ignored,
                        cancel.clone(),
                    )?));
                }
                anyhow::Ok(statuses)
            }
        });
        self._refresh = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            this.update(cx, |this, cx| {
                this.refreshing = false;
                this.loaded = true;
                match result {
                    Ok(statuses) => {
                        this.error = None;
                        this.statuses = statuses;
                        this.merging = merging;
                        this.prune();
                        this.sort_into_lists(cx);
                    }
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                cx.emit(LocalChangesEvent::StatusChanged);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn set_show_ignored(&mut self, show: bool, repos: Vec<RepoState>, cx: &mut Context<Self>) {
        if self.show_ignored != show {
            self.show_ignored = show;
            self.refresh(repos, cx);
        }
    }

    /// Forgets choices about files that no longer have changes.
    fn prune(&mut self) {
        let statuses = &self.statuses;
        let tracked = |key: &FileKey| {
            statuses.get(key.repo).is_some_and(|status| {
                status
                    .changes
                    .binary_search_by(|change| change.path.as_str().cmp(&key.path))
                    .is_ok()
            })
        };
        self.excluded.retain(|key| tracked(key));
        self.left_out.retain(|key, _| tracked(key));
        self.added.retain(|key| {
            statuses
                .get(key.repo)
                .is_some_and(|status| status.untracked.binary_search(&key.path).is_ok())
        });
    }

    /// How much of tracked file `key` the next commit takes.
    pub fn inclusion(&self, key: &FileKey) -> Inclusion {
        if self.is_merging(key.repo) {
            return Inclusion::Whole;
        }
        if self.excluded.contains(key) {
            Inclusion::Excluded
        } else if self.left_out.contains_key(key) {
            Inclusion::Partial
        } else {
            Inclusion::Whole
        }
    }

    /// Whether untracked file `key` goes into the next commit.
    pub fn is_added(&self, key: &FileKey) -> bool {
        self.added.contains(key)
    }

    /// The blocks of tracked file `key` the next commit leaves out.
    pub fn left_out_hunks(&self, key: &FileKey) -> &[HunkKey] {
        self.left_out.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Puts files into the next commit or takes them out, whole.
    pub fn set_included<'a>(
        &mut self,
        keys: impl IntoIterator<Item = &'a FileKey>,
        included: bool,
        cx: &mut Context<Self>,
    ) {
        for key in keys {
            if self.is_merging(key.repo) {
                continue;
            }
            if self.is_untracked(key) {
                if included {
                    self.added.insert(key.clone());
                } else {
                    self.added.remove(key);
                }
            } else {
                self.left_out.remove(key);
                if included {
                    self.excluded.remove(key);
                } else {
                    self.excluded.insert(key.clone());
                }
            }
        }
        cx.emit(LocalChangesEvent::InclusionChanged);
        cx.notify();
    }

    /// Puts block `hunk` of tracked file `key` into the next commit or takes it out; `hunks`
    /// are all the blocks the file has now.
    pub fn set_hunk_included(
        &mut self,
        key: &FileKey,
        hunk: HunkKey,
        included: bool,
        hunks: &[HunkKey],
        cx: &mut Context<Self>,
    ) {
        if self.is_merging(key.repo) {
            return;
        }
        let mut left_out: Vec<HunkKey> = match self.inclusion(key) {
            Inclusion::Excluded => hunks.to_vec(),
            Inclusion::Whole => Vec::new(),
            Inclusion::Partial => self
                .left_out_hunks(key)
                .iter()
                .filter(|candidate| hunks.contains(candidate))
                .copied()
                .collect(),
        };
        left_out.retain(|candidate| *candidate != hunk);
        if !included {
            left_out.push(hunk);
        }
        self.excluded.remove(key);
        self.left_out.remove(key);
        if !hunks.is_empty() && hunks.iter().all(|candidate| left_out.contains(candidate)) {
            self.excluded.insert(key.clone());
        } else if !left_out.is_empty() {
            left_out.sort_unstable();
            self.left_out.insert(key.clone(), left_out);
        }
        cx.emit(LocalChangesEvent::InclusionChanged);
        cx.notify();
    }

    pub fn changelists(&self) -> &Changelists {
        &self.lists
    }

    /// The tracked changes as last read.
    fn tracked(&self) -> FxHashSet<FileKey> {
        self.statuses
            .iter()
            .enumerate()
            .flat_map(|(repo, status)| {
                status
                    .changes
                    .iter()
                    .map(move |change| FileKey::new(repo, change.path.clone()))
            })
            .collect()
    }

    /// Puts new changes into the active list and forgets the files without changes; a new
    /// change a kept list holds, other than the active one, stays out of the next commit.
    fn sort_into_lists(&mut self, cx: &mut Context<Self>) {
        let tracked = self.tracked();
        let active = self.lists.active();
        for key in tracked.difference(&self.seen) {
            if self.lists.list_of(key) != active {
                self.excluded.insert(key.clone());
            }
        }
        if self.lists.sync(&tracked) {
            cx.emit(LocalChangesEvent::ChangelistsChanged);
        }
        self.seen = tracked;
    }

    /// Takes the changelists as they were kept; the files they hold outside the active list
    /// stay out of the next commit. Before the working trees are read, the lists wait for
    /// them as they are.
    pub fn restore_changelists(&mut self, lists: Changelists, cx: &mut Context<Self>) {
        self.lists = lists;
        if self.loaded {
            let active = self.lists.active();
            let elsewhere: Vec<FileKey> = self
                .seen
                .iter()
                .filter(|key| self.lists.list_of(key) != active)
                .cloned()
                .collect();
            self.excluded.extend(elsewhere);
            let seen = self.seen.clone();
            self.lists.sync(&seen);
        }
        cx.emit(LocalChangesEvent::ChangelistsChanged);
        cx.emit(LocalChangesEvent::InclusionChanged);
        cx.notify();
    }

    /// Adds a changelist named `name`, making it the active one when `active`; gives its id.
    pub fn create_changelist(&mut self, name: &str, active: bool, cx: &mut Context<Self>) -> u32 {
        let id = self.lists.create(name);
        if active {
            self.set_active_changelist(id, cx);
        }
        cx.emit(LocalChangesEvent::ChangelistsChanged);
        cx.notify();
        id
    }

    pub fn rename_changelist(&mut self, id: u32, name: &str, cx: &mut Context<Self>) {
        self.lists.rename(id, name);
        cx.emit(LocalChangesEvent::ChangelistsChanged);
        cx.notify();
    }

    /// Deletes changelist `id`; its files join the active list and the next commit.
    pub fn remove_changelist(&mut self, id: u32, cx: &mut Context<Self>) {
        let moved = self.lists.remove(id);
        cx.emit(LocalChangesEvent::ChangelistsChanged);
        self.set_included(&moved, true, cx);
    }

    /// Makes changelist `id` the one new changes join and the next commit takes, in place of
    /// the files of the other lists.
    pub fn set_active_changelist(&mut self, id: u32, cx: &mut Context<Self>) {
        self.lists.set_active(id);
        let (inside, outside): (Vec<FileKey>, Vec<FileKey>) = self
            .seen
            .iter()
            .cloned()
            .partition(|key| self.lists.list_of(key) == id);
        cx.emit(LocalChangesEvent::ChangelistsChanged);
        self.set_included(&outside, false, cx);
        self.set_included(&inside, true, cx);
    }

    /// Moves files `keys` into changelist `id`; they go into the next commit when it is the
    /// active list and stay out of it otherwise.
    pub fn move_to_changelist(&mut self, keys: &[FileKey], id: u32, cx: &mut Context<Self>) {
        self.lists.assign(keys, id);
        cx.emit(LocalChangesEvent::ChangelistsChanged);
        let active = self.lists.active();
        self.set_included(keys, id == active, cx);
    }

    /// Every file the next commit takes something of, tracked ones first.
    pub fn included(&self) -> Vec<FileKey> {
        let mut keys = Vec::new();
        for (repo, status) in self.statuses.iter().enumerate() {
            for change in &status.changes {
                let key = FileKey::new(repo, change.path.clone());
                if self.inclusion(&key) != Inclusion::Excluded {
                    keys.push(key);
                }
            }
        }
        let mut added: Vec<FileKey> = self.added.iter().cloned().collect();
        added.sort();
        keys.extend(added);
        keys
    }
}
