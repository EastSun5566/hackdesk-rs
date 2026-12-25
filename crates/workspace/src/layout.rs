//! How the panes are arranged: a tree of splits whose leaves are panes. Sizes are percentages of
//! their split, in child order. A port of HackDesk's `pane-layout.ts`.

use crate::PaneId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// No pane gets smaller than this percentage of its split.
const MIN_SIZE: f64 = 10.;
const EPSILON: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Orientation {
    /// Side by side.
    Horizontal,
    /// One above the other.
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    fn orientation(self) -> Orientation {
        match self {
            Self::Left | Self::Right => Orientation::Horizontal,
            Self::Up | Self::Down => Orientation::Vertical,
        }
    }

    /// Whether a pane placed in this direction comes first.
    fn is_before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Node {
    Pane { pane: PaneId },
    Split { id: u64, orientation: Orientation, children: Vec<Node>, sizes: Vec<f64> },
}

/// A pane's rectangle within a unit square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub pane: PaneId,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Node {
    pub fn pane(pane: PaneId) -> Self {
        Self::Pane { pane }
    }

    /// Panes in reading order: left to right, top to bottom.
    pub fn panes(&self) -> Vec<PaneId> {
        match self {
            Self::Pane { pane } => vec![*pane],
            Self::Split { children, .. } => children.iter().flat_map(Self::panes).collect(),
        }
    }

    /// Panes at the top edge, so their tab bars line up with the title bar.
    pub fn top_row(&self) -> Vec<PaneId> {
        match self {
            Self::Pane { pane } => vec![*pane],
            Self::Split { orientation: Orientation::Horizontal, children, .. } => {
                children.iter().flat_map(Self::top_row).collect()
            }
            Self::Split { children, .. } => children[0].top_row(),
        }
    }

    /// The pane in the top right corner, where Linux and Windows put the window controls.
    pub fn trailing(&self) -> PaneId {
        *self.top_row().last().expect("a layout holds a pane")
    }

    /// Splits the pane `beside`: `new` goes next to it. In a split that already runs the same way,
    /// `new` joins that split and takes half of its neighbour's space.
    pub fn split_pane(self, beside: PaneId, new: PaneId, direction: Direction, ids: &mut u64) -> Self {
        let run = direction.orientation();
        match self {
            Self::Pane { pane } if pane == beside => {
                let mut pair = vec![self, Self::pane(new)];
                if direction.is_before() {
                    pair.reverse();
                }
                split(next(ids), run, pair, vec![50., 50.])
            }
            Self::Pane { .. } => self,
            Self::Split { id, orientation, mut children, mut sizes } => {
                let at = children.iter().position(|c| *c == Self::pane(beside));
                if let Some(at) = at.filter(|_| orientation == run) {
                    let half = sizes[at] / 2.;
                    let to = if direction.is_before() { at } else { at + 1 };
                    children.insert(to, Self::pane(new));
                    sizes[at] = half;
                    sizes.insert(to, half);
                    let sizes = normalize_sizes(&sizes, children.len());
                    return Self::Split { id, orientation, children, sizes };
                }
                let children =
                    children.into_iter().map(|c| c.split_pane(beside, new, direction, ids)).collect();
                split(id, orientation, children, sizes)
            }
        }
    }

    /// Puts a new pane along an outer edge of the whole layout.
    pub fn split_edge(self, new: PaneId, direction: Direction, ids: &mut u64) -> Self {
        let share = if matches!(self, Self::Pane { .. }) { 50. } else { 35. };
        let (mut pair, mut sizes) = (vec![self, Self::pane(new)], vec![100. - share, share]);
        if direction.is_before() {
            pair.reverse();
            sizes.reverse();
        }
        split(next(ids), direction.orientation(), pair, sizes)
    }

    /// Removes a pane; its space goes to the rest of its split, and a split left with one child
    /// gives way to it.
    fn remove(self, gone: PaneId) -> Option<Self> {
        match self {
            Self::Pane { pane } => (pane != gone).then_some(self),
            Self::Split { id, orientation, children, sizes } => {
                let (children, sizes): (Vec<_>, Vec<_>) = children
                    .into_iter()
                    .zip(sizes)
                    .filter_map(|(child, size)| Some((child.remove(gone)?, size)))
                    .unzip();
                (!children.is_empty()).then(|| split(id, orientation, children, sizes))
            }
        }
    }

    /// Sets the sizes of the split `split_id`.
    pub fn resize(&mut self, split_id: u64, new: &[f64]) {
        if let Self::Split { id, children, sizes, .. } = self {
            if *id == split_id {
                *sizes = normalize_sizes(new, children.len());
            } else {
                children.iter_mut().for_each(|c| c.resize(split_id, new));
            }
        }
    }

    /// Gives the children of every split the same size, or only those of `split_id`.
    pub fn equalize(&mut self, split_id: Option<u64>) {
        if let Self::Split { id, children, sizes, .. } = self {
            if split_id.is_none_or(|wanted| wanted == *id) {
                *sizes = equal_sizes(children.len());
            }
            children.iter_mut().for_each(|c| c.equalize(split_id));
        }
    }

    /// Makes the tree hold exactly `panes`: others go, and new ones join its end.
    pub fn reconcile(self, panes: &[PaneId], ids: &mut u64) -> Self {
        let mut layout = Some(self);
        for pane in layout.iter().flat_map(Self::panes).collect::<Vec<_>>() {
            if !panes.contains(&pane) {
                layout = layout.and_then(|l| l.remove(pane));
            }
        }
        for &pane in panes {
            layout = Some(match layout {
                None => Self::pane(pane),
                Some(l) if l.panes().contains(&pane) => l,
                Some(l) => {
                    let last = *l.panes().last().expect("a layout holds a pane");
                    l.split_pane(last, pane, Direction::Right, ids)
                }
            });
        }
        layout.expect("a workspace has a pane")
    }

    /// Checks a tree read from disk: `None` unless each pane and each split appears once.
    pub fn checked(self) -> Option<Self> {
        fn check(
            node: Node,
            depth: usize,
            panes: &mut HashSet<PaneId>,
            ids: &mut HashSet<u64>,
        ) -> Option<Node> {
            if depth > 8 {
                return None;
            }
            match node {
                Node::Pane { pane } => panes.insert(pane).then_some(node),
                Node::Split { id, orientation, children, sizes } => {
                    if children.is_empty() || !ids.insert(id) {
                        return None;
                    }
                    let children: Vec<_> = children
                        .into_iter()
                        .map(|c| check(c, depth + 1, panes, ids))
                        .collect::<Option<_>>()?;
                    let sizes = normalize_sizes(&sizes, children.len());
                    Some(split(id, orientation, children, sizes))
                }
            }
        }
        check(self, 0, &mut HashSet::new(), &mut HashSet::new())
    }

    /// The largest id in the tree.
    pub(crate) fn max_id(&self) -> u64 {
        match self {
            Self::Pane { pane } => pane.0,
            Self::Split { id, children, .. } => children.iter().map(Self::max_id).max().unwrap_or(0).max(*id),
        }
    }

    pub fn rects(&self) -> Vec<Rect> {
        fn walk(node: &Node, (x, y, width, height): (f64, f64, f64, f64), out: &mut Vec<Rect>) {
            match node {
                Node::Pane { pane } => out.push(Rect { pane: *pane, x, y, width, height }),
                Node::Split { orientation, children, sizes, .. } => {
                    let mut offset = 0.;
                    for (child, size) in children.iter().zip(sizes) {
                        let share = size / 100.;
                        let part = match orientation {
                            Orientation::Horizontal => (x + offset * width, y, width * share, height),
                            Orientation::Vertical => (x, y + offset * height, width, height * share),
                        };
                        walk(child, part, out);
                        offset += share;
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(self, (0., 0., 1., 1.), &mut out);
        out
    }

    /// The nearest pane in a direction that overlaps `from` across that direction.
    pub fn neighbour(&self, from: PaneId, direction: Direction) -> Option<PaneId> {
        let rects = self.rects();
        let from = *rects.iter().find(|r| r.pane == from)?;
        let mut found: Vec<(PaneId, f64, f64)> = rects
            .iter()
            .filter(|r| r.pane != from.pane)
            .filter_map(|r| {
                let gap = match direction {
                    Direction::Right => r.x - (from.x + from.width),
                    Direction::Left => from.x - (r.x + r.width),
                    Direction::Down => r.y - (from.y + from.height),
                    Direction::Up => from.y - (r.y + r.height),
                };
                let overlap = match direction.orientation() {
                    Orientation::Horizontal => (from.y + from.height).min(r.y + r.height) - from.y.max(r.y),
                    Orientation::Vertical => (from.x + from.width).min(r.x + r.width) - from.x.max(r.x),
                };
                (gap > -EPSILON && overlap > EPSILON).then_some((r.pane, gap, overlap))
            })
            .collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)));
        found.first().map(|f| f.0)
    }
}

fn next(ids: &mut u64) -> u64 {
    *ids += 1;
    *ids
}

fn equal_sizes(count: usize) -> Vec<f64> {
    vec![100. / count as f64; count]
}

/// Keeps children at [`MIN_SIZE`] and the total at 100. Unusable sizes become equal.
pub fn normalize_sizes(sizes: &[f64], count: usize) -> Vec<f64> {
    if count <= 1 {
        return vec![100.];
    }
    if count as f64 * MIN_SIZE >= 100.
        || sizes.len() != count
        || sizes.iter().any(|s| !s.is_finite() || *s <= 0.)
    {
        return equal_sizes(count);
    }
    // Scale first, so even sizes whose sum overflows stay usable.
    let largest = sizes.iter().copied().fold(0., f64::max);
    let weights: Vec<f64> = sizes.iter().map(|s| s / largest).collect();
    let mut normalized = vec![0.; count];
    let mut flexible: Vec<usize> = (0..count).collect();
    let mut remaining = 100.;
    while !flexible.is_empty() {
        let total: f64 = flexible.iter().map(|&i| weights[i]).sum();
        let share = |i: usize| weights[i] / total * remaining;
        let (small, rest): (Vec<_>, Vec<_>) = flexible.iter().partition(|&&i| share(i) < MIN_SIZE);
        if small.is_empty() {
            flexible.iter().for_each(|&i| normalized[i] = share(i));
            break;
        }
        // These keep the minimum; only the others share what is left.
        for &i in &small {
            normalized[i] = MIN_SIZE;
        }
        remaining -= MIN_SIZE * small.len() as f64;
        flexible = rest;
    }
    normalized
}

/// Makes a split. A child split that runs the same way is folded in, so the tree stays flat.
fn split(id: u64, orientation: Orientation, children: Vec<Node>, sizes: Vec<f64>) -> Node {
    let (mut flat, mut flat_sizes) = (Vec::new(), Vec::new());
    for (child, size) in children.into_iter().zip(sizes) {
        match child {
            Node::Split { orientation: o, children, sizes, .. } if o == orientation => {
                flat.extend(children);
                flat_sizes.extend(sizes.iter().map(|s| s / 100. * size));
            }
            child => {
                flat.push(child);
                flat_sizes.push(size);
            }
        }
    }
    if flat.len() == 1 {
        return flat.remove(0);
    }
    let sizes = normalize_sizes(&flat_sizes, flat.len());
    Node::Split { id, orientation, children: flat, sizes }
}
