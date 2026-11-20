use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;
use gix::object::tree::EntryKind;
use gix::object::tree::diff::ChangeDetached;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileMode {
    Regular,
    Executable,
    Symlink,
    Submodule,
}

impl FileMode {
    pub(crate) fn from_kind(kind: EntryKind) -> Option<Self> {
        match kind {
            EntryKind::Blob => Some(FileMode::Regular),
            EntryKind::BlobExecutable => Some(FileMode::Executable),
            EntryKind::Link => Some(FileMode::Symlink),
            EntryKind::Commit => Some(FileMode::Submodule),
            EntryKind::Tree => None,
        }
    }
}

/// One side of a changed file: the blob and how it is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub id: ObjectId,
    pub mode: FileMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub kind: ChangeKind,
    /// The path after the change; for a deletion, the path that was removed.
    pub path: String,
    /// Where a renamed or copied file came from.
    pub old_path: Option<String>,
    pub old: Option<Version>,
    pub new: Option<Version>,
}

/// The files that differ between the trees of commits `old` and `new`, with renames found
/// the way the repository's configuration asks. Without `old`, every file of `new` is added.
pub fn between_commits(
    repo: &gix::Repository,
    old: Option<ObjectId>,
    new: ObjectId,
) -> Result<Vec<FileChange>> {
    let new_tree = repo
        .find_commit(new)
        .with_context(|| format!("commit {new} can be read"))?
        .tree()
        .with_context(|| format!("the tree of {new} can be read"))?;
    let old_tree = match old {
        Some(old) => Some(
            repo.find_commit(old)
                .with_context(|| format!("commit {old} can be read"))?
                .tree()
                .with_context(|| format!("the tree of {old} can be read"))?,
        ),
        None => None,
    };
    let changes = repo
        .diff_tree_to_tree(old_tree.as_ref(), &new_tree, None)
        .context("the trees can be compared")?;
    let mut files: Vec<FileChange> = changes.into_iter().filter_map(convert).collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// The files commit `id` changed compared with its parent number `parent` (0 for the first).
pub fn of_commit(repo: &gix::Repository, id: ObjectId, parent: usize) -> Result<Vec<FileChange>> {
    let commit = repo
        .find_commit(id)
        .with_context(|| format!("commit {id} can be read"))?;
    let parent_id = commit
        .parent_ids()
        .nth(parent)
        .map(|parent| parent.detach());
    between_commits(repo, parent_id, id)
}

fn convert(change: ChangeDetached) -> Option<FileChange> {
    let path = |location: &gix::bstr::BString| location.to_str_lossy().into_owned();
    match change {
        ChangeDetached::Addition {
            location,
            entry_mode,
            id,
            ..
        } => Some(FileChange {
            kind: ChangeKind::Added,
            path: path(&location),
            old_path: None,
            old: None,
            new: Some(Version {
                id,
                mode: FileMode::from_kind(entry_mode.kind())?,
            }),
        }),
        ChangeDetached::Deletion {
            location,
            entry_mode,
            id,
            ..
        } => Some(FileChange {
            kind: ChangeKind::Deleted,
            path: path(&location),
            old_path: None,
            old: Some(Version {
                id,
                mode: FileMode::from_kind(entry_mode.kind())?,
            }),
            new: None,
        }),
        ChangeDetached::Modification {
            location,
            previous_entry_mode,
            previous_id,
            entry_mode,
            id,
        } => Some(FileChange {
            kind: ChangeKind::Modified,
            path: path(&location),
            old_path: None,
            old: Some(Version {
                id: previous_id,
                mode: FileMode::from_kind(previous_entry_mode.kind())?,
            }),
            new: Some(Version {
                id,
                mode: FileMode::from_kind(entry_mode.kind())?,
            }),
        }),
        ChangeDetached::Rewrite {
            source_location,
            source_entry_mode,
            source_id,
            entry_mode,
            id,
            location,
            copy,
            ..
        } => Some(FileChange {
            kind: if copy {
                ChangeKind::Copied
            } else {
                ChangeKind::Renamed
            },
            path: path(&location),
            old_path: Some(path(&source_location)),
            old: Some(Version {
                id: source_id,
                mode: FileMode::from_kind(source_entry_mode.kind())?,
            }),
            new: Some(Version {
                id,
                mode: FileMode::from_kind(entry_mode.kind())?,
            }),
        }),
    }
}
