use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result};
use gix::ObjectId;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::Repo;
use crate::changes::{self, ChangeKind};
use crate::graph::{self, SortMode};
use crate::history::CommitStore;
use crate::search::{PathWalker, path_parts};

const CHUNK: usize = 2048;

/// A commit that changed a file, with the file before and after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub commit: ObjectId,
    /// The commit's first parent.
    pub parent: Option<ObjectId>,
    /// The file's path in this commit; for a deletion, the path it was deleted from.
    pub path: String,
    pub kind: ChangeKind,
    /// Where the file was before this commit renamed it.
    pub old_path: Option<String>,
    /// The file in the commit's first parent.
    pub old: Option<ObjectId>,
    /// The file in the commit.
    pub new: Option<ObjectId>,
}

/// A commit and its parents.
type Node = (ObjectId, SmallVec<[ObjectId; 2]>);

/// What a commit has at the path followed, and what each of its parents has there.
struct Sighting {
    here: Option<ObjectId>,
    parents: SmallVec<[Option<ObjectId>; 2]>,
}

impl Sighting {
    /// How the commit changed the file, when it did: a commit with parents changes it when
    /// the file differs from every parent, so a merge that took one side's file unchanged
    /// does not count, as in Git's own history.
    fn change(&self) -> Option<ChangeKind> {
        let changed = if self.parents.is_empty() {
            self.here.is_some()
        } else {
            self.parents.iter().all(|parent| *parent != self.here)
        };
        if !changed {
            return None;
        }
        Some(match (self.parents.first().copied().flatten(), self.here) {
            (None, Some(_)) => ChangeKind::Added,
            (Some(_), None) => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        })
    }
}

/// The commits that changed the file at `path` in the history of `start`, newest first with
/// children before parents, following the file back across renames as `git log --follow`
/// does. The history is simplified the way Git simplifies it by default: through a merge
/// whose file is the same as one of its parents', only that parent's history is followed,
/// since the others' changes to the file did not last. Gives `None` when `cancel` was raised.
pub fn file_history(
    repo: &Repo,
    store: &CommitStore,
    start: ObjectId,
    path: &str,
    cancel: &AtomicBool,
) -> Result<Option<Vec<Revision>>> {
    let (dag, nodes) = store.dag(&[start]);
    let commits: Vec<Node> = graph::sort(&dag, SortMode::Standard)
        .into_iter()
        .map(|node| {
            let index = nodes[node as usize];
            let parents = store
                .parents(index)
                .iter()
                .map(|parent| store.id(*parent))
                .collect();
            (store.id(index), parents)
        })
        .collect();
    let position: FxHashMap<ObjectId, usize> = commits
        .iter()
        .enumerate()
        .map(|(index, (commit, _))| (*commit, index))
        .collect();
    // Which commits the simplified history still reaches, children being visited first.
    let mut followed_commits = vec![false; commits.len()];
    if let Some(first) = position.get(&start) {
        followed_commits[*first] = true;
    }
    let mut revisions = Vec::new();
    let mut followed = path.to_owned();
    let mut from = 0;
    while from < commits.len() {
        let Some(sightings) = sight(repo, &commits[from..], &path_parts(&followed), cancel)? else {
            return Ok(None);
        };
        let mut renamed = None;
        for (offset, sighting) in sightings.iter().enumerate() {
            if !followed_commits[from + offset] {
                continue;
            }
            let (commit, parents) = &commits[from + offset];
            let same_as = (parents.len() > 1)
                .then(|| {
                    sighting
                        .parents
                        .iter()
                        .position(|parent| *parent == sighting.here)
                })
                .flatten();
            for (number, parent) in parents.iter().enumerate() {
                if same_as.is_none_or(|same| same == number)
                    && let Some(index) = position.get(parent)
                {
                    followed_commits[*index] = true;
                }
            }
            let Some(kind) = sighting.change() else {
                continue;
            };
            let mut revision = Revision {
                commit: *commit,
                parent: parents.first().copied(),
                path: followed.clone(),
                kind,
                old_path: None,
                old: sighting.parents.first().copied().flatten(),
                new: sighting.here,
            };
            if kind == ChangeKind::Added
                && let Some(parent) = parents.first()
                && let Some((source, blob)) = renamed_from(repo, *commit, *parent, &followed)?
            {
                revision.kind = ChangeKind::Renamed;
                revision.old_path = Some(source.clone());
                revision.old = Some(blob);
                renamed = Some((from + offset, source));
            }
            revisions.push(revision);
            if renamed.is_some() {
                break;
            }
        }
        match renamed {
            Some((index, source)) => {
                followed = source;
                from = index + 1;
            }
            None => break,
        }
    }
    Ok(Some(revisions))
}

/// What each of `commits` and its parents have at `path`, read on all cores.
fn sight(
    repo: &Repo,
    commits: &[Node],
    path: &[String],
    cancel: &AtomicBool,
) -> Result<Option<Vec<Sighting>>> {
    let chunks: Vec<Option<Vec<Sighting>>> = commits
        .par_chunks(CHUNK)
        .map(|chunk| -> Result<Option<Vec<Sighting>>> {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let gix = repo.gix();
            let mut walker = PathWalker::new(&gix);
            let mut trees: FxHashMap<ObjectId, ObjectId> = FxHashMap::default();
            let mut tree_of = |commit: ObjectId| -> Result<ObjectId> {
                if let Some(tree) = trees.get(&commit) {
                    return Ok(*tree);
                }
                let tree = gix
                    .find_commit(commit)
                    .with_context(|| format!("commit {commit} can be read"))?
                    .tree_id()
                    .with_context(|| format!("the tree of {commit} can be read"))?
                    .detach();
                trees.insert(commit, tree);
                Ok(tree)
            };
            chunk
                .iter()
                .map(|(commit, parents)| {
                    let here = walker.entry(tree_of(*commit)?, path)?;
                    let parents = parents
                        .iter()
                        .map(|parent| walker.entry(tree_of(*parent)?, path))
                        .collect::<Result<_>>()?;
                    Ok(Sighting { here, parents })
                })
                .collect::<Result<Vec<_>>>()
                .map(Some)
        })
        .collect::<Result<_>>()?;
    let mut all = Vec::with_capacity(commits.len());
    for chunk in chunks {
        let Some(chunk) = chunk else {
            return Ok(None);
        };
        all.extend(chunk);
    }
    Ok(Some(all))
}

/// Where commit `commit` renamed the file it added at `path` from, compared with `parent`,
/// with the file there.
fn renamed_from(
    repo: &Repo,
    commit: ObjectId,
    parent: ObjectId,
    path: &str,
) -> Result<Option<(String, ObjectId)>> {
    let changes = changes::between_commits(&repo.gix(), Some(parent), commit)?;
    Ok(changes.into_iter().find_map(|change| {
        (change.kind == ChangeKind::Renamed && change.path == path)
            .then(|| Some((change.old_path?, change.old?.id)))
            .flatten()
    }))
}
