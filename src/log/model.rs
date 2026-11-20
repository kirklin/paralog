use std::sync::Arc;

use gpui::SharedString;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use vcs::graph::{self, Dag, Layout, LayoutOptions, SortMode};
use vcs::history::{CommitRow, CommitStore};
use vcs::refs::{Head, Refs};

use crate::project::RepoState;

/// Number of lane colors; matches the theme's lane palette.
pub const LANE_COLORS: u16 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    pub mainline: Vec<bool>,
    /// The node HEAD points at, per repository.
    pub heads: Vec<Option<u32>>,
}

impl LogData {
    pub fn build(repos: &[RepoState]) -> Self {
        let mut histories = Vec::with_capacity(repos.len());
        let mut nodes: Vec<(u16, u32)> = Vec::new();
        let mut dag = Dag::with_capacity(repos.iter().map(|repo| repo.store.len()).sum());
        let mut labels: FxHashMap<u32, SmallVec<[RefLabel; 2]>> = FxHashMap::default();
        let mut primary_tips = Vec::new();
        let mut heads = Vec::with_capacity(repos.len());

        for (repo_index, state) in repos.iter().enumerate() {
            let offset = nodes.len() as u32;
            let tips = state.refs.tips();
            let (local, local_nodes) = state.store.dag(&tips);
            let mut node_of_index = FxHashMap::default();
            for (node, &index) in local_nodes.iter().enumerate() {
                node_of_index.insert(index, offset + node as u32);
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
                    .and_then(|index| node_of_index.get(&index).copied())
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
                });
            }
            for branch in &refs.branches {
                if let Some(node) = node_of(&branch.target) {
                    labels.entry(node).or_default().push(RefLabel {
                        kind: RefKind::Local,
                        name: branch.name.clone().into(),
                        current: current.as_deref() == Some(branch.name.as_str()),
                    });
                }
            }
            for branch in &refs.remote_branches {
                if let Some(node) = node_of(&branch.target) {
                    labels.entry(node).or_default().push(RefLabel {
                        kind: RefKind::Remote,
                        name: branch.short().into(),
                        current: false,
                    });
                }
            }
            for tag in &refs.tags {
                if let Some(node) = node_of(&tag.target) {
                    labels.entry(node).or_default().push(RefLabel {
                        kind: RefKind::Tag,
                        name: tag.name.clone().into(),
                        current: false,
                    });
                }
            }

            let head = refs.head.target().and_then(|target| node_of(&target));
            heads.push(head);
            primary_tips.extend(head);
            if let Some(default) = refs.default_branch() {
                let target = refs
                    .branch(&default)
                    .map(|branch| branch.target)
                    .or_else(|| refs.remote_branch(&default).map(|branch| branch.target));
                primary_tips.extend(target.and_then(|target| node_of(&target)));
            }

            histories.push(RepoHistory {
                name: state.repo.name().to_owned().into(),
                store: state.store.clone(),
                refs: state.refs.clone(),
            });
        }
        for list in labels.values_mut() {
            list.sort_by(|a, b| (!a.current, a.kind, &a.name).cmp(&(!b.current, b.kind, &b.name)));
        }
        let mainline = dag.first_parent_chains(&primary_tips);
        Self {
            repos: histories,
            nodes,
            dag,
            labels,
            mainline,
            heads,
        }
    }

    pub fn commit(&self, node: u32) -> (usize, CommitRow<'_>) {
        let (repo, index) = self.nodes[node as usize];
        (repo as usize, self.repos[repo as usize].store.row(index))
    }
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
                let order = graph::sort(&data.dag, options.sort);
                let layout = graph::layout(
                    &data.dag,
                    order,
                    &data.mainline,
                    layout_options,
                    LANE_COLORS,
                );
                Self {
                    data,
                    layout,
                    filtered: None,
                }
            }
            Some(keep) => {
                let (dag, kept) = data.dag.simplify(&keep);
                let mainline: Vec<bool> = kept
                    .iter()
                    .map(|node| data.mainline[*node as usize])
                    .collect();
                let order = graph::sort(&dag, options.sort);
                let layout = graph::layout(&dag, order, &mainline, layout_options, LANE_COLORS);
                Self {
                    data,
                    layout,
                    filtered: Some(kept),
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
        match &self.filtered {
            Some(kept) => kept
                .iter()
                .position(|kept| *kept == node)
                .and_then(|position| self.layout.row_of(position as u32)),
            None => self.layout.row_of(node),
        }
    }

    /// The row showing commit `id` of repository `repo`.
    pub fn row_of_commit(&self, repo: usize, id: &vcs::ObjectId) -> Option<usize> {
        let index = self.data.repos.get(repo)?.store.index_of(id)?;
        let node = self
            .data
            .nodes
            .iter()
            .position(|entry| *entry == (repo as u16, index))? as u32;
        self.row_of_node(node)
    }
}
