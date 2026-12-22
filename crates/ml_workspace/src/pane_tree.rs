// SPDX-License-Identifier: AGPL-3.0-only
//
// Derived from warp-terminal app/src/pane_group/tree.rs (commit 5bb7bcc6a, AGPL-3.0): the tree
// of split panes, its split, remove and resize rules, and the search for the panes in a
// direction. Trimmed to plain data (no views, hidden panes or drag and drop of panes) so a
// tab can save it, and generic over what a pane holds.

//! The split panes of a tab (M9 step 9): a tree of rows and columns whose leaves are the
//! panes. A branch's children share its space by their `flex`; a divider sits between each
//! two of them.

use serde::{Deserialize, Serialize};

/// A new pane's share of its branch, as Warp's.
pub const DEFAULT_FLEX: f32 = 1.0;

fn default_flex() -> f32 {
    DEFAULT_FLEX
}

/// How a branch lays out its children: side by side (`Row`) or one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Row,
    Column,
}

/// Where a new pane goes, or where the focus moves, from a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Row,
            Self::Up | Self::Down => Axis::Column,
        }
    }

    /// Left or up: before the pane in its branch.
    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

/// A pane, or panes split along an axis. Saved as the pane itself, or
/// `{"axis": "row", "nodes": [{"flex": 1.0, "pane": …}, …]}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PaneNode<T> {
    Leaf(T),
    Branch(PaneBranch<T>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneBranch<T> {
    pub axis: Axis,
    pub nodes: Vec<PaneChild<T>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneChild<T> {
    #[serde(default = "default_flex")]
    pub flex: f32,
    pub pane: PaneNode<T>,
}

/// The divider after child `index` of a branch, the branch counted depth first (a branch
/// before its children) from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DividerId {
    pub branch: usize,
    pub index: usize,
}

/// Warp's `FindPaneByDirectionResult`.
enum Search<'a, T> {
    Missing,
    /// The pane is in this subtree, with nothing beside it in the direction (yet).
    Located,
    Neighbours(Vec<&'a T>),
}

impl<T> PaneNode<T> {
    pub fn is_split(&self) -> bool {
        matches!(self, Self::Branch(_))
    }

    /// The panes from left to right and top to bottom.
    pub fn leaves(&self) -> Vec<&T> {
        let mut leaves = Vec::new();
        self.collect_leaves(&mut leaves);
        leaves
    }

    fn collect_leaves<'a>(&'a self, leaves: &mut Vec<&'a T>) {
        match self {
            Self::Leaf(pane) => leaves.push(pane),
            Self::Branch(branch) => {
                for child in &branch.nodes {
                    child.pane.collect_leaves(leaves);
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Branch(branch) => branch.nodes.iter().map(|child| child.pane.len()).sum(),
        }
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// The same layout holding `f` of each pane.
    pub fn map<U>(&self, f: &mut impl FnMut(&T) -> U) -> PaneNode<U> {
        match self {
            Self::Leaf(pane) => PaneNode::Leaf(f(pane)),
            Self::Branch(branch) => PaneNode::Branch(PaneBranch {
                axis: branch.axis,
                nodes: branch
                    .nodes
                    .iter()
                    .map(|child| PaneChild {
                        flex: child.flex,
                        pane: child.pane.map(f),
                    })
                    .collect(),
            }),
        }
    }

    /// The branches depth first, a branch before its children.
    pub fn branches(&self) -> Vec<&PaneBranch<T>> {
        let mut branches = Vec::new();
        self.collect_branches(&mut branches);
        branches
    }

    fn collect_branches<'a>(&'a self, branches: &mut Vec<&'a PaneBranch<T>>) {
        if let Self::Branch(branch) = self {
            branches.push(branch);
            for child in &branch.nodes {
                child.pane.collect_branches(branches);
            }
        }
    }

    fn branch_mut(&mut self, index: usize) -> Option<&mut PaneBranch<T>> {
        let mut count = 0;
        self.find_branch_mut(index, &mut count)
    }

    fn find_branch_mut(&mut self, index: usize, count: &mut usize) -> Option<&mut PaneBranch<T>> {
        let Self::Branch(branch) = self else {
            return None;
        };
        if *count == index {
            return Some(branch);
        }
        *count += 1;
        branch
            .nodes
            .iter_mut()
            .find_map(|child| child.pane.find_branch_mut(index, count))
    }

    /// Every child's flex, branch by branch in the order of [`Self::branches`].
    pub fn flexes(&self) -> Vec<f32> {
        self.branches()
            .into_iter()
            .flat_map(|branch| branch.nodes.iter().map(|child| child.flex))
            .collect()
    }

    /// Takes the flexes [`Self::flexes`] gave for a layout of this shape; false (and nothing
    /// changed) for another shape.
    pub fn set_flexes(&mut self, flexes: &[f32]) -> bool {
        let shape: Vec<usize> = self
            .branches()
            .into_iter()
            .map(|branch| branch.nodes.len())
            .collect();
        if shape.iter().sum::<usize>() != flexes.len()
            || flexes.iter().any(|flex| !flex.is_finite() || *flex <= 0.)
        {
            return false;
        }
        let mut rest = flexes;
        for (index, count) in shape.into_iter().enumerate() {
            let (these, others) = rest.split_at(count);
            if let Some(branch) = self.branch_mut(index) {
                for (child, flex) in branch.nodes.iter_mut().zip(these) {
                    child.flex = *flex;
                }
            }
            rest = others;
        }
        true
    }

    /// Moves a divider by `delta` pixels, given the sizes of the two children beside it along
    /// the branch's axis (Warp's `adjust_pane_size`): neither may become smaller than
    /// `minimum`. False when nothing changed.
    pub fn resize(
        &mut self,
        divider: DividerId,
        sizes: (f32, f32),
        delta: f32,
        minimum: f32,
    ) -> bool {
        let Some(branch) = self.branch_mut(divider.branch) else {
            return false;
        };
        let index = divider.index;
        if index + 1 >= branch.nodes.len() {
            return false;
        }
        let (first, second) = sizes;
        // Omit noise in dragging.
        if first + delta < minimum || second - delta < minimum || delta.abs() < f32::EPSILON {
            return false;
        }
        let total = branch.nodes[index].flex + branch.nodes[index + 1].flex;
        let flex = ((first + delta) / (first + second) * total).clamp(0., total);
        branch.nodes[index].flex = flex;
        branch.nodes[index + 1].flex = total - flex;
        true
    }

    /// The children of the divider's branch share it evenly again (a double click on the
    /// divider).
    pub fn reset(&mut self, divider: DividerId) -> bool {
        let Some(branch) = self.branch_mut(divider.branch) else {
            return false;
        };
        for child in &mut branch.nodes {
            child.flex = DEFAULT_FLEX;
        }
        true
    }

    /// The panes `keep` holds on to, the layout closing around the others; `None` when none
    /// is left.
    pub fn retain(self, keep: &mut impl FnMut(&T) -> bool) -> Option<Self> {
        match self {
            Self::Leaf(pane) => keep(&pane).then_some(Self::Leaf(pane)),
            Self::Branch(branch) => {
                let axis = branch.axis;
                let nodes: Vec<PaneChild<T>> = branch
                    .nodes
                    .into_iter()
                    .filter_map(|child| {
                        Some(PaneChild {
                            flex: child.flex,
                            pane: child.pane.retain(keep)?,
                        })
                    })
                    .collect();
                Self::from_nodes(axis, nodes)
            }
        }
    }

    /// A branch of these children, merging children split along the same axis; a lone child
    /// stands for itself.
    fn from_nodes(axis: Axis, nodes: Vec<PaneChild<T>>) -> Option<Self> {
        let mut merged = Vec::with_capacity(nodes.len());
        for child in nodes {
            match child.pane {
                Self::Branch(inner) if inner.axis == axis => {
                    let total: f32 = inner.nodes.iter().map(|inner| inner.flex).sum();
                    for inner in inner.nodes {
                        merged.push(PaneChild {
                            flex: child.flex * inner.flex / total,
                            pane: inner.pane,
                        });
                    }
                }
                pane => merged.push(PaneChild {
                    flex: child.flex,
                    pane,
                }),
            }
        }
        match merged.len() {
            0 => None,
            1 => merged.pop().map(|child| child.pane),
            _ => Some(Self::Branch(PaneBranch {
                axis,
                nodes: merged,
            })),
        }
    }
}

impl<T: PartialEq> PaneNode<T> {
    pub fn contains(&self, pane: &T) -> bool {
        match self {
            Self::Leaf(leaf) => leaf == pane,
            Self::Branch(branch) => branch.nodes.iter().any(|child| child.pane.contains(pane)),
        }
    }

    /// The pane's place in [`Self::leaves`].
    pub fn position(&self, pane: &T) -> Option<usize> {
        self.leaves().into_iter().position(|leaf| leaf == pane)
    }

    /// Puts `new` beside `target` in the direction (Warp's `split`): into `target`'s branch
    /// when that is split along the same axis, else `target` becomes a branch of the two.
    /// The two share `target`'s space. False when `target` isn't a pane here.
    pub fn split(&mut self, target: &T, new: T, direction: Direction) -> bool {
        let mut new = Some(new);
        self.split_with(target, &mut new, direction)
    }

    fn split_with(&mut self, target: &T, new: &mut Option<T>, direction: Direction) -> bool {
        match self {
            Self::Leaf(leaf) if leaf == target => {
                let Some(new) = new.take() else {
                    return false;
                };
                let axis = direction.axis();
                let old = std::mem::replace(
                    self,
                    Self::Branch(PaneBranch {
                        axis,
                        nodes: Vec::new(),
                    }),
                );
                let (first, second) = if direction.before() {
                    (Self::Leaf(new), old)
                } else {
                    (old, Self::Leaf(new))
                };
                *self = Self::Branch(PaneBranch {
                    axis,
                    nodes: vec![
                        PaneChild {
                            flex: DEFAULT_FLEX,
                            pane: first,
                        },
                        PaneChild {
                            flex: DEFAULT_FLEX,
                            pane: second,
                        },
                    ],
                });
                true
            }
            Self::Leaf(_) => false,
            Self::Branch(branch) => {
                for index in 0..branch.nodes.len() {
                    let is_target =
                        matches!(&branch.nodes[index].pane, Self::Leaf(leaf) if leaf == target);
                    if is_target && direction.axis() == branch.axis {
                        let Some(new) = new.take() else {
                            return false;
                        };
                        // The new pane takes half of the target's share (Warp gives it a
                        // default share, which is uneven once a divider was moved).
                        let half = branch.nodes[index].flex / 2.;
                        branch.nodes[index].flex = half;
                        let at = if direction.before() { index } else { index + 1 };
                        branch.nodes.insert(
                            at,
                            PaneChild {
                                flex: half,
                                pane: Self::Leaf(new),
                            },
                        );
                        return true;
                    }
                    if branch.nodes[index].pane.split_with(target, new, direction) {
                        return true;
                    }
                }
                false
            }
        }
    }

    /// Takes a pane out (Warp's `remove`): the neighbour that takes its place gets its space,
    /// and a branch left with one child becomes that child. False for the last pane or one
    /// that isn't here.
    pub fn remove(&mut self, target: &T) -> bool {
        let Self::Branch(branch) = self else {
            return false;
        };
        for index in 0..branch.nodes.len() {
            if matches!(&branch.nodes[index].pane, Self::Leaf(leaf) if leaf == target) {
                let removed = branch.nodes.remove(index);
                let heir = index.min(branch.nodes.len() - 1);
                branch.nodes[heir].flex += removed.flex;
                if branch.nodes.len() == 1
                    && let Some(only) = branch.nodes.pop()
                {
                    *self = only.pane;
                }
                return true;
            }
            if branch.nodes[index].pane.remove(target) {
                // A child branch that became a branch along this axis joins this one.
                let axis = branch.axis;
                let nodes = std::mem::take(&mut branch.nodes);
                if let Some(node) = Self::from_nodes(axis, nodes) {
                    *self = node;
                }
                return true;
            }
        }
        false
    }

    /// The pane that gets `target`'s place when it is removed, where the focus goes: the
    /// nearest pane of the child after it, or before it when it is the last.
    pub fn heir(&self, target: &T) -> Option<&T> {
        let Self::Branch(branch) = self else {
            return None;
        };
        for (index, child) in branch.nodes.iter().enumerate() {
            if matches!(&child.pane, Self::Leaf(leaf) if leaf == target) {
                return if let Some(next) = branch.nodes.get(index + 1) {
                    next.pane.leaves().first().copied()
                } else {
                    index
                        .checked_sub(1)
                        .and_then(|previous| branch.nodes[previous].pane.leaves().last().copied())
                };
            }
            if let Some(heir) = child.pane.heir(target) {
                return Some(heir);
            }
        }
        None
    }

    /// Puts `new` where `old` is.
    pub fn replace(&mut self, old: &T, new: T) -> bool {
        let mut new = Some(new);
        self.replace_with(old, &mut new)
    }

    fn replace_with(&mut self, old: &T, new: &mut Option<T>) -> bool {
        match self {
            Self::Leaf(leaf) if leaf == old => match new.take() {
                Some(new) => {
                    *leaf = new;
                    true
                }
                None => false,
            },
            Self::Leaf(_) => false,
            Self::Branch(branch) => branch
                .nodes
                .iter_mut()
                .any(|child| child.pane.replace_with(old, new)),
        }
    }

    /// The panes touching `pane`'s side in the direction (Warp's `panes_by_direction`
    /// before it looks at where they are on screen): several when that side is split
    /// across; none at the edge.
    pub fn neighbours(&self, pane: &T, direction: Direction) -> Vec<&T> {
        match self.find(pane, direction) {
            Search::Neighbours(panes) => panes,
            Search::Missing | Search::Located => Vec::new(),
        }
    }

    fn find(&self, pane: &T, direction: Direction) -> Search<'_, T> {
        match self {
            Self::Leaf(leaf) if leaf == pane => Search::Located,
            Self::Leaf(_) => Search::Missing,
            Self::Branch(branch) => {
                for (index, child) in branch.nodes.iter().enumerate() {
                    match child.pane.find(pane, direction) {
                        Search::Missing => {}
                        Search::Neighbours(panes) => return Search::Neighbours(panes),
                        Search::Located => {
                            // Across this branch's axis: a parent branch decides.
                            if direction.axis() != branch.axis {
                                return Search::Located;
                            }
                            let next = if direction.before() {
                                index.checked_sub(1)
                            } else {
                                Some(index + 1).filter(|next| *next < branch.nodes.len())
                            };
                            return match next {
                                Some(next) => {
                                    Search::Neighbours(branch.nodes[next].pane.first_in(direction))
                                }
                                None => Search::Located,
                            };
                        }
                    }
                }
                Search::Missing
            }
        }
    }

    /// The panes of this subtree on the side one comes in from, moving in the direction.
    fn first_in(&self, direction: Direction) -> Vec<&T> {
        match self {
            Self::Leaf(leaf) => vec![leaf],
            Self::Branch(branch) if branch.axis == direction.axis() => {
                let child = if direction.before() {
                    branch.nodes.last()
                } else {
                    branch.nodes.first()
                };
                child.map_or_else(Vec::new, |child| child.pane.first_in(direction))
            }
            Self::Branch(branch) => branch
                .nodes
                .iter()
                .flat_map(|child| child.pane.first_in(direction))
                .collect(),
        }
    }
}

#[cfg(test)]
#[path = "pane_tree_tests.rs"]
mod tests;
