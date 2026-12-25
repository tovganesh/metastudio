//! Which intermediate integrals a kernel computes, and how.

use std::collections::{BTreeMap, BTreeSet};

/// The integral (e0|f0)ᵐ, with powers of x, y and z on each side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Node {
    pub e: [usize; 3],
    pub f: [usize; 3],
    /// Auxiliary order.
    pub m: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Bra,
    Ket,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Bra => Self::Ket,
            Self::Ket => Self::Bra,
        }
    }
}

impl Node {
    fn total(&self) -> usize {
        self.e.iter().chain(&self.f).sum()
    }

    pub fn is_base(&self) -> bool {
        self.total() == 0
    }

    pub fn power(&self, side: Side, axis: usize) -> usize {
        match side {
            Side::Bra => self.e[axis],
            Side::Ket => self.f[axis],
        }
    }

    pub fn lower(mut self, side: Side, axis: usize) -> Self {
        match side {
            Side::Bra => self.e[axis] -= 1,
            Side::Ket => self.f[axis] -= 1,
        }
        self
    }

    pub fn raised_order(mut self) -> Self {
        self.m += 1;
        self
    }

    /// The integrals this one is computed from when the power on `side` along `axis` is the last
    /// one to be raised.
    fn sources(self, side: Side, axis: usize) -> Vec<Self> {
        let lower = self.lower(side, axis);
        let mut sources = vec![lower, lower.raised_order()];
        if lower.power(side, axis) > 0 {
            let lowest = lower.lower(side, axis);
            sources.extend([lowest, lowest.raised_order()]);
        }
        if lower.power(side.other(), axis) > 0 {
            sources.push(lower.lower(side.other(), axis).raised_order());
        }
        sources
    }
}

/// Powers of x, y and z in the order xx, xy, xz, yy, yz, zz.
pub fn cartesian(l: usize) -> Vec<[usize; 3]> {
    (0..=l)
        .rev()
        .flat_map(|x| (0..=l - x).rev().map(move |y| [x, y, l - x - y]))
        .collect()
}

/// For every integral that `targets` need, the power to raise last.
///
/// Works down from the highest angular momentum. Each integral takes the route that adds the
/// fewest integrals to those already needed, and among these the one with the fewest terms.
pub fn plan(targets: &[Node]) -> BTreeMap<Node, (Side, usize)> {
    let mut needed: BTreeSet<Node> = targets.iter().copied().collect();
    let mut steps = BTreeMap::new();
    let highest = targets.iter().map(Node::total).max().unwrap_or(0);
    for total in (1..=highest).rev() {
        let level: Vec<Node> = needed
            .iter()
            .copied()
            .filter(|n| n.total() == total)
            .collect();
        for node in level {
            let routes = [Side::Bra, Side::Ket]
                .into_iter()
                .flat_map(|side| (0..3).map(move |axis| (side, axis)))
                .filter(|&(side, axis)| node.power(side, axis) > 0);
            let best = routes
                .min_by_key(|&(side, axis)| {
                    let sources = node.sources(side, axis);
                    let new = sources.iter().filter(|s| !needed.contains(s)).count();
                    (new, sources.len())
                })
                .expect("an integral above (00|00) has a power to lower");
            needed.extend(node.sources(best.0, best.1));
            steps.insert(node, best);
        }
    }
    steps
}
