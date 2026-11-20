use anyhow::{Context as _, Result};
use bstr::ByteSlice;
use gix::ObjectId;
use gix::objs::Find as _;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::Repo;

const CHUNK: usize = 4096;

/// For each commit of `commits`, whether its full message satisfies `matches`. Commits are
/// read on all cores.
pub fn messages_matching(
    repo: &Repo,
    commits: &[ObjectId],
    matches: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Vec<bool>> {
    let chunks: Vec<Vec<bool>> = commits
        .par_chunks(CHUNK)
        .map(|chunk| -> Result<Vec<bool>> {
            let gix = repo.gix();
            let hash_kind = gix.object_hash();
            let mut buffer = Vec::new();
            chunk
                .iter()
                .map(|id| {
                    let data = gix
                        .objects
                        .try_find(id, &mut buffer)
                        .with_context(|| format!("commit {id} can be read"))?
                        .with_context(|| format!("commit {id} exists"))?;
                    let commit = gix::objs::CommitRef::from_bytes(data.data, hash_kind)
                        .with_context(|| format!("commit {id} can be parsed"))?;
                    Ok(matches(&commit.message.to_str_lossy()))
                })
                .collect()
        })
        .collect::<Result<_>>()?;
    Ok(chunks.into_iter().flatten().collect())
}

/// For each commit of `commits`, whether it changed anything at or below one of `paths`
/// (paths from the root of the working tree, folders without a trailing slash) compared with
/// its first parent. A commit without parents touches the paths it contains.
pub fn commits_touching(repo: &Repo, commits: &[ObjectId], paths: &[String]) -> Result<Vec<bool>> {
    let paths: Vec<Vec<String>> = paths
        .iter()
        .map(|path| path_parts(path))
        .filter(|parts| !parts.is_empty())
        .collect();
    if paths.is_empty() {
        return Ok(vec![true; commits.len()]);
    }
    let chunks: Vec<Vec<bool>> = commits
        .par_chunks(CHUNK)
        .map(|chunk| -> Result<Vec<bool>> {
            let gix = repo.gix();
            let mut walker = PathWalker::new(&gix);
            chunk
                .iter()
                .map(|id| {
                    let commit = gix
                        .find_commit(*id)
                        .with_context(|| format!("commit {id} can be read"))?;
                    let tree = commit
                        .tree_id()
                        .with_context(|| format!("the tree of {id} can be read"))?
                        .detach();
                    let parent_tree = match commit.parent_ids().next() {
                        Some(parent) => Some(
                            gix.find_commit(parent)
                                .with_context(|| format!("commit {parent} can be read"))?
                                .tree_id()
                                .with_context(|| format!("the tree of {parent} can be read"))?
                                .detach(),
                        ),
                        None => None,
                    };
                    for path in &paths {
                        let now = walker.entry(tree, path)?;
                        let before = match parent_tree {
                            Some(parent_tree) => walker.entry(parent_tree, path)?,
                            None => None,
                        };
                        if now != before {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                })
                .collect()
        })
        .collect::<Result<_>>()?;
    Ok(chunks.into_iter().flatten().collect())
}

/// Looks up entries below trees, remembering every lookup: consecutive commits share most of
/// their trees, so most lookups are answered from memory.
pub(crate) struct PathWalker<'a> {
    repo: &'a gix::Repository,
    children: FxHashMap<(ObjectId, String), Option<ObjectId>>,
}

/// The parts of a path from the root of the working tree.
pub(crate) fn path_parts(path: &str) -> Vec<String> {
    path.trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

impl<'a> PathWalker<'a> {
    pub(crate) fn new(repo: &'a gix::Repository) -> Self {
        Self {
            repo,
            children: FxHashMap::default(),
        }
    }

    /// What sits at `path` below `tree`: a blob, a tree or a submodule's commit.
    pub(crate) fn entry(&mut self, tree: ObjectId, path: &[String]) -> Result<Option<ObjectId>> {
        let mut current = tree;
        for part in path {
            let key = (current, part.clone());
            let child = match self.children.get(&key) {
                Some(child) => *child,
                None => {
                    let object = self
                        .repo
                        .find_object(current)
                        .with_context(|| format!("object {current} can be read"))?;
                    let child = match object.kind {
                        gix::object::Kind::Tree => object
                            .into_tree()
                            .find_entry(part.as_str())
                            .map(|entry| entry.object_id()),
                        _ => None,
                    };
                    self.children.insert(key, child);
                    child
                }
            };
            match child {
                Some(child) => current = child,
                None => return Ok(None),
            }
        }
        Ok(Some(current))
    }
}
