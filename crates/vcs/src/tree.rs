use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;
use gix::traverse::tree::Recorder;

/// A file or folder in a commit's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreePath {
    pub path: String,
    pub folder: bool,
}

/// Every file and folder in the tree of `commit`, folders before their contents.
pub fn paths(repo: &gix::Repository, commit: ObjectId) -> Result<Vec<TreePath>> {
    let tree = repo
        .find_commit(commit)
        .with_context(|| format!("commit {commit} can be read"))?
        .tree()
        .with_context(|| format!("the tree of {commit} can be read"))?;
    let mut recorder = Recorder::default();
    tree.traverse()
        .breadthfirst(&mut recorder)
        .with_context(|| format!("the tree of {commit} can be walked"))?;
    let mut paths: Vec<TreePath> = recorder
        .records
        .into_iter()
        .map(|entry| TreePath {
            path: entry.filepath.to_str_lossy().into_owned(),
            folder: entry.mode.is_tree(),
        })
        .collect();
    paths.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(paths)
}
