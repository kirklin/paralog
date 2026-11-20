use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context as _, Result};
use bstr::{BStr, ByteSlice};
use gix::dir::entry::{Kind as DiskKind, Status as DiskStatus};
use gix::dir::walk::EmissionMode;
use gix::status::UntrackedFiles;
use gix::status::index_worktree::Item as WorktreeItem;
use gix::status::plumbing::index_as_worktree_with_renames::Summary;

use crate::Repo;
use crate::changes::{FileMode, Version};

/// How a tracked file differs from `HEAD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StatusKind {
    Added,
    Modified,
    Deleted,
    /// Moved from `old_path`, with or without edits.
    Renamed,
    /// A merge left both sides of the file to choose from.
    Conflicted,
}

/// A tracked file whose working tree version differs from `HEAD`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalChange {
    pub kind: StatusKind,
    pub path: String,
    /// Where a renamed file was in `HEAD`.
    pub old_path: Option<String>,
    /// The file in `HEAD`; new files have none.
    pub head: Option<Version>,
    /// Whether the index holds something other than `HEAD` for the file.
    pub staged: bool,
    /// Whether the working tree holds something other than the index.
    pub unstaged: bool,
}

/// A file whose version in the index differs from `HEAD`, or whose version in the working
/// tree differs from the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageChange {
    pub kind: StatusKind,
    pub path: String,
    /// Where a renamed file was in `HEAD`.
    pub old_path: Option<String>,
    /// The version the change starts from: `HEAD`'s for a staged change, the index's for an
    /// unstaged one; new files have none.
    pub base: Option<Version>,
    /// The index's version of a staged change; deleted files and unstaged changes have none.
    pub staged: Option<Version>,
}

/// What differs between `HEAD`, the index and the working tree of a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Tracked files that differ from `HEAD`, by path.
    pub changes: Vec<LocalChange>,
    /// Files Git does not track, by path.
    pub untracked: Vec<String>,
    /// Ignored files, and ignored folders as `folder/`, when asked for.
    pub ignored: Vec<String>,
    /// Files whose index version differs from `HEAD`, by path, leaving out conflicts.
    pub staged: Vec<StageChange>,
    /// Files whose working tree version differs from the index, by path, leaving out
    /// conflicts.
    pub unstaged: Vec<StageChange>,
}

/// What the index holds compared with `HEAD`.
enum Staged {
    Added(Option<Version>),
    Deleted(Version),
    Modified {
        head: Version,
        index: Option<Version>,
    },
    Renamed {
        from: String,
        head: Version,
        index: Option<Version>,
    },
}

/// What the working tree holds compared with the index.
enum Unstaged {
    Modified(Option<Version>),
    Removed(Option<Version>),
    Conflict,
    IntentToAdd,
}

fn index_version(id: &gix::oid, mode: gix::index::entry::Mode) -> Option<Version> {
    let kind = mode.to_tree_entry_mode()?.kind();
    Some(Version {
        id: id.to_owned(),
        mode: FileMode::from_kind(kind)?,
    })
}

fn text(path: &BStr) -> String {
    path.to_str_lossy().into_owned()
}

/// Compares `HEAD`, the index and the working tree of `repo`, listing each untracked file
/// and, when `with_ignored` holds, the ignored ones. Stops early once `cancel` is set.
pub fn read(repo: &Repo, with_ignored: bool, cancel: Arc<AtomicBool>) -> Result<Status> {
    let gix = repo.gix();
    let mut platform = gix
        .status(gix::progress::Discard)
        .context("the status of the working tree can be read")?
        .untracked_files(UntrackedFiles::Files)
        .should_interrupt_owned(cancel);
    if with_ignored {
        platform = platform
            .dirwalk_options(|options| options.emit_ignored(Some(EmissionMode::CollapseDirectory)));
    }
    let mut staged: BTreeMap<String, Staged> = BTreeMap::new();
    let mut unstaged: BTreeMap<String, Unstaged> = BTreeMap::new();
    let mut status = Status::default();
    let items = platform
        .into_iter(None)
        .context("the status of the working tree can be read")?;
    for item in items {
        let item = item.context("the status of the working tree can be read")?;
        match item {
            gix::status::Item::TreeIndex(change) => {
                use gix::diff::index::ChangeRef;
                match change {
                    ChangeRef::Addition {
                        location,
                        entry_mode,
                        id,
                        ..
                    } => {
                        let index = index_version(&id, entry_mode);
                        staged.insert(text(&location), Staged::Added(index));
                    }
                    ChangeRef::Deletion {
                        location,
                        entry_mode,
                        id,
                        ..
                    } => {
                        if let Some(head) = index_version(&id, entry_mode) {
                            staged.insert(text(&location), Staged::Deleted(head));
                        }
                    }
                    ChangeRef::Modification {
                        location,
                        previous_entry_mode,
                        previous_id,
                        entry_mode,
                        id,
                        ..
                    } => {
                        if let Some(head) = index_version(&previous_id, previous_entry_mode) {
                            let index = index_version(&id, entry_mode);
                            staged.insert(text(&location), Staged::Modified { head, index });
                        }
                    }
                    ChangeRef::Rewrite {
                        source_location,
                        source_entry_mode,
                        source_id,
                        location,
                        entry_mode,
                        id,
                        copy,
                        ..
                    } => {
                        let head = index_version(&source_id, source_entry_mode);
                        let index = index_version(&id, entry_mode);
                        let entry = match (copy, head) {
                            (false, Some(head)) => Staged::Renamed {
                                from: text(&source_location),
                                head,
                                index,
                            },
                            _ => Staged::Added(index),
                        };
                        staged.insert(text(&location), entry);
                    }
                }
            }
            gix::status::Item::IndexWorktree(item) => {
                let summary = item.summary();
                match item {
                    WorktreeItem::Modification {
                        entry, rela_path, ..
                    } => {
                        let index = index_version(&entry.id, entry.mode);
                        let entry = match summary {
                            Some(Summary::Conflict) => Unstaged::Conflict,
                            Some(Summary::Removed) => Unstaged::Removed(index),
                            Some(Summary::Modified | Summary::TypeChange) => {
                                Unstaged::Modified(index)
                            }
                            Some(Summary::IntentToAdd) => Unstaged::IntentToAdd,
                            _ => continue,
                        };
                        unstaged.insert(text(rela_path.as_ref()), entry);
                    }
                    WorktreeItem::DirectoryContents { entry, .. } => {
                        if entry.disk_kind == Some(DiskKind::Repository) {
                            continue;
                        }
                        let path = text(entry.rela_path.as_ref());
                        match entry.status {
                            DiskStatus::Untracked => status.untracked.push(path),
                            DiskStatus::Ignored(_) => {
                                if entry.disk_kind == Some(DiskKind::Directory) {
                                    status.ignored.push(format!("{path}/"));
                                } else {
                                    status.ignored.push(path);
                                }
                            }
                            DiskStatus::Pruned | DiskStatus::Tracked => {}
                        }
                    }
                    WorktreeItem::Rewrite { .. } => {
                        unreachable!(
                            "renames between the index and the working tree are not tracked"
                        )
                    }
                }
            }
        }
    }

    let mut paths: Vec<&String> = staged.keys().chain(unstaged.keys()).collect();
    paths.sort_unstable();
    paths.dedup();
    let head_tree = match gix.head_tree() {
        Ok(tree) => Some(tree),
        Err(_) if gix.head()?.is_unborn() => None,
        Err(error) => return Err(error).context("the tree of HEAD can be read"),
    };
    for path in paths {
        let index = staged.get(path);
        let worktree = unstaged.get(path);
        let change = |kind, old_path, head| LocalChange {
            kind,
            path: path.clone(),
            old_path,
            head,
            staged: index.is_some(),
            unstaged: worktree.is_some(),
        };
        let change = match (index, worktree) {
            (_, Some(Unstaged::Conflict)) => {
                let head = match &head_tree {
                    Some(tree) => tree
                        .lookup_entry_by_path(path)
                        .with_context(|| format!("{path} can be looked up in HEAD"))?
                        .and_then(|entry| {
                            Some(Version {
                                id: entry.object_id(),
                                mode: FileMode::from_kind(entry.mode().kind())?,
                            })
                        }),
                    None => None,
                };
                change(StatusKind::Conflicted, None, head)
            }
            (Some(Staged::Added(_)), Some(Unstaged::Removed(_))) => continue,
            (Some(Staged::Added(_)), _) | (None, Some(Unstaged::IntentToAdd)) => {
                change(StatusKind::Added, None, None)
            }
            (Some(Staged::Deleted(head)), _) => change(StatusKind::Deleted, None, Some(*head)),
            (Some(Staged::Modified { head, .. }), Some(Unstaged::Removed(_))) => {
                change(StatusKind::Deleted, None, Some(*head))
            }
            (Some(Staged::Modified { head, .. }), _) => {
                change(StatusKind::Modified, None, Some(*head))
            }
            (Some(Staged::Renamed { from, head, .. }), Some(Unstaged::Removed(_))) => LocalChange {
                kind: StatusKind::Deleted,
                path: from.clone(),
                old_path: None,
                head: Some(*head),
                staged: true,
                unstaged: true,
            },
            (Some(Staged::Renamed { from, head, .. }), _) => {
                change(StatusKind::Renamed, Some(from.clone()), Some(*head))
            }
            (None, Some(Unstaged::Modified(head))) => change(StatusKind::Modified, None, *head),
            (None, Some(Unstaged::Removed(head))) => change(StatusKind::Deleted, None, *head),
            (None, None) => unreachable!("every path comes from one of the two lists"),
        };
        status.changes.push(change);
    }
    for (path, entry) in &staged {
        if matches!(unstaged.get(path), Some(Unstaged::Conflict)) {
            continue;
        }
        let (kind, old_path, base, index) = match entry {
            Staged::Added(index) => (StatusKind::Added, None, None, *index),
            Staged::Deleted(head) => (StatusKind::Deleted, None, Some(*head), None),
            Staged::Modified { head, index } => (StatusKind::Modified, None, Some(*head), *index),
            Staged::Renamed { from, head, index } => {
                (StatusKind::Renamed, Some(from.clone()), Some(*head), *index)
            }
        };
        status.staged.push(StageChange {
            kind,
            path: path.clone(),
            old_path,
            base,
            staged: index,
        });
    }
    for (path, entry) in &unstaged {
        let (kind, base) = match entry {
            Unstaged::Modified(index) => (StatusKind::Modified, *index),
            Unstaged::Removed(index) => (StatusKind::Deleted, *index),
            Unstaged::IntentToAdd => (StatusKind::Added, None),
            Unstaged::Conflict => continue,
        };
        status.unstaged.push(StageChange {
            kind,
            path: path.clone(),
            old_path: None,
            base,
            staged: None,
        });
    }
    status.changes.sort_by(|a, b| a.path.cmp(&b.path));
    status.untracked.sort_unstable();
    status.ignored.sort_unstable();
    Ok(status)
}

/// Whether a change on disk to any of `paths`, relative to the working tree, can change the
/// status: a tracked file always can, anything else unless the ignore rules cover it or one
/// of its folders.
pub fn any_relevant(repo: &Repo, paths: &[String]) -> Result<bool> {
    use gix::index::entry::Mode;

    let gix = repo.gix();
    let index = gix.index_or_empty().context("the index can be read")?;
    let mut excludes = gix
        .excludes(
            &index,
            None,
            gix::worktree::stack::state::ignore::Source::default(),
        )
        .context("the ignore rules can be read")?;
    'paths: for path in paths {
        if index.entry_by_path(path.as_bytes().as_bstr()).is_some() {
            return Ok(true);
        }
        for (end, _) in path.match_indices('/') {
            let folder = &path[..end];
            if excludes
                .at_path(folder, Some(Mode::DIR))
                .with_context(|| format!("the ignore rules for {folder} can be read"))?
                .is_excluded()
            {
                continue 'paths;
            }
        }
        let mode = if repo.root().join(path).is_dir() {
            Mode::DIR
        } else {
            Mode::FILE
        };
        if !excludes
            .at_path(path, Some(mode))
            .with_context(|| format!("the ignore rules for {path} can be read"))?
            .is_excluded()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the index holds files that are still in conflict.
pub fn has_conflicts(repo: &Repo) -> Result<bool> {
    let gix = repo.gix();
    let index = gix.index_or_empty().context("the index can be read")?;
    Ok(index
        .entries()
        .iter()
        .any(|entry| entry.stage() != gix::index::entry::Stage::Unconflicted))
}
