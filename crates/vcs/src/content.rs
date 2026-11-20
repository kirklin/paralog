use std::path::Path;

use anyhow::{Context as _, Result};
use gix::ObjectId;

/// The bytes of blob `id`.
pub fn blob(repo: &gix::Repository, id: ObjectId) -> Result<Vec<u8>> {
    let mut blob = repo
        .find_blob(id)
        .with_context(|| format!("blob {id} can be read"))?;
    Ok(std::mem::take(&mut blob.data))
}

/// The blob of `path` in the tree of `HEAD`, or `None` when `HEAD` has no such file or no
/// commit yet.
pub fn head_blob(repo: &gix::Repository, path: &str) -> Result<Option<ObjectId>> {
    let head = repo.head().context("HEAD can be read")?;
    match head.id() {
        Some(id) => blob_in_commit(repo, id.detach(), path),
        None => Ok(None),
    }
}

/// The blob of `path` in the index, or `None` when the index has no such file or holds it in
/// conflict.
pub fn index_blob(repo: &gix::Repository, path: &str) -> Result<Option<ObjectId>> {
    Ok(index_version(repo, path)?.map(|version| version.id))
}

/// `path` as the index holds it, or `None` when the index has no such file or holds it in
/// conflict.
pub fn index_version(
    repo: &gix::Repository,
    path: &str,
) -> Result<Option<crate::changes::Version>> {
    use bstr::ByteSlice as _;

    let index = repo.index_or_empty().context("the index can be read")?;
    Ok(index
        .entry_by_path_and_stage(
            path.as_bytes().as_bstr(),
            gix::index::entry::Stage::Unconflicted,
        )
        .and_then(|entry| {
            let kind = entry.mode.to_tree_entry_mode()?.kind();
            Some(crate::changes::Version {
                id: entry.id,
                mode: crate::changes::FileMode::from_kind(kind)?,
            })
        }))
}

/// The blob of `path` in the tree of `commit`, or `None` when the commit has no such file.
pub fn blob_in_commit(
    repo: &gix::Repository,
    commit: ObjectId,
    path: &str,
) -> Result<Option<ObjectId>> {
    let tree = repo
        .find_commit(commit)
        .with_context(|| format!("commit {commit} can be read"))?
        .tree()
        .with_context(|| format!("the tree of {commit} can be read"))?;
    let entry = tree
        .lookup_entry_by_path(path)
        .with_context(|| format!("{path} can be looked up in {commit}"))?;
    Ok(entry
        .filter(|entry| entry.mode().is_blob() || entry.mode().is_link())
        .map(|entry| entry.object_id()))
}

/// `stored`, a file as Git stores it, the way Git writes it to the working tree at `path`:
/// with the repository's filters, such as line ending conversion, applied.
pub fn worktree_form(repo: &gix::Repository, path: &str, stored: &[u8]) -> Result<Vec<u8>> {
    let (mut pipeline, _) = repo
        .filter_pipeline(None)
        .context("the filters of the repository can be read")?;
    let mut converted = pipeline
        .convert_to_worktree(
            stored,
            gix::bstr::BStr::new(path.as_bytes()),
            Default::default(),
        )
        .with_context(|| format!("{path} can be converted for the working tree"))?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut converted, &mut bytes)
        .with_context(|| format!("{path} can be converted for the working tree"))?;
    Ok(bytes)
}

/// The bytes of `path` in the working tree at `root`, or `None` when the file is gone.
pub fn worktree_file(root: &Path, path: &str) -> Result<Option<Vec<u8>>> {
    let full = root.join(path);
    match std::fs::symlink_metadata(&full) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let target = std::fs::read_link(&full)
                .with_context(|| format!("{} can be read", full.display()))?;
            Ok(Some(target.to_string_lossy().into_owned().into_bytes()))
        }
        Ok(metadata) if metadata.is_dir() => Ok(None),
        Ok(_) => {
            Ok(Some(std::fs::read(&full).with_context(|| {
                format!("{} can be read", full.display())
            })?))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("{} can be read", full.display())),
    }
}
