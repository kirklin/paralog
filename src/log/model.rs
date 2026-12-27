use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::SharedString;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use vcs::graph::{self, Children, Dag, Layout, LayoutOptions, Role, SortMode};
use vcs::history::{CommitRow, CommitStore};
use vcs::refs::{Head, Refs};

use crate::project::RepoState;

/// Number of lane colors; matches the theme's lane palette.
pub const LANE_COLORS: u16 = 8;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum RefKind {
    /// HEAD when it points at a commit directly.
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefLabel {
    pub kind: RefKind,
    pub name: SharedString,
    /// The branch HEAD is on.
    pub current: bool,
    /// For a local branch, the remote branch it tracks, as `origin/main`.
    pub upstream: Option<SharedString>,
}

/// One label the log draws for some of the references on a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelGroup {
    /// What the label says; empty for tags whose names are hidden.
    pub text: SharedString,
    /// The kinds of the references it stands for, each drawn as a mark.
    pub kinds: SmallVec<[RefKind; 3]>,
    /// It holds the branch `HEAD` is on.
    pub current: bool,
    /// `HEAD` is detached at the commit.
    pub detached: bool,
    /// The names of the references it stands for.
    pub names: Vec<SharedString>,
}

impl LabelGroup {
    fn of(text: impl Into<SharedString>, refs: &[&RefLabel]) -> Self {
        let mut kinds: SmallVec<[RefKind; 3]> = SmallVec::new();
        for label in refs {
            if !kinds.contains(&label.kind) {
                kinds.push(label.kind);
            }
        }
        Self {
            text: text.into(),
            kinds,
            current: refs.iter().any(|label| label.current),
            detached: false,
            names: refs.iter().map(|label| label.name.clone()).collect(),
        }
    }
}

/// How early a reference comes among the labels of a commit: `HEAD`, the current branch,
/// the main branch and its remote, other local branches, other remote branches, tags.
fn label_rank(label: &RefLabel) -> u8 {
    let main = |name: &str| name == "master" || name == "main";
    match label.kind {
        RefKind::Head => 0,
        RefKind::Local if label.current => 1,
        RefKind::Local if main(&label.name) => 2,
        RefKind::Remote
            if label
                .name
                .split_once('/')
                .is_some_and(|(remote, name)| remote == "origin" && main(name)) =>
        {
            3
        }
        RefKind::Local => 4,
        RefKind::Remote => 5,
        RefKind::Tag => 6,
    }
}

/// The labels the log draws for references `labels` of a commit. A local branch and the
/// remote branch it tracks share a label named like `origin & main`; with `compact`, one
/// label stands for every reference, named after the first; tags show their names only with
/// `tag_names`. A detached `HEAD` gets a label of its own, first.
pub fn group_labels(labels: &[RefLabel], compact: bool, tag_names: bool) -> Vec<LabelGroup> {
    let mut sorted: Vec<&RefLabel> = labels.iter().collect();
    sorted.sort_by(|a, b| (label_rank(a), &a.name).cmp(&(label_rank(b), &b.name)));
    let detached = sorted
        .iter()
        .position(|label| label.kind == RefKind::Head)
        .map(|index| sorted.remove(index));
    let mut used = vec![false; sorted.len()];
    let mut groups: Vec<LabelGroup> = Vec::new();
    for (index, local) in sorted.iter().enumerate() {
        if local.kind != RefKind::Local || used[index] {
            continue;
        }
        let tracked = sorted.iter().enumerate().position(|(other, remote)| {
            !used[other]
                && remote.kind == RefKind::Remote
                && match &local.upstream {
                    Some(upstream) => remote.name == *upstream,
                    None => remote
                        .name
                        .split_once('/')
                        .is_some_and(|(_, name)| name == local.name.as_ref()),
                }
        });
        match tracked {
            Some(remote_index) => {
                let remote = sorted[remote_index];
                let remote_name = remote.name.split_once('/').map_or("", |(name, _)| name);
                groups.push(LabelGroup::of(
                    format!("{remote_name} & {}", local.name),
                    &[local, remote],
                ));
                used[index] = true;
                used[remote_index] = true;
            }
            None if local.current => {
                groups.push(LabelGroup::of(local.name.clone(), &[local]));
                used[index] = true;
            }
            None => {}
        }
    }
    let rest: Vec<&RefLabel> = sorted
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|(label, _)| *label)
        .collect();
    let text_of = |label: &RefLabel| -> SharedString {
        if label.kind != RefKind::Tag || tag_names {
            label.name.clone()
        } else {
            SharedString::default()
        }
    };
    let mut result = if rest.is_empty() {
        groups
    } else if compact {
        let mut all: Vec<&RefLabel> = Vec::new();
        for group in &groups {
            all.extend(
                group
                    .names
                    .iter()
                    .filter_map(|name| sorted.iter().find(|label| label.name == *name).copied()),
            );
        }
        all.extend(rest.iter().copied());
        let text = match groups.first() {
            Some(first) => first.text.clone(),
            None => text_of(rest[0]),
        };
        vec![LabelGroup::of(text, &all)]
    } else {
        let mut result = groups;
        for label in rest.iter().filter(|label| label.kind != RefKind::Tag) {
            result.push(LabelGroup::of(label.name.clone(), &[label]));
        }
        let tags: Vec<&RefLabel> = rest
            .iter()
            .copied()
            .filter(|label| label.kind == RefKind::Tag)
            .collect();
        if let Some(first) = tags.first() {
            result.push(LabelGroup::of(text_of(first), &tags));
        }
        result
    };
    if let Some(head) = detached {
        let mut group = LabelGroup::of(head.name.clone(), &[head]);
        group.detached = true;
        result.insert(0, group);
    }
    result
}

pub struct RepoHistory {
    pub name: SharedString,
    pub store: Arc<CommitStore>,
    pub refs: Arc<Refs>,
}

/// The history of every repository of a project as one graph.
pub struct LogData {
    pub repos: Vec<RepoHistory>,
    /// For each node of `dag`, its repository and its index in that repository's store.
    pub nodes: Vec<(u16, u32)>,
    pub dag: Dag,
    pub labels: FxHashMap<u32, SmallVec<[RefLabel; 2]>>,
    /// The part each node plays in the graph.
    pub roles: Vec<Role>,
    /// The node HEAD points at, per repository.
    pub heads: Vec<Option<u32>>,
    /// For each repository, the one whose history stands for its own: itself, or the
    /// repository it is another working tree of.
    history_of: Vec<usize>,
    /// Per repository and store index, the node in the graph, `u32::MAX` for none.
    node_index: Vec<Vec<u32>>,
    /// Commits ahead of and behind the upstream, per repository and local branch name.
    pub tracking: FxHashMap<(usize, String), (u32, u32)>,
    pub children: Children,
}

impl LogData {
    pub fn build(repos: &[RepoState]) -> Self {
        let mut histories = Vec::with_capacity(repos.len());
        let mut nodes: Vec<(u16, u32)> = Vec::new();
        let mut dag = Dag::with_capacity(repos.iter().map(|repo| repo.store.len()).sum());
        let mut labels: FxHashMap<u32, SmallVec<[RefLabel; 2]>> = FxHashMap::default();
        let mut trunks = Vec::new();
        let mut heads = Vec::with_capacity(repos.len());
        let mut node_index = Vec::with_capacity(repos.len());
        let mut upstream_pairs = Vec::new();
        let history_of = shared_histories(repos);

        for (repo_index, state) in repos.iter().enumerate() {
            if history_of[repo_index] != repo_index {
                // A working tree of a repository the graph holds already: what it has
                // checked out is found once that repository is in.
                histories.push(RepoHistory {
                    name: state.repo.name().to_owned().into(),
                    store: state.store.clone(),
                    refs: state.refs.clone(),
                });
                node_index.push(Vec::new());
                heads.push(None);
                continue;
            }
            let offset = nodes.len() as u32;
            let tips = state.refs.tips();
            let (local, local_nodes) = state.store.dag(&tips);
            let mut node_of_index = vec![u32::MAX; state.store.len()];
            for (node, &index) in local_nodes.iter().enumerate() {
                node_of_index[index as usize] = offset + node as u32;
                nodes.push((repo_index as u16, index));
            }
            for node in 0..local.len() as u32 {
                dag.push(
                    local.time(node),
                    local.seed(node),
                    local.parents(node).iter().map(|parent| offset + parent),
                );
            }
            let node_of = |id: &vcs::ObjectId| {
                state
                    .store
                    .index_of(id)
                    .map(|index| node_of_index[index as usize])
                    .filter(|node| *node != u32::MAX)
            };

            let refs = &state.refs;
            let current = refs.head.branch().map(str::to_owned);
            if let Head::Detached { target } = &refs.head
                && let Some(node) = node_of(target)
            {
                labels.entry(node).or_default().push(RefLabel {
                    kind: RefKind::Head,
                    name: "HEAD".into(),
                    current: true,
                    upstream: None,
                });
            }
            for branch in &refs.branches {
                if let Some(node) = node_of(&branch.target) {
                    labels.entry(node).or_default().push(RefLabel {
                        kind: RefKind::Local,
                        name: branch.name.clone().into(),
                        current: current.as_deref() == Some(branch.name.as_str()),
                        upstream: branch.upstream.clone().map(SharedString::from),
                    });
                }
            }
            for branch in &refs.remote_branches {
                if let Some(node) = node_of(&branch.target) {
                    labels.entry(node).or_default().push(RefLabel {
                        kind: RefKind::Remote,
                        name: branch.short().into(),
                        current: false,
                        upstream: None,
                    });
                }
            }
            for tag in &refs.tags {
                if let Some(node) = node_of(&tag.target) {
                    labels.entry(node).or_default().push(RefLabel {
                        kind: RefKind::Tag,
                        name: tag.name.clone().into(),
                        current: false,
                        upstream: None,
                    });
                }
            }

            let head = refs.head.target().and_then(|target| node_of(&target));
            heads.push(head);
            trunks.extend(main_branch_tip(refs, &dag, node_of).or(head));
            for branch in &refs.branches {
                let upstream = branch
                    .upstream
                    .as_deref()
                    .and_then(|upstream| refs.remote_branch(upstream));
                if let (Some(local), Some(remote)) = (
                    node_of(&branch.target),
                    upstream.and_then(|upstream| node_of(&upstream.target)),
                ) {
                    upstream_pairs.push((repo_index, branch.name.clone(), local, remote));
                }
            }

            histories.push(RepoHistory {
                name: state.repo.name().to_owned().into(),
                store: state.store.clone(),
                refs: state.refs.clone(),
            });
            node_index.push(node_of_index);
        }
        for (repo_index, state) in repos.iter().enumerate() {
            let shared = history_of[repo_index];
            if shared != repo_index {
                heads[repo_index] = state.refs.head.target().and_then(|target| {
                    let index = repos[shared].store.index_of(&target)?;
                    Some(node_index[shared][index as usize]).filter(|node| *node != u32::MAX)
                });
            }
        }
        let checked_out: Vec<u32> = heads.iter().flatten().copied().collect();
        let roles = dag.roles(&trunks, &checked_out);
        for list in labels.values_mut() {
            list.sort_by(|a, b| (!a.current, a.kind, &a.name).cmp(&(!b.current, b.kind, &b.name)));
        }
        let tracking = if upstream_pairs.is_empty() {
            FxHashMap::default()
        } else {
            let rank = graph::ranks(&graph::sort(&dag, SortMode::Standard));
            upstream_pairs
                .into_iter()
                .map(|(repo, name, local, remote)| {
                    ((repo, name), dag.ahead_behind(&rank, local, remote))
                })
                .collect()
        };
        let children = Children::of(&dag);
        Self {
            repos: histories,
            nodes,
            dag,
            labels,
            roles,
            heads,
            history_of,
            node_index,
            tracking,
            children,
        }
    }

    /// The repositories whose history is in the graph, by their place in the project: every
    /// one but the working trees of a repository that is in it already.
    pub fn histories(&self) -> impl Iterator<Item = (usize, &RepoHistory)> {
        self.repos
            .iter()
            .enumerate()
            .filter(|(repo, _)| self.history_of[*repo] == *repo)
    }

    /// Whether the graph holds the history of more than one repository.
    pub fn has_several_histories(&self) -> bool {
        self.histories().nth(1).is_some()
    }

    /// The local and remote branches that contain `node`, current branch first.
    pub fn containing_branches(&self, node: u32) -> Vec<RefLabel> {
        let descendants = self.children.descendants(node);
        let mut branches: Vec<RefLabel> = self
            .labels
            .iter()
            .filter(|(node, _)| descendants[**node as usize])
            .flat_map(|(_, labels)| labels.iter())
            .filter(|label| matches!(label.kind, RefKind::Local | RefKind::Remote | RefKind::Head))
            .cloned()
            .collect();
        branches.sort_by(|a, b| (!a.current, a.kind, &a.name).cmp(&(!b.current, b.kind, &b.name)));
        branches.dedup_by(|a, b| a.kind == b.kind && a.name == b.name);
        branches
    }

    pub fn commit(&self, node: u32) -> (usize, CommitRow<'_>) {
        let (repo, index) = self.nodes[node as usize];
        (repo as usize, self.repos[repo as usize].store.row(index))
    }

    /// The node of commit `id` in repository `repo`, or in the repository `repo` is a
    /// working tree of.
    pub fn node_of(&self, repo: usize, id: &vcs::ObjectId) -> Option<u32> {
        let repo = *self.history_of.get(repo)?;
        let index = self.repos[repo].store.index_of(id)?;
        self.node_index[repo]
            .get(index as usize)
            .copied()
            .filter(|node| *node != u32::MAX)
    }
}

/// The commit the main branch of a repository ends at, if it has one: of the branch here and
/// the one it follows on the remote, the one that is further along, and the one here where
/// they have parted.
fn main_branch_tip(
    refs: &Refs,
    dag: &Dag,
    node_of: impl Fn(&vcs::ObjectId) -> Option<u32>,
) -> Option<u32> {
    let default = refs.default_branch()?;
    let local = refs.branch(default.strip_prefix("origin/").unwrap_or(&default));
    let remote = refs.remote_branch(&default).or_else(|| {
        let upstream = local?.upstream.as_deref()?;
        refs.remote_branch(upstream)
    });
    let local = local.and_then(|branch| node_of(&branch.target));
    let remote = remote.and_then(|branch| node_of(&branch.target));
    match (local, remote) {
        (Some(local), Some(remote)) => {
            let behind = dag.first_parent_chains(&[remote])[local as usize];
            Some(if behind { remote } else { local })
        }
        (local, remote) => local.or(remote),
    }
}

/// For each repository, the one whose history stands for its own in the graph: itself, or
/// the repository it shares its objects and branches with as another working tree. The main
/// working tree stands for the others when the project holds it, the first of them
/// otherwise. A working tree with a commit checked out that no branch or tag of the other
/// reaches keeps its own history, so that the commit shows.
fn shared_histories(repos: &[RepoState]) -> Vec<usize> {
    let resolved = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let common: Vec<PathBuf> = repos
        .iter()
        .map(|state| resolved(state.repo.common_dir()))
        .collect();
    let mut first: FxHashMap<&Path, usize> = FxHashMap::default();
    for (index, state) in repos.iter().enumerate() {
        let is_main = resolved(state.repo.git_dir()) == common[index];
        let entry = first.entry(common[index].as_path()).or_insert(index);
        let main_already = resolved(repos[*entry].repo.git_dir()) == common[*entry];
        if is_main && !main_already {
            *entry = index;
        }
    }
    repos
        .iter()
        .enumerate()
        .map(|(index, state)| {
            let shared = first[common[index].as_path()];
            let holds_all = state
                .refs
                .tips()
                .iter()
                .all(|tip| repos[shared].store.index_of(tip).is_some());
            if holds_all { shared } else { index }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogOptions {
    pub sort: SortMode,
    pub show_long_edges: bool,
}

impl Default for LogOptions {
    fn default() -> Self {
        Self {
            sort: SortMode::Standard,
            show_long_edges: false,
        }
    }
}

/// What the log shows: the graph laid out row by row.
pub struct LogSnapshot {
    pub data: Arc<LogData>,
    pub layout: Layout,
    /// When the graph is a filtered one, the node of `data` behind each of its nodes.
    filtered: Option<Vec<u32>>,
    /// The reverse of `filtered`: for each node of `data`, its node in the filtered graph.
    filtered_index: Option<Vec<u32>>,
}

impl LogSnapshot {
    pub fn build(data: Arc<LogData>, keep: Option<Vec<bool>>, options: LogOptions) -> Self {
        let layout_options = LayoutOptions {
            long_edge: if options.show_long_edges {
                0
            } else {
                LayoutOptions::default().long_edge
            },
            ..LayoutOptions::default()
        };
        match keep {
            None => {
                let repos: Vec<u32> = data.nodes.iter().map(|(repo, _)| *repo as u32).collect();
                let order = graph::sort_grouped(&data.dag, options.sort, Some(&repos));
                let layout =
                    graph::layout(&data.dag, order, &data.roles, layout_options, LANE_COLORS);
                Self {
                    data,
                    layout,
                    filtered: None,
                    filtered_index: None,
                }
            }
            Some(keep) => {
                let (dag, kept) = data.dag.simplify(&keep);
                let roles: Vec<Role> = kept.iter().map(|node| data.roles[*node as usize]).collect();
                // Each repository's history stays together: none runs through another's.
                let repos: Vec<u32> = kept
                    .iter()
                    .map(|node| data.nodes[*node as usize].0 as u32)
                    .collect();
                let order = graph::sort_grouped(&dag, options.sort, Some(&repos));
                let layout = graph::layout(&dag, order, &roles, layout_options, LANE_COLORS);
                let mut index = vec![u32::MAX; data.nodes.len()];
                for (position, node) in kept.iter().enumerate() {
                    index[*node as usize] = position as u32;
                }
                Self {
                    data,
                    layout,
                    filtered: Some(kept),
                    filtered_index: Some(index),
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.layout.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layout.is_empty()
    }

    /// The node of [`LogData`] shown in `row`.
    pub fn node(&self, row: usize) -> u32 {
        let node = self.layout.node(row);
        match &self.filtered {
            Some(kept) => kept[node as usize],
            None => node,
        }
    }

    pub fn commit(&self, row: usize) -> (usize, CommitRow<'_>) {
        self.data.commit(self.node(row))
    }

    pub fn labels(&self, row: usize) -> &[RefLabel] {
        self.data
            .labels
            .get(&self.node(row))
            .map(|labels| labels.as_slice())
            .unwrap_or(&[])
    }

    /// The row showing node `node` of [`LogData`].
    pub fn row_of_node(&self, node: u32) -> Option<usize> {
        match &self.filtered_index {
            Some(index) => index
                .get(node as usize)
                .copied()
                .filter(|position| *position != u32::MAX)
                .and_then(|position| self.layout.row_of(position)),
            None => self.layout.row_of(node),
        }
    }

    /// The row showing commit `id` of repository `repo`.
    pub fn row_of_commit(&self, repo: usize, id: &vcs::ObjectId) -> Option<usize> {
        self.row_of_node(self.data.node_of(repo, id)?)
    }

    /// Whether the graph only shows the commits that passed a filter.
    pub fn is_filtered(&self) -> bool {
        self.filtered.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(kind: RefKind, name: &str) -> RefLabel {
        RefLabel {
            kind,
            name: name.to_owned().into(),
            current: false,
            upstream: None,
        }
    }

    fn texts(groups: &[LabelGroup]) -> Vec<&str> {
        groups.iter().map(|group| group.text.as_ref()).collect()
    }

    fn refs() -> Vec<RefLabel> {
        let mut main = label(RefKind::Local, "main");
        main.current = true;
        main.upstream = Some("origin/main".into());
        vec![
            label(RefKind::Tag, "v1.0"),
            label(RefKind::Remote, "upstream/topic"),
            label(RefKind::Local, "topic"),
            label(RefKind::Remote, "origin/main"),
            label(RefKind::Tag, "v1.0.1"),
            main,
        ]
    }

    #[test]
    fn pairs_branches_with_the_remote_branches_they_track() {
        let groups = group_labels(&refs(), false, true);
        assert_eq!(
            texts(&groups),
            ["origin & main", "upstream & topic", "v1.0"]
        );
        assert!(groups[0].current);
        assert_eq!(
            groups[0].kinds.as_slice(),
            [RefKind::Local, RefKind::Remote]
        );
        assert_eq!(groups[2].names, ["v1.0", "v1.0.1"], "tags share one label");
        assert_eq!(groups[2].kinds.as_slice(), [RefKind::Tag]);
    }

    #[test]
    fn hides_tag_names_unless_asked() {
        let groups = group_labels(&refs(), false, false);
        assert_eq!(texts(&groups), ["origin & main", "upstream & topic", ""]);
        let only_tags = [label(RefKind::Tag, "v2")];
        assert_eq!(texts(&group_labels(&only_tags, true, false)), [""]);
        assert_eq!(texts(&group_labels(&only_tags, true, true)), ["v2"]);
    }

    #[test]
    fn a_compact_label_stands_for_every_reference() {
        let groups = group_labels(&refs(), true, false);
        assert_eq!(texts(&groups), ["origin & main"]);
        assert_eq!(groups[0].names.len(), 6);
        assert_eq!(
            groups[0].kinds.as_slice(),
            [RefKind::Local, RefKind::Remote, RefKind::Tag]
        );
        let remote_only = [label(RefKind::Remote, "origin/feature")];
        assert_eq!(
            texts(&group_labels(&remote_only, true, false)),
            ["origin/feature"]
        );
    }

    #[test]
    fn a_detached_head_comes_first() {
        let mut labels = vec![label(RefKind::Remote, "origin/main")];
        let mut head = label(RefKind::Head, "HEAD");
        head.current = true;
        labels.push(head);
        let groups = group_labels(&labels, true, false);
        assert_eq!(texts(&groups), ["HEAD", "origin/main"]);
        assert!(groups[0].detached);
        assert!(!groups[1].detached);
    }
}
