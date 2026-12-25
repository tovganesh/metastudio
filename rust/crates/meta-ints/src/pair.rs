//! Pairs of shells, with everything about them that two-electron integrals use again and again.

use std::f64::consts::PI;
use std::ops::Range;

use meta_basis::{AngularKind, BasisSet, Shell, cart_scale};
use rayon::prelude::*;

use crate::engine::EriEngine;

/// The pairs of shells of a basis set that overlap.
///
/// Pairs are grouped by angular momentum, and within a class by number of primitives, so that
/// neighbours make good batches. Primitive pairs too small to matter are left out, and so are
/// pairs of shells with no others.
#[derive(Debug, Clone)]
pub struct ShellPairs {
    pairs: Vec<ShellPair>,
    primitives: Vec<PrimitivePair>,
    /// Exponents a and b of each primitive pair.
    exponents: Vec<[f64; 2]>,
    schwarz: Vec<f64>,
    kind: AngularKind,
}

#[derive(Debug, Clone)]
pub(crate) struct ShellPair {
    /// Places in the basis set; the first has the higher angular momentum.
    shells: (usize, usize),
    pub l: (u8, u8),
    /// A - B
    pub ab: [f64; 3],
    first: usize,
    count: usize,
}

/// Product of two primitives: another Gaussian, at `center`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PrimitivePair {
    /// Contraction coefficients times exp(-ab/(a+b) |A-B|²) times √2 π^(5/4) / (a+b). The factor
    /// of a two-electron integral is the product of two of these over √(p+q).
    pub factor: f64,
    /// a + b
    pub p: f64,
    pub center: [f64; 3],
    /// Center seen from A and from B.
    pub pa: [f64; 3],
    pub pb: [f64; 3],
}

/// Primitive pairs and their exponents a and b.
type Primitives = Vec<(PrimitivePair, [f64; 2])>;

impl ShellPairs {
    /// Pairs up the shells. Primitive pairs whose integrals are estimated to stay below
    /// `primitive_cutoff` are left out; 1e-14 keeps integrals correct to about 1e-12.
    pub fn new(basis: &BasisSet, primitive_cutoff: f64) -> Self {
        let shells = basis.shells();
        let found = (0..shells.len())
            .into_par_iter()
            .flat_map_iter(|i| {
                (0..=i).filter_map(move |j| {
                    let (a, b) = if shells[i].l >= shells[j].l {
                        (i, j)
                    } else {
                        (j, i)
                    };
                    pair_up(shells, a, b, primitive_cutoff)
                })
            })
            .collect();
        Self::from_found(found, basis)
    }

    /// Pairs each shell with a function that is 1 everywhere, so that integrals with these pairs
    /// are over three centers, or two. The second place of each pair means nothing.
    pub fn single(basis: &BasisSet, primitive_cutoff: f64) -> Self {
        let mut shells = basis.shells().to_vec();
        let one = shells.len();
        shells.push(Shell {
            atom: 0,
            l: 0,
            center: [0.0; 3],
            exps: vec![0.0],
            coefs: vec![1.0],
            offset: 0,
        });
        let found = (0..one)
            .filter_map(|i| pair_up(&shells, i, one, primitive_cutoff))
            .collect();
        Self::from_found(found, basis)
    }

    fn from_found(mut found: Vec<(ShellPair, Primitives)>, basis: &BasisSet) -> Self {
        found.sort_by_key(|(pair, _)| (pair.l, pair.count));

        let mut pairs = Vec::with_capacity(found.len());
        let (mut primitives, mut exponents) = (Vec::new(), Vec::new());
        for (mut pair, list) in found {
            pair.first = primitives.len();
            for (primitive, exponent) in list {
                primitives.push(primitive);
                exponents.push(exponent);
            }
            pairs.push(pair);
        }
        let mut all = Self {
            pairs,
            primitives,
            exponents,
            schwarz: Vec::new(),
            kind: basis.kind(),
        };
        all.schwarz = all.bounds(basis);
        all
    }

    /// √max|(ab|ab)| of each pair. No integral (ab|cd) is larger than the product of two.
    pub fn schwarz(&self) -> &[f64] {
        &self.schwarz
    }

    /// The two shells of pair `i`, as places in the basis set. The first has the higher angular
    /// momentum.
    pub fn pair(&self, i: usize) -> (usize, usize) {
        self.pairs[i].shells
    }

    /// Ranges of pairs with the same angular momenta and number of primitives, which make the
    /// best batches. The angular momentum does not decrease from one to the next.
    pub fn groups(&self) -> Vec<Range<usize>> {
        let mut groups = Vec::new();
        let mut start = 0;
        for group in self.pairs.chunk_by(|x, y| (x.l, x.count) == (y.l, y.count)) {
            groups.push(start..start + group.len());
            start += group.len();
        }
        groups
    }

    /// Number of primitive pairs of pair `i`.
    pub fn primitive_count(&self, i: usize) -> usize {
        self.pairs[i].count
    }

    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    pub(crate) fn kind(&self) -> AngularKind {
        self.kind
    }

    pub(crate) fn get(&self, i: u32) -> &ShellPair {
        &self.pairs[i as usize]
    }

    pub(crate) fn primitives(&self, pair: &ShellPair) -> &[PrimitivePair] {
        &self.primitives[pair.first..pair.first + pair.count]
    }

    /// The same pairs with one power more or less in their first or second function, as they
    /// appear in the derivative with respect to its center: with one more, 2α is included.
    ///
    /// The function with the higher angular momentum still comes first, so the two may change
    /// places. Pairs whose function has no power to lose stay as they are; they have no such
    /// term.
    pub(crate) fn derived(&self, side: usize, up: bool) -> Self {
        let mut derived = self.clone();
        derived.schwarz = Vec::new();
        for pair in &mut derived.pairs {
            let mut l = [pair.l.0, pair.l.1];
            if up {
                l[side] += 1;
            } else if l[side] > 0 {
                l[side] -= 1;
            }
            let range = pair.first..pair.first + pair.count;
            let swap = l[0] < l[1];
            if swap {
                l.swap(0, 1);
                pair.shells = (pair.shells.1, pair.shells.0);
                pair.ab = pair.ab.map(|x| -x);
            }
            pair.l = (l[0], l[1]);
            let primitives = derived.primitives[range.clone()].iter_mut();
            for (primitive, exponents) in primitives.zip(&mut derived.exponents[range]) {
                if up {
                    primitive.factor *= 2.0 * exponents[side];
                }
                if swap {
                    std::mem::swap(&mut primitive.pa, &mut primitive.pb);
                    exponents.swap(0, 1);
                }
            }
        }
        derived
    }

    fn bounds(&self, basis: &BasisSet) -> Vec<f64> {
        let mut batches = Vec::new();
        let mut start = 0;
        for class in self.pairs.chunk_by(|x, y| x.l == y.l) {
            let end = start + class.len();
            batches.extend((start..end).step_by(64).map(|i| i..end.min(i + 64)));
            start = end;
        }
        batches
            .into_par_iter()
            .flat_map_iter(|range| {
                let quartets: Vec<_> = range.map(|i| (i as u32, i as u32)).collect();
                let mut bounds = vec![0.0; quartets.len()];
                EriEngine::new(basis).batch(self, &quartets, &mut |i, block| {
                    let size = block.len().isqrt();
                    let largest = block
                        .iter()
                        .step_by(size + 1)
                        .fold(0.0, |m: f64, &x| m.max(x));
                    bounds[i] = largest.sqrt();
                });
                bounds
            })
            .collect()
    }
}

/// The pair of shells `a` and `b`, unless all of its primitives are negligible.
fn pair_up(shells: &[Shell], a: usize, b: usize, cutoff: f64) -> Option<(ShellPair, Primitives)> {
    let list = primitives(&shells[a], &shells[b], cutoff);
    (!list.is_empty()).then(|| {
        let pair = ShellPair {
            shells: (a, b),
            l: (shells[a].l, shells[b].l),
            ab: [0, 1, 2].map(|k| shells[a].center[k] - shells[b].center[k]),
            first: 0,
            count: list.len(),
        };
        (pair, list)
    })
}

fn primitives(a: &Shell, b: &Shell, cutoff: f64) -> Primitives {
    let distance_squared: f64 = (0..3).map(|k| (a.center[k] - b.center[k]).powi(2)).sum();
    let highest_scale = |l| cart_scale(l).iter().fold(1.0, |m: f64, &s| m.max(s));
    let scale = highest_scale(a.l) * highest_scale(b.l);
    let mut list = Vec::new();
    for (&exp_a, &coef_a) in a.exps.iter().zip(&a.coefs) {
        for (&exp_b, &coef_b) in b.exps.iter().zip(&b.coefs) {
            let p = exp_a + exp_b;
            let factor = coef_a
                * coef_b
                * (-exp_a * exp_b / p * distance_squared).exp()
                * 2.0_f64.sqrt()
                * PI.powf(1.25)
                / p;
            // √(ab|ab), taking r - A and r - B at a typical distance from the product's center.
            let spread = (f64::from(a.l + b.l + 1) / p).sqrt();
            let distance = distance_squared.sqrt();
            let powers = (exp_b / p * distance + spread).powi(i32::from(a.l))
                * (exp_a / p * distance + spread).powi(i32::from(b.l));
            let estimate = factor.abs() * scale * powers / (2.0 * p).sqrt().sqrt();
            if estimate < cutoff {
                continue;
            }
            let center = [0, 1, 2].map(|k| (exp_a * a.center[k] + exp_b * b.center[k]) / p);
            let pair = PrimitivePair {
                factor,
                p,
                center,
                // From A - B, so that it is exactly zero when the centers are the same.
                pa: [0, 1, 2].map(|k| exp_b / p * (b.center[k] - a.center[k])),
                pb: [0, 1, 2].map(|k| exp_a / p * (a.center[k] - b.center[k])),
            };
            list.push((pair, [exp_a, exp_b]));
        }
    }
    list
}
