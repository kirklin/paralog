use std::cmp::Reverse;
use std::collections::BinaryHeap;

use smallvec::SmallVec;

/// A commit DAG with dense `u32` node ids, parents stored in one flat table.
#[derive(Clone, Default, Debug)]
pub struct Dag {
    parent_offsets: Vec<u32>,
    parents: Vec<u32>,
    times: Vec<i64>,
    seeds: Vec<u32>,
}

impl Dag {
    pub fn with_capacity(nodes: usize) -> Self {
        let mut parent_offsets = Vec::with_capacity(nodes + 1);
        parent_offsets.push(0);
        Self {
            parent_offsets,
            parents: Vec::with_capacity(nodes + nodes / 8),
            times: Vec::with_capacity(nodes),
            seeds: Vec::with_capacity(nodes),
        }
    }

    /// Appends a node whose parents are node ids that exist or will exist once every node is
    /// pushed. `seed` picks the color of lanes that start at this node.
    pub fn push(&mut self, time: i64, seed: u32, parents: impl IntoIterator<Item = u32>) -> u32 {
        if self.parent_offsets.is_empty() {
            self.parent_offsets.push(0);
        }
        let id = self.times.len() as u32;
        self.parents.extend(parents);
        self.parent_offsets.push(self.parents.len() as u32);
        self.times.push(time);
        self.seeds.push(seed);
        id
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    pub fn parents(&self, node: u32) -> &[u32] {
        let start = self.parent_offsets[node as usize] as usize;
        let end = self.parent_offsets[node as usize + 1] as usize;
        &self.parents[start..end]
    }

    pub fn time(&self, node: u32) -> i64 {
        self.times[node as usize]
    }

    pub fn seed(&self, node: u32) -> u32 {
        self.seeds[node as usize]
    }

    fn child_counts(&self) -> Vec<u32> {
        let mut counts = vec![0u32; self.len()];
        for &parent in &self.parents {
            counts[parent as usize] += 1;
        }
        counts
    }

    /// Nodes in the first-parent chains that start at `tips`.
    pub fn first_parent_chains(&self, tips: &[u32]) -> Vec<bool> {
        let mut marked = vec![false; self.len()];
        for &tip in tips {
            let mut node = tip;
            loop {
                if marked[node as usize] {
                    break;
                }
                marked[node as usize] = true;
                match self.parents(node).first() {
                    Some(&parent) => node = parent,
                    None => break,
                }
            }
        }
        marked
    }

    /// What part each node plays in the graph: the first-parent chains from `trunks` are the
    /// main branch, those from `heads` the branches checked out.
    pub fn roles(&self, trunks: &[u32], heads: &[u32]) -> Vec<Role> {
        let trunk = self.first_parent_chains(trunks);
        let current = self.first_parent_chains(heads);
        trunk
            .into_iter()
            .zip(current)
            .map(|(trunk, current)| match (trunk, current) {
                (true, _) => Role::Trunk,
                (false, true) => Role::Current,
                (false, false) => Role::Side,
            })
            .collect()
    }

    /// Every node reachable from `tips`, tips included.
    pub fn reachable(&self, tips: &[u32]) -> Vec<bool> {
        let mut marked = vec![false; self.len()];
        let mut stack: Vec<u32> = tips.to_vec();
        while let Some(node) = stack.pop() {
            if std::mem::replace(&mut marked[node as usize], true) {
                continue;
            }
            stack.extend(
                self.parents(node)
                    .iter()
                    .copied()
                    .filter(|parent| !marked[*parent as usize]),
            );
        }
        marked
    }

    /// The graph induced on the `keep` nodes: each kept node is linked to the nearest kept
    /// ancestors along every path, so history between kept commits stays connected.
    /// Returns the new graph and, for each of its nodes, the id it had in `self`.
    pub fn simplify(&self, keep: &[bool]) -> (Dag, Vec<u32>) {
        const MAX_LINKS: usize = 8;
        let parents_first = {
            let mut order = sort(self, SortMode::Date);
            order.reverse();
            order
        };
        let mut nearest: Vec<SmallVec<[u32; 2]>> = vec![SmallVec::new(); self.len()];
        let mut new_id = vec![u32::MAX; self.len()];
        let mut kept: Vec<u32> = Vec::new();
        for &node in &parents_first {
            if keep[node as usize] {
                new_id[node as usize] = kept.len() as u32;
                kept.push(node);
                nearest[node as usize] = SmallVec::from_slice(&[node]);
            } else {
                let mut set: SmallVec<[u32; 2]> = SmallVec::new();
                for &parent in self.parents(node) {
                    for &candidate in &nearest[parent as usize] {
                        if set.len() < MAX_LINKS && !set.contains(&candidate) {
                            set.push(candidate);
                        }
                    }
                }
                nearest[node as usize] = set;
            }
        }
        // `kept` is ordered parents first; ids are assigned in that order so they are dense.
        let mut dag = Dag::with_capacity(kept.len());
        for &old in &kept {
            let mut links: SmallVec<[u32; 2]> = SmallVec::new();
            for &parent in self.parents(old) {
                for &candidate in &nearest[parent as usize] {
                    let id = new_id[candidate as usize];
                    if links.len() < MAX_LINKS && !links.contains(&id) {
                        links.push(id);
                    }
                }
            }
            dag.push(self.time(old), self.seed(old), links);
        }
        (dag, kept)
    }

    /// How many commits `a` has that `b` lacks, and how many `b` has that `a` lacks.
    /// `rank` is a topological order position of every node (children before parents);
    /// the walk stops as soon as only shared history is left.
    pub fn ahead_behind(&self, rank: &[u32], a: u32, b: u32) -> (u32, u32) {
        const A: u8 = 1;
        const B: u8 = 2;
        let mut flags: rustc_hash::FxHashMap<u32, u8> = rustc_hash::FxHashMap::default();
        let mut queue: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
        let mut unshared = 0usize;
        for (node, flag) in [(a, A), (b, B)] {
            let entry = flags.entry(node).or_insert(0);
            if *entry == 0 {
                queue.push(Reverse((rank[node as usize], node)));
                unshared += 1;
            }
            *entry |= flag;
        }
        if a == b {
            return (0, 0);
        }
        let (mut ahead, mut behind) = (0u32, 0u32);
        while unshared > 0 {
            let Some(Reverse((_, node))) = queue.pop() else {
                break;
            };
            let flag = flags[&node];
            if flag != A | B {
                unshared -= 1;
            }
            match flag {
                A => ahead += 1,
                B => behind += 1,
                _ => {}
            }
            for &parent in self.parents(node) {
                let entry = flags.entry(parent).or_insert(0);
                let old = *entry;
                *entry |= flag;
                if old == 0 {
                    queue.push(Reverse((rank[parent as usize], parent)));
                    if *entry != A | B {
                        unshared += 1;
                    }
                } else if old != A | B && *entry == A | B {
                    unshared -= 1;
                }
            }
        }
        (ahead, behind)
    }
}

/// The children of every node of a [`Dag`], the reverse of its parent links.
#[derive(Clone, Debug, Default)]
pub struct Children {
    offsets: Vec<u32>,
    children: Vec<u32>,
}

impl Children {
    pub fn of(dag: &Dag) -> Self {
        let counts = dag.child_counts();
        let mut offsets = Vec::with_capacity(dag.len() + 1);
        let mut total = 0u32;
        offsets.push(0);
        for count in &counts {
            total += count;
            offsets.push(total);
        }
        let mut fill = offsets.clone();
        let mut children = vec![0u32; total as usize];
        for node in 0..dag.len() as u32 {
            for &parent in dag.parents(node) {
                let slot = &mut fill[parent as usize];
                children[*slot as usize] = node;
                *slot += 1;
            }
        }
        Self { offsets, children }
    }

    pub fn of_node(&self, node: u32) -> &[u32] {
        let start = self.offsets[node as usize] as usize;
        let end = self.offsets[node as usize + 1] as usize;
        &self.children[start..end]
    }

    /// `node` and every node that has it as an ancestor.
    pub fn descendants(&self, node: u32) -> Vec<bool> {
        let mut marked = vec![false; self.offsets.len() - 1];
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            if std::mem::replace(&mut marked[node as usize], true) {
                continue;
            }
            stack.extend(
                self.of_node(node)
                    .iter()
                    .copied()
                    .filter(|child| !marked[*child as usize]),
            );
        }
        marked
    }
}

/// Position of every node in `order`, for walks that need children before parents.
pub fn ranks(order: &[u32]) -> Vec<u32> {
    let mut rank = vec![0u32; order.len()];
    for (position, &node) in order.iter().enumerate() {
        rank[node as usize] = position as u32;
    }
    rank
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum SortMode {
    /// Lines of history stay together: below a merge come the commits it brought in.
    #[default]
    Standard,
    /// Newest commit first, never a parent before its children.
    Date,
}

/// Orders every node of `dag` so that children come before their parents.
pub fn sort(dag: &Dag, mode: SortMode) -> Vec<u32> {
    sort_grouped(dag, mode, None)
}

/// Orders every node of `dag` like [`sort`]. With `groups`, the group of every node, where
/// no node has a parent in another group, the standard order keeps each group together:
/// the group with the newest commit first, whole, then the next. Histories that share
/// nothing, as those of several repositories, then never run through each other.
pub fn sort_grouped(dag: &Dag, mode: SortMode, groups: Option<&[u32]>) -> Vec<u32> {
    let mut pending_children = dag.child_counts();
    let mut order = Vec::with_capacity(dag.len());
    let mut tips: Vec<u32> = (0..dag.len() as u32)
        .filter(|node| pending_children[*node as usize] == 0)
        .collect();
    match mode {
        SortMode::Date => {
            let mut ready: BinaryHeap<(i64, Reverse<u32>)> = tips
                .into_iter()
                .map(|node| (dag.time(node), Reverse(node)))
                .collect();
            while let Some((_, Reverse(node))) = ready.pop() {
                order.push(node);
                for &parent in dag.parents(node) {
                    let count = &mut pending_children[parent as usize];
                    *count -= 1;
                    if *count == 0 {
                        ready.push((dag.time(parent), Reverse(parent)));
                    }
                }
            }
        }
        SortMode::Standard => {
            // Oldest tips at the bottom of the stack, so the newest line of history comes
            // first; a merge pushes its first parent before the merged ones, which then
            // come out directly below it.
            match groups {
                Some(groups) => {
                    let mut newest: rustc_hash::FxHashMap<u32, i64> =
                        rustc_hash::FxHashMap::default();
                    for &tip in &tips {
                        let time = newest.entry(groups[tip as usize]).or_insert(i64::MIN);
                        *time = (*time).max(dag.time(tip));
                    }
                    tips.sort_by_key(|node| {
                        let group = groups[*node as usize];
                        (newest[&group], group, dag.time(*node), Reverse(*node))
                    });
                }
                None => tips.sort_by_key(|node| (dag.time(*node), Reverse(*node))),
            }
            let mut stack = tips;
            while let Some(node) = stack.pop() {
                order.push(node);
                for &parent in dag.parents(node) {
                    let count = &mut pending_children[parent as usize];
                    *count -= 1;
                    if *count == 0 {
                        stack.push(parent);
                    }
                }
            }
        }
    }
    assert_eq!(order.len(), dag.len(), "the commit graph has a cycle");
    order
}

/// The part a commit plays in the graph, which decides where it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// On no branch that stands out.
    #[default]
    Side,
    /// On a branch that is checked out: the edge to its first parent is never cut.
    Current,
    /// On the main branch: never cut either, in the first column and the first color.
    Trunk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ElementKind {
    /// A lane passing the row in column `top`, which `bottom` equals.
    Through,
    /// An edge from `top` at the upper edge into the commit of the row.
    IntoNode,
    /// An edge from the commit of the row to `bottom` at the lower edge.
    OutOfNode,
    /// A cut edge that stops in the middle of the row with an arrow pointing down; its far
    /// end is the commit at `target`.
    ArrowDown,
    /// A cut edge that resumes in the middle of the row with an arrow pointing up; its far
    /// end is the commit at `target`.
    ArrowUp,
}

/// One drawable piece of the graph within a row. Lane numbers are columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    pub kind: ElementKind,
    pub top: u16,
    pub bottom: u16,
    pub color: u16,
    /// For arrows, the row at the other end of the cut edge.
    pub target: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// Column of the commit.
    pub lane: u16,
    pub color: u16,
    /// Number of columns the row uses.
    pub width: u16,
    start: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutOptions {
    /// Edges spanning more rows than this are cut into two short arrows, except the first
    /// parent edges of the main branch and the ones checked out. Zero keeps every edge whole.
    pub long_edge: u32,
    /// How many rows each half of a cut edge keeps.
    pub stub: u32,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            long_edge: 30,
            stub: 1,
        }
    }
}

/// Lanes and edges of every row of a sorted commit graph.
#[derive(Clone, Default, Debug)]
pub struct Layout {
    rows: Vec<Row>,
    elements: Vec<Element>,
    order: Vec<u32>,
    row_of: Vec<u32>,
}

impl Layout {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn row(&self, row: usize) -> Row {
        self.rows[row]
    }

    pub fn elements(&self, row: usize) -> &[Element] {
        let start = self.rows[row].start as usize;
        let end = self
            .rows
            .get(row + 1)
            .map_or(self.elements.len(), |next| next.start as usize);
        &self.elements[start..end]
    }

    /// The node shown in `row`.
    pub fn node(&self, row: usize) -> u32 {
        self.order[row]
    }

    /// The row showing `node`, if the node is part of the layout.
    pub fn row_of(&self, node: u32) -> Option<usize> {
        self.row_of
            .get(node as usize)
            .copied()
            .filter(|row| *row != u32::MAX)
            .map(|row| row as usize)
    }

    pub fn order(&self) -> &[u32] {
        &self.order
    }

    /// The widest row in `rows`, in columns.
    pub fn width(&self, rows: std::ops::Range<usize>) -> u16 {
        self.rows[rows.start.min(self.rows.len())..rows.end.min(self.rows.len())]
            .iter()
            .map(|row| row.width)
            .max()
            .unwrap_or(0)
    }
}

/// No line, row or color.
const NONE: u32 = u32::MAX;
const NO_COLOR: u16 = u16::MAX;

/// The commits of a graph split into lines, each a run of first parents that is drawn in one
/// column and one color from its newest commit to its oldest.
struct Lines {
    /// The line of every node.
    of: Vec<u32>,
    /// The newest node of every line.
    tops: Vec<u32>,
    /// What picks the color of every line: the seed of its oldest node, which stays the same
    /// as the branch grows.
    seeds: Vec<u32>,
    /// Whether the line is part of a main branch.
    trunk: Vec<bool>,
}

impl Lines {
    /// Commits on several branches go to the main one, then to the one checked out, then to
    /// the branch that comes first in `order`.
    fn new(dag: &Dag, order: &[u32], role_of: impl Fn(u32) -> Role) -> Self {
        let mut lines = Self {
            of: vec![NONE; dag.len()],
            tops: Vec::new(),
            seeds: Vec::new(),
            trunk: Vec::new(),
        };
        for role in [Role::Trunk, Role::Current, Role::Side] {
            for &top in order {
                if lines.of[top as usize] != NONE || role_of(top) != role {
                    continue;
                }
                let line = lines.tops.len() as u32;
                let mut node = top;
                loop {
                    lines.of[node as usize] = line;
                    match dag.parents(node).first() {
                        Some(&parent)
                            if lines.of[parent as usize] == NONE && role_of(parent) == role =>
                        {
                            node = parent
                        }
                        _ => break,
                    }
                }
                lines.tops.push(top);
                lines.seeds.push(dag.seed(node));
                lines.trunk.push(role == Role::Trunk);
            }
        }
        lines
    }
}

/// An edge on its way down, in a column of its own.
#[derive(Clone, Copy)]
struct Lane {
    /// The row of the commit it leads to, [`NONE`] for the upper half of a cut edge.
    target: u32,
    /// The line it is part of, [`NONE`] for an edge from one line to another.
    line: u32,
    color: u16,
    /// Row in which a cut edge ends with an arrow, [`NONE`] for whole edges.
    ends_at: u32,
    /// Row of the commit at the other end of a cut edge.
    far_end: u32,
}

/// The lower half of a cut edge, which resumes a few rows above its parent. Ordered by the
/// row it resumes in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Resuming {
    row: u32,
    parent_row: u32,
    child_row: u32,
    column: u32,
    line: u32,
    color: u16,
}

/// The columns of the graph between two rows.
struct Columns {
    /// Lanes crossing the upper edge of the row.
    above: Vec<Option<Lane>>,
    /// Lanes crossing its lower edge.
    below: Vec<Option<Lane>>,
    /// The color each column was last drawn in.
    colors: Vec<u16>,
}

impl Columns {
    /// Whether a lane can start in the middle of row `row` in `column`.
    fn is_free(&self, column: usize, row: u32) -> bool {
        let arrow_ends = |lane: &Option<Lane>| lane.is_some_and(|lane| lane.ends_at == row);
        !matches!(self.below.get(column), Some(Some(_)))
            && !self.above.get(column).is_some_and(arrow_ends)
    }

    /// The first column from `start` on where a lane can start in row `row`, `except` left
    /// out.
    fn first_free(&self, start: usize, row: u32, except: Option<usize>) -> usize {
        (start..)
            .find(|column| Some(*column) != except && self.is_free(*column, row))
            .expect("there are more columns than lanes")
    }

    fn open(&mut self, column: usize, lane: Lane) {
        if self.below.len() <= column {
            self.below.resize(column + 1, None);
        }
        self.below[column] = Some(lane);
        self.paint(column, lane.color);
    }

    fn paint(&mut self, column: usize, color: u16) {
        if self.colors.len() <= column {
            self.colors.resize(column + 1, NO_COLOR);
        }
        self.colors[column] = color;
    }

    /// The column of the lane below the row that leads to the commit of row `target`, the
    /// one of `line` if there are several.
    fn leading_to(&self, target: u32, line: u32) -> Option<usize> {
        let leads = |lane: &Option<Lane>| lane.is_some_and(|lane| lane.target == target);
        self.below
            .iter()
            .position(|lane| leads(lane) && lane.is_some_and(|lane| lane.line == line))
            .or_else(|| self.below.iter().position(leads))
    }

    /// A color for a line that starts in `column`: the one `seed` picks, or the next that
    /// neither a lane beside it nor the last line in the same column has. The first color of
    /// the palette is left to main branches.
    fn color(&self, seed: u32, column: usize, palette: u16) -> u16 {
        let choices = palette - 1;
        if choices == 0 {
            return 0;
        }
        let beside = |color: u16| {
            self.above
                .iter()
                .chain(&self.below)
                .flatten()
                .any(|lane| lane.color == color)
        };
        let first = (seed % choices as u32) as u16;
        let candidates = || (0..choices).map(|step| 1 + (first + step) % choices);
        candidates()
            .find(|color| self.colors.get(column) != Some(color) && !beside(*color))
            .or_else(|| candidates().find(|color| !beside(*color)))
            .unwrap_or(1 + first)
    }
}

/// Assigns columns to the commits of `order` and the edges between them. `roles` tells what
/// part each commit plays; commits it leaves out are [`Role::Side`].
///
/// Every line of first parents keeps one column and one color. The main branch takes the
/// first column, which stays empty beside newer commits of other branches, and the first
/// color; other lines take the leftmost free column and one of the remaining `palette - 1`
/// colors. An edge that leaves its line joins a lane that already leads to the same commit.
pub fn layout(
    dag: &Dag,
    order: Vec<u32>,
    roles: &[Role],
    options: LayoutOptions,
    palette: u16,
) -> Layout {
    assert!(palette > 0, "a layout needs at least one color");
    assert!(
        options.stub >= 1,
        "cut edges keep at least one row on each side"
    );
    let mut row_of = vec![u32::MAX; dag.len()];
    for (row, &node) in order.iter().enumerate() {
        row_of[node as usize] = row as u32;
    }
    let role_of = |node: u32| roles.get(node as usize).copied().unwrap_or_default();
    let lines = Lines::new(dag, &order, role_of);
    let trunk_ends = order
        .iter()
        .rposition(|node| role_of(*node) == Role::Trunk)
        .map_or(0, |row| row as u32 + 1);
    let cut_threshold = if options.long_edge == 0 {
        u32::MAX
    } else {
        options.long_edge.max(options.stub * 2 + 1)
    };

    let mut rows = Vec::with_capacity(order.len());
    let mut elements: Vec<Element> = Vec::with_capacity(order.len() * 3);
    let mut columns = Columns {
        above: Vec::new(),
        below: Vec::new(),
        colors: Vec::new(),
    };
    let mut line_colors = vec![NO_COLOR; lines.tops.len()];
    for (color, trunk) in line_colors.iter_mut().zip(&lines.trunk) {
        if *trunk {
            *color = 0;
        }
    }
    let mut resuming: BinaryHeap<Reverse<Resuming>> = BinaryHeap::new();

    for (row, &node) in order.iter().enumerate() {
        let row = row as u32;
        let start = elements.len() as u32;
        let line = lines.of[node as usize];
        // The first column is kept for the main branch for as long as it goes on.
        let first_column = usize::from(row < trunk_ends);

        // Lanes that lead here or are cut here end, the others go on where they are.
        columns.below.clear();
        for lane in &columns.above {
            let goes_on = lane.is_some_and(|lane| lane.target != row && lane.ends_at != row);
            columns.below.push(lane.filter(|_| goes_on));
        }
        let leads_here = |lane: &Option<Lane>| lane.is_some_and(|lane| lane.target == row);
        let column = columns
            .above
            .iter()
            .position(|lane| leads_here(lane) && lane.is_some_and(|lane| lane.line == line))
            .or_else(|| (lines.trunk[line as usize] && columns.is_free(0, row)).then_some(0))
            .or_else(|| columns.above.iter().position(leads_here))
            .unwrap_or_else(|| columns.first_free(first_column, row, None));
        if line_colors[line as usize] == NO_COLOR {
            line_colors[line as usize] = columns.color(lines.seeds[line as usize], column, palette);
        }
        let color = line_colors[line as usize];
        columns.paint(column, color);

        for (position, lane) in columns.above.iter().enumerate() {
            let Some(lane) = lane else {
                continue;
            };
            if lane.target == row {
                elements.push(Element {
                    kind: ElementKind::IntoNode,
                    top: position as u16,
                    bottom: column as u16,
                    color: lane.color,
                    target: u32::MAX,
                });
            } else if lane.ends_at == row {
                elements.push(Element {
                    kind: ElementKind::ArrowDown,
                    top: position as u16,
                    bottom: position as u16,
                    color: lane.color,
                    target: lane.far_end,
                });
            }
        }
        for (position, lane) in columns.below.iter().enumerate() {
            if let Some(lane) = lane {
                elements.push(Element {
                    kind: ElementKind::Through,
                    top: position as u16,
                    bottom: position as u16,
                    color: lane.color,
                    target: u32::MAX,
                });
            }
        }

        // The edges out of the commit, in parent order.
        let mut linked: SmallVec<[u32; 2]> = SmallVec::new();
        for (index, &parent) in dag.parents(node).iter().enumerate() {
            let parent_row = row_of[parent as usize];
            if parent_row == u32::MAX || linked.contains(&parent_row) {
                continue;
            }
            linked.push(parent_row);
            let first = index == 0;
            let parent_line = lines.of[parent as usize];
            let goes_on = first && parent_line == line;
            let joined = if goes_on {
                None
            } else {
                columns.leading_to(parent_row, parent_line)
            };
            // The line itself goes straight down; so does its last edge, to the commit it
            // started from. A merged line starts in a column of its own.
            let starts_line = !first && lines.tops[parent_line as usize] == parent;
            let to = joined.unwrap_or_else(|| {
                if first {
                    column
                } else if starts_line
                    && lines.trunk[parent_line as usize]
                    && columns.is_free(0, row)
                {
                    0
                } else {
                    columns.first_free(first_column, row, None)
                }
            });
            let edge_color = if first {
                color
            } else {
                if line_colors[parent_line as usize] == NO_COLOR {
                    line_colors[parent_line as usize] =
                        columns.color(lines.seeds[parent_line as usize], to, palette);
                }
                line_colors[parent_line as usize]
            };
            elements.push(Element {
                kind: ElementKind::OutOfNode,
                top: column as u16,
                bottom: to as u16,
                color: edge_color,
                target: u32::MAX,
            });
            if joined.is_some() {
                continue;
            }
            let lane_line = if goes_on || starts_line {
                parent_line
            } else {
                NONE
            };
            let keep_whole = first && role_of(node) != Role::Side;
            if parent_row - row > cut_threshold && !keep_whole {
                columns.open(
                    to,
                    Lane {
                        target: NONE,
                        line: lane_line,
                        color: edge_color,
                        ends_at: row + options.stub,
                        far_end: parent_row,
                    },
                );
                resuming.push(Reverse(Resuming {
                    row: parent_row - options.stub,
                    parent_row,
                    child_row: row,
                    column: to as u32,
                    line: lane_line,
                    color: edge_color,
                }));
            } else {
                columns.open(
                    to,
                    Lane {
                        target: parent_row,
                        line: lane_line,
                        color: edge_color,
                        ends_at: NONE,
                        far_end: NONE,
                    },
                );
            }
        }
        while let Some(Reverse(edge)) = resuming.peek().copied() {
            if edge.row != row {
                debug_assert!(edge.row > row, "a cut edge resumes below its child");
                break;
            }
            resuming.pop();
            // Where it left off when that column is free again.
            let before = edge.column as usize;
            let to = if before != column && columns.is_free(before, row) {
                before
            } else {
                columns.first_free(first_column, row, Some(column))
            };
            elements.push(Element {
                kind: ElementKind::ArrowUp,
                top: to as u16,
                bottom: to as u16,
                color: edge.color,
                target: edge.child_row,
            });
            columns.open(
                to,
                Lane {
                    target: edge.parent_row,
                    line: edge.line,
                    color: edge.color,
                    ends_at: NONE,
                    far_end: edge.child_row,
                },
            );
        }

        while columns.below.last().is_some_and(Option::is_none) {
            columns.below.pop();
        }
        let width = columns.above.len().max(columns.below.len()).max(column + 1) as u16;
        rows.push(Row {
            lane: column as u16,
            color,
            width,
            start,
        });
        std::mem::swap(&mut columns.above, &mut columns.below);
    }

    Layout {
        rows,
        elements,
        order,
        row_of,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a DAG from `(time, parents)` pairs; ids are positions in the slice.
    fn dag(nodes: &[(i64, &[u32])]) -> Dag {
        let mut dag = Dag::with_capacity(nodes.len());
        for (index, (time, parents)) in nodes.iter().enumerate() {
            dag.push(*time, index as u32, parents.iter().copied());
        }
        dag
    }

    fn assert_topological(dag: &Dag, order: &[u32]) {
        let mut row_of = vec![0; dag.len()];
        for (row, node) in order.iter().enumerate() {
            row_of[*node as usize] = row;
        }
        for node in 0..dag.len() as u32 {
            for parent in dag.parents(node) {
                assert!(
                    row_of[node as usize] < row_of[*parent as usize],
                    "{node} must come before its parent {parent}"
                );
            }
        }
    }

    // 0 merge(1, 3); 1 main; 2 base; 3 feature on 2; 4 root
    fn merge_graph() -> Dag {
        dag(&[(50, &[1, 3]), (40, &[2]), (20, &[4]), (45, &[2]), (10, &[])])
    }

    #[test]
    fn date_order_is_newest_first_and_topological() {
        let dag = merge_graph();
        let order = sort(&dag, SortMode::Date);
        assert_eq!(order, vec![0, 3, 1, 2, 4]);
        assert_topological(&dag, &order);
    }

    #[test]
    fn standard_order_puts_merged_commits_below_the_merge() {
        // 0 merge(1, 2); 1 main; 2 feature tip; 3 feature base; 4 fork point.
        let dag = dag(&[(50, &[1, 2]), (49, &[4]), (30, &[3]), (20, &[4]), (10, &[])]);
        let order = sort(&dag, SortMode::Standard);
        assert_eq!(order, vec![0, 2, 3, 1, 4]);
        assert_topological(&dag, &order);
    }

    #[test]
    fn standard_order_starts_with_the_newest_tip() {
        // Two branches from a common root: 0 (old tip) and 1 (new tip).
        let dag = dag(&[(10, &[2]), (30, &[2]), (5, &[])]);
        assert_eq!(sort(&dag, SortMode::Standard), vec![1, 0, 2]);
    }

    #[test]
    fn standard_order_keeps_each_group_together() {
        // Two histories that share nothing: 0 → 1 → 2 → 3, and the tips 4 and 5 over 6.
        // The newest tip is 4, then 0, then 5.
        let dag = dag(&[
            (90, &[1]),
            (40, &[2]),
            (30, &[3]),
            (10, &[]),
            (100, &[6]),
            (80, &[6]),
            (20, &[]),
        ]);
        // By time alone the tips of both histories take turns.
        assert_eq!(sort(&dag, SortMode::Standard), vec![4, 0, 1, 2, 3, 5, 6]);
        let groups = [0, 0, 0, 0, 1, 1, 1];
        let order = sort_grouped(&dag, SortMode::Standard, Some(&groups));
        assert_eq!(order, vec![4, 5, 6, 0, 1, 2, 3]);
        assert_topological(&dag, &order);
        // The order by date stays one list by time.
        assert_eq!(
            sort_grouped(&dag, SortMode::Date, Some(&groups)),
            sort(&dag, SortMode::Date)
        );
    }

    #[test]
    fn linear_history_uses_one_lane() {
        let dag = dag(&[(3, &[1]), (2, &[2]), (1, &[])]);
        let order = sort(&dag, SortMode::Standard);
        let layout = layout(&dag, order, &[], LayoutOptions::default(), 8);
        for row in 0..3 {
            assert_eq!(layout.row(row).lane, 0);
            assert_eq!(layout.row(row).width, 1);
        }
        assert_eq!(
            layout.elements(0),
            &[Element {
                kind: ElementKind::OutOfNode,
                top: 0,
                bottom: 0,
                color: layout.row(0).color,
                target: u32::MAX
            }]
        );
        assert_eq!(layout.elements(1).len(), 2);
        assert_eq!(layout.elements(2).len(), 1);
        assert_eq!(layout.elements(2)[0].kind, ElementKind::IntoNode);
    }

    #[test]
    fn merge_opens_a_lane_to_the_right_and_closes_it_at_the_fork() {
        let dag = dag(&[(50, &[1, 2]), (49, &[4]), (30, &[3]), (20, &[4]), (10, &[])]);
        let order = sort(&dag, SortMode::Standard);
        let layout = layout(&dag, order, &[], LayoutOptions::default(), 8);
        // Row 0: the merge with two outgoing edges.
        assert_eq!(layout.row(0).lane, 0);
        assert_eq!(layout.row(0).width, 2);
        let out: Vec<_> = layout
            .elements(0)
            .iter()
            .map(|element| (element.kind, element.top, element.bottom))
            .collect();
        assert_eq!(
            out,
            vec![
                (ElementKind::OutOfNode, 0, 0),
                (ElementKind::OutOfNode, 0, 1)
            ]
        );
        // Row 1 shows the feature tip (2) in column 1 while main passes in column 0.
        assert_eq!(layout.node(1), 2);
        assert_eq!(layout.row(1).lane, 1);
        // The fork point (4) collects both lines in column 0.
        assert_eq!(layout.node(4), 4);
        assert_eq!(layout.row(4).lane, 0);
        let into: Vec<_> = layout
            .elements(4)
            .iter()
            .filter(|element| element.kind == ElementKind::IntoNode)
            .map(|element| element.top)
            .collect();
        assert_eq!(into, vec![0, 1]);
    }

    #[test]
    fn long_edges_are_cut_into_arrows_unless_on_the_main_branch() {
        // A side branch commit (0) whose parent is the last of a main branch of 40 commits.
        let mut nodes: Vec<(i64, Vec<u32>)> = Vec::new();
        nodes.push((1000, vec![41]));
        for index in 1..=40 {
            nodes.push((1000 - index as i64, vec![index + 1]));
        }
        nodes.push((0, vec![]));
        let mut dag = Dag::with_capacity(nodes.len());
        for (index, (time, parents)) in nodes.iter().enumerate() {
            dag.push(*time, index as u32, parents.iter().copied());
        }
        let order = sort(&dag, SortMode::Date);
        assert_eq!(order[0], 0);
        let roles = dag.roles(&[1], &[]);
        let layout = layout(&dag, order, &roles, LayoutOptions::default(), 8);
        let arrows: Vec<_> = (0..layout.len())
            .flat_map(|row| {
                layout
                    .elements(row)
                    .iter()
                    .filter(|element| {
                        matches!(element.kind, ElementKind::ArrowDown | ElementKind::ArrowUp)
                    })
                    .map(move |element| (row, element.kind, element.target))
            })
            .collect();
        assert_eq!(
            arrows,
            vec![
                (1, ElementKind::ArrowDown, 41),
                (40, ElementKind::ArrowUp, 0)
            ]
        );
        // Between the arrows the side branch takes no column.
        for row in 2..40 {
            assert_eq!(layout.row(row).width, 1, "row {row}");
        }
    }

    #[test]
    fn layout_never_needs_more_columns_than_open_lines() {
        // Octopus merge of three branches.
        let dag = dag(&[
            (100, &[1, 2, 3]),
            (90, &[4]),
            (80, &[4]),
            (70, &[4]),
            (10, &[]),
        ]);
        let order = sort(&dag, SortMode::Standard);
        let layout = layout(&dag, order, &[], LayoutOptions::default(), 8);
        assert_eq!(layout.row(0).width, 3);
        assert_eq!(layout.width(0..layout.len()), 3);
        assert_eq!(layout.row(4).lane, 0);
    }

    #[test]
    fn the_main_branch_takes_the_first_color_and_others_never_do() {
        let dag = dag(&[(50, &[1, 2]), (49, &[4]), (30, &[3]), (20, &[4]), (10, &[])]);
        let roles = dag.roles(&[0], &[]);
        let order = sort(&dag, SortMode::Standard);
        let layout = layout(&dag, order, &roles, LayoutOptions::default(), 8);
        for row in 0..layout.len() {
            let node = layout.node(row);
            let color = layout.row(row).color;
            if roles[node as usize] == Role::Trunk {
                assert_eq!(color, 0, "commit {node} of the main branch");
            } else {
                assert_ne!(color, 0, "side commit {node}");
            }
        }
    }

    #[test]
    fn the_main_branch_keeps_the_first_column_below_newer_branches() {
        // 0 → 1 a feature on 4, newer than the main branch 2 → 3 → 4 → 5.
        let dag = dag(&[
            (90, &[1]),
            (80, &[4]),
            (70, &[3]),
            (60, &[4]),
            (50, &[5]),
            (40, &[]),
        ]);
        let order = sort(&dag, SortMode::Standard);
        assert_eq!(order, vec![0, 1, 2, 3, 4, 5]);
        let layout = layout(
            &dag,
            order,
            &dag.roles(&[2], &[0]),
            LayoutOptions::default(),
            8,
        );
        let lanes: Vec<u16> = (0..6).map(|row| layout.row(row).lane).collect();
        assert_eq!(lanes, [1, 1, 0, 0, 0, 0]);
        let feature = layout.row(0).color;
        let colors: Vec<u16> = (0..6).map(|row| layout.row(row).color).collect();
        assert_eq!(colors, [feature, feature, 0, 0, 0, 0]);
    }

    #[test]
    fn merging_the_main_branch_draws_a_line_straight_to_it() {
        // The main branch 0 → 2 → 4, and 1 → 3 beside it, where 1 merges 2 of the main
        // branch.
        let dag = dag(&[(90, &[2]), (80, &[3, 2]), (70, &[4]), (60, &[4]), (50, &[])]);
        let order = sort(&dag, SortMode::Date);
        assert_eq!(order, vec![0, 1, 2, 3, 4]);
        let layout = layout(
            &dag,
            order,
            &dag.roles(&[0], &[]),
            LayoutOptions::default(),
            8,
        );
        let out: Vec<_> = layout
            .elements(1)
            .iter()
            .filter(|element| element.kind == ElementKind::OutOfNode)
            .map(|element| (element.top, element.bottom))
            .collect();
        assert_eq!(out, [(1, 1), (1, 0)]);
        assert_eq!(layout.width(0..layout.len()), 2);
    }

    #[test]
    fn branches_from_one_commit_share_the_line_to_it() {
        // Twenty branches of one commit each, all from the tip of the main branch.
        let nodes: Vec<(i64, &[u32])> = (0..20)
            .map(|index| (100 - index, &[20u32] as &[u32]))
            .chain([(0, &[] as &[u32])])
            .collect();
        let dag = dag(&nodes);
        let order = sort(&dag, SortMode::Standard);
        let layout = layout(
            &dag,
            order,
            &dag.roles(&[20], &[]),
            LayoutOptions::default(),
            8,
        );
        assert_eq!(layout.width(0..layout.len()), 3);
        for row in 1..20 {
            assert_ne!(layout.row(row).color, layout.row(row - 1).color);
        }
    }

    #[test]
    fn a_branch_keeps_its_color_as_it_grows() {
        let color_of_tip = |commits: u32| {
            // A main branch of two commits, and `commits` commits from the first of them.
            let mut dag = Dag::with_capacity(commits as usize + 2);
            dag.push(1, 0, []);
            dag.push(2, 1, [0]);
            for index in 0..commits {
                let parent = if index == 0 { 0 } else { index + 1 };
                dag.push(10 + index as i64, 40 + index * 3, [parent]);
            }
            let order = sort(&dag, SortMode::Standard);
            let roles = dag.roles(&[1], &[]);
            layout(&dag, order, &roles, LayoutOptions::default(), 8)
                .row(0)
                .color
        };
        assert_eq!(color_of_tip(1), color_of_tip(2));
        assert_eq!(color_of_tip(1), color_of_tip(9));
    }

    /// Follows every edge of `layout` down from its commit and checks that it ends at the
    /// parent it stands for, and that nothing is drawn over anything else.
    fn assert_edges_lead_to_parents(dag: &Dag, layout: &Layout) {
        use ElementKind::*;
        for row in 0..layout.len() {
            let node_lane = layout.row(row).lane;
            let mut tops = Vec::new();
            for element in layout.elements(row) {
                assert!(element.top < layout.row(row).width);
                assert!(element.bottom < layout.row(row).width);
                match element.kind {
                    Through => {
                        assert_eq!(element.top, element.bottom, "lanes run straight down");
                        assert_ne!(element.top, node_lane, "row {row}: through the commit");
                    }
                    ArrowUp | ArrowDown => assert_ne!(element.top, node_lane),
                    IntoNode | OutOfNode => {}
                }
                if matches!(element.kind, Through | IntoNode | ArrowDown) {
                    assert!(!tops.contains(&element.top), "row {row}: lanes overlap");
                    tops.push(element.top);
                }
            }
            let mut reached: Vec<u32> = layout
                .elements(row)
                .iter()
                .filter(|element| element.kind == OutOfNode)
                .map(|element| {
                    let column = element.bottom;
                    let mut below = row + 1;
                    loop {
                        let next = layout
                            .elements(below)
                            .iter()
                            .find(|next| {
                                next.top == column
                                    && matches!(next.kind, Through | IntoNode | ArrowDown)
                            })
                            .unwrap_or_else(|| panic!("the lane from row {row} breaks off"));
                        match next.kind {
                            IntoNode => return layout.node(below),
                            ArrowDown => return layout.node(next.target as usize),
                            _ => below += 1,
                        }
                    }
                })
                .collect();
            reached.sort_unstable();
            let mut parents = dag.parents(layout.node(row)).to_vec();
            parents.sort_unstable();
            parents.dedup();
            assert_eq!(reached, parents, "row {row}");
        }
    }

    #[test]
    fn edges_lead_to_their_parents_in_any_history() {
        // A small generator of its own keeps every run the same.
        let mut state = 0x2545_f491_u32;
        let mut random = move |below: u32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state % below
        };
        for _ in 0..400 {
            let count = 2 + random(90);
            let mut dag = Dag::with_capacity(count as usize);
            for node in 0..count {
                let older = count - node - 1;
                let mut parents: Vec<u32> = Vec::new();
                let wanted = match random(10) {
                    0 => 0,
                    1..=6 => 1,
                    7 | 8 => 2,
                    _ => 3,
                };
                for _ in 0..wanted.min(older) {
                    let reach = if random(4) == 0 { older } else { older.min(5) };
                    let parent = node + 1 + random(reach);
                    if !parents.contains(&parent) {
                        parents.push(parent);
                    }
                }
                dag.push(
                    (count - node) as i64 * 10 + random(40) as i64,
                    random(1000),
                    parents,
                );
            }
            let roles = dag.roles(&[random(count)], &[random(count)]);
            for mode in [SortMode::Standard, SortMode::Date] {
                for (long_edge, stub) in [(0, 1), (4, 1), (7, 2), (30, 1)] {
                    let options = LayoutOptions { long_edge, stub };
                    let layout = layout(&dag, sort(&dag, mode), &roles, options, 8);
                    assert_edges_lead_to_parents(&dag, &layout);
                    let lines = Lines::new(&dag, layout.order(), |node| roles[node as usize]);
                    let mut seen: Vec<Option<Row>> = vec![None; lines.tops.len()];
                    for row in 0..layout.len() {
                        let node = layout.node(row) as usize;
                        let drawn = layout.row(row);
                        match roles[node] {
                            Role::Trunk => assert_eq!((drawn.lane, drawn.color), (0, 0)),
                            _ => assert_ne!(drawn.color, 0),
                        }
                        let line = &mut seen[lines.of[node] as usize];
                        if let Some(above) = line {
                            assert_eq!(above.color, drawn.color);
                            if long_edge == 0 {
                                assert_eq!(above.lane, drawn.lane, "row {row}");
                            }
                        }
                        *line = Some(drawn);
                    }
                }
            }
        }
    }

    #[test]
    fn simplify_links_kept_commits_through_hidden_ones() {
        let dag = merge_graph();
        // Keep the merge (0), the base (2) and the root (4).
        let keep = [true, false, true, false, true];
        let (simple, old) = dag.simplify(&keep);
        assert_eq!(simple.len(), 3);
        let new_of = |node: u32| old.iter().position(|o| *o == node).unwrap() as u32;
        assert_eq!(simple.parents(new_of(0)), &[new_of(2)]);
        assert_eq!(simple.parents(new_of(2)), &[new_of(4)]);
        assert!(simple.parents(new_of(4)).is_empty());
        assert_topological(&simple, &sort(&simple, SortMode::Standard));
    }

    #[test]
    fn counts_commits_ahead_and_behind() {
        let dag = merge_graph();
        let rank = ranks(&sort(&dag, SortMode::Standard));
        assert_eq!(dag.ahead_behind(&rank, 1, 3), (1, 1));
        assert_eq!(dag.ahead_behind(&rank, 0, 2), (3, 0));
        assert_eq!(dag.ahead_behind(&rank, 2, 0), (0, 3));
        assert_eq!(dag.ahead_behind(&rank, 4, 4), (0, 0));

        // A long shared history below a short divergence is not walked to the end.
        let mut long = Dag::with_capacity(1003);
        long.push(10_000, 0, [2]);
        long.push(10_001, 1, [2]);
        for index in 2..1002u32 {
            long.push(10_000 - index as i64, index, [index + 1]);
        }
        long.push(0, 1002, []);
        let rank = ranks(&sort(&long, SortMode::Standard));
        assert_eq!(long.ahead_behind(&rank, 0, 1), (1, 1));
    }

    #[test]
    fn children_reverse_the_parent_links() {
        let dag = merge_graph();
        let children = Children::of(&dag);
        assert_eq!(children.of_node(2), &[1, 3]);
        assert_eq!(children.of_node(0), &[] as &[u32]);
        assert_eq!(
            children.descendants(3),
            vec![true, false, false, true, false]
        );
        assert_eq!(children.descendants(4), vec![true; 5]);
    }

    #[test]
    fn reachable_and_first_parent_chains() {
        let dag = merge_graph();
        assert_eq!(dag.reachable(&[3]), vec![false, false, true, true, true]);
        assert_eq!(
            dag.first_parent_chains(&[0]),
            vec![true, true, true, false, true]
        );
    }
}
