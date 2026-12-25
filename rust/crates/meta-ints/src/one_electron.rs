//! One-electron integrals by the recurrences of Obara and Saika, J. Chem. Phys. 84, 3963 (1986),
//! doi:10.1063/1.450106.

use std::f64::consts::PI;
use std::sync::LazyLock;

use faer::{Mat, MatRef};
use meta_basis::{AngularKind, BasisSet, MAX_L, Shell, cart_scale, cart_to_sph, n_cart, n_sph};
use meta_mol::Molecule;
use rayon::prelude::*;

use crate::boys;
use crate::engine::cartesian_powers;

/// Primitive pairs whose overlap factor is below exp(-60), about 1e-26, are left out.
const NEGLIGIBLE_EXPONENT: f64 = 60.0;

/// Highest total angular momentum of a shell pair.
const MAX_PAIR_L: usize = 2 * MAX_L as usize;

/// ⟨μ|ν⟩
pub fn overlap(basis: &BasisSet) -> Mat<f64> {
    let [matrix] = assemble(basis, |pair, blocks| {
        pair.add_products(blocks, |[x, y, z]| [x.s * y.s * z.s]);
    });
    matrix
}

/// ⟨μ| -½∇² |ν⟩
pub fn kinetic(basis: &BasisSet) -> Mat<f64> {
    let [matrix] = assemble(basis, |pair, blocks| {
        pair.add_products(blocks, |[x, y, z]| {
            [x.t * y.s * z.s + x.s * y.t * z.s + x.s * y.s * z.t]
        });
    });
    matrix
}

/// ⟨μ| r - origin |ν⟩ for x, y and z.
pub fn dipole(basis: &BasisSet, origin: [f64; 3]) -> [Mat<f64>; 3] {
    assemble(basis, |pair, blocks| {
        let shift = [0, 1, 2].map(|k| pair.a.center[k] - origin[k]);
        pair.add_products(blocks, |[x, y, z]| {
            // r - origin = (r - A) + (A - origin), and (r - A) raises the first function.
            [
                (x.raised + shift[0] * x.s) * y.s * z.s,
                x.s * (y.raised + shift[1] * y.s) * z.s,
                x.s * y.s * (z.raised + shift[2] * z.s),
            ]
        });
    })
}

/// ⟨μ| -Σ Z/|r - R| |ν⟩, the attraction of the electrons to the nuclei.
pub fn nuclear(basis: &BasisSet, m: &Molecule) -> Mat<f64> {
    let charges: Vec<(f64, [f64; 3])> = m
        .atoms()
        .iter()
        .map(|atom| (f64::from(atom.element.z()), atom.position))
        .collect();
    let [matrix] = assemble(basis, |pair, [block]| {
        *block = pair.attraction(&charges);
    });
    matrix
}

/// The electrons' share of the electrostatic potential at each point, -∫ρ(r)/|r - R| dr.
///
/// # Panics
/// If the density does not have one row and column per basis function.
pub fn potential_at(basis: &BasisSet, density: MatRef<f64>, points: &[[f64; 3]]) -> Vec<f64> {
    let n = basis.len();
    assert_eq!(
        (density.nrows(), density.ncols()),
        (n, n),
        "the density must match the basis set"
    );
    let pairs = shell_pairs(basis);
    points
        .par_iter()
        .map(|&point| {
            let mut potential = 0.0;
            for pair in &pairs {
                let block = pair.in_kind(pair.attraction(&[(1.0, point)]), basis.kind());
                pair.for_each_element(&block, basis.kind(), |i, j, integral| {
                    let mut weight = density[(i, j)];
                    if i != j {
                        weight += density[(j, i)];
                    }
                    potential += weight * integral;
                });
            }
            potential
        })
        .collect()
}

/// Computes `N` symmetric matrices. `fill` adds one shell pair's Cartesian blocks, for functions
/// that are not yet scaled.
fn assemble<const N: usize>(
    basis: &BasisSet,
    fill: impl Fn(&Pair, &mut [Vec<f64>; N]) + Sync,
) -> [Mat<f64>; N] {
    let pairs = shell_pairs(basis);
    let blocks: Vec<[Vec<f64>; N]> = pairs
        .par_iter()
        .map(|pair| {
            let size = n_cart(pair.a.l) * n_cart(pair.b.l);
            let mut blocks = std::array::from_fn(|_| vec![0.0; size]);
            fill(pair, &mut blocks);
            blocks.map(|block| pair.in_kind(block, basis.kind()))
        })
        .collect();

    let mut matrices = std::array::from_fn(|_| Mat::zeros(basis.len(), basis.len()));
    for (pair, blocks) in pairs.iter().zip(&blocks) {
        for (matrix, block) in matrices.iter_mut().zip(blocks) {
            pair.for_each_element(block, basis.kind(), |i, j, value| {
                matrix[(i, j)] = value;
                matrix[(j, i)] = value;
            });
        }
    }
    matrices
}

/// Two shells, `a` not before `b`, and the products of their primitives.
pub(crate) struct Pair<'a> {
    pub a: &'a Shell,
    pub b: &'a Shell,
    pub primitives: Vec<Primitive>,
}

pub(crate) struct Primitive {
    /// Contraction coefficients times exp(-ab/(a+b) |A-B|²).
    pub factor: f64,
    pub a: f64,
    pub b: f64,
    pub p: f64,
    pub center: [f64; 3],
    /// Center of the product seen from A and from B.
    pub pa: [f64; 3],
    pub pb: [f64; 3],
}

/// One-dimensional integrals of one pair of powers.
#[derive(Clone, Copy, Default)]
pub(crate) struct Line {
    /// Overlap.
    pub s: f64,
    /// Kinetic energy.
    pub t: f64,
    /// Overlap with one more power in the first function.
    pub raised: f64,
}

/// Derivatives need the kinetic energy for one more power, and that the overlap for two.
const LINE_SIZE: usize = MAX_L as usize + 3;

/// Every pair of shells that overlap at all.
pub(crate) fn shell_pairs(basis: &BasisSet) -> Vec<Pair<'_>> {
    let shells = basis.shells();
    let mut pairs = Vec::new();
    for (i, a) in shells.iter().enumerate() {
        for b in &shells[..=i] {
            let primitives = primitives(a, b);
            if !primitives.is_empty() {
                pairs.push(Pair { a, b, primitives });
            }
        }
    }
    pairs
}

fn primitives(a: &Shell, b: &Shell) -> Vec<Primitive> {
    let distance_squared: f64 = (0..3).map(|k| (a.center[k] - b.center[k]).powi(2)).sum();
    let mut list = Vec::new();
    for (&exp_a, &coef_a) in a.exps.iter().zip(&a.coefs) {
        for (&exp_b, &coef_b) in b.exps.iter().zip(&b.coefs) {
            let p = exp_a + exp_b;
            let exponent = exp_a * exp_b / p * distance_squared;
            if exponent > NEGLIGIBLE_EXPONENT {
                continue;
            }
            let center = [0, 1, 2].map(|k| (exp_a * a.center[k] + exp_b * b.center[k]) / p);
            list.push(Primitive {
                factor: coef_a * coef_b * (-exponent).exp(),
                a: exp_a,
                b: exp_b,
                p,
                center,
                pa: [0, 1, 2].map(|k| center[k] - a.center[k]),
                pb: [0, 1, 2].map(|k| center[k] - b.center[k]),
            });
        }
    }
    list
}

impl Pair<'_> {
    /// Adds integrals that are products of one-dimensional ones.
    fn add_products<const N: usize>(
        &self,
        blocks: &mut [Vec<f64>; N],
        integral: impl Fn([Line; 3]) -> [f64; N],
    ) {
        let (la, lb) = (usize::from(self.a.l), usize::from(self.b.l));
        for primitive in &self.primitives {
            let lines = [0, 1, 2].map(|k| primitive.lines(k, la, lb));
            let mut index = 0;
            for i in &POWERS[la] {
                for j in &POWERS[lb] {
                    let values = integral([0, 1, 2].map(|k| lines[k][i[k]][j[k]]));
                    for (block, value) in blocks.iter_mut().zip(values) {
                        block[index] += primitive.factor * value;
                    }
                    index += 1;
                }
            }
        }
    }

    /// Attraction of an electron to positive charges, for functions that are not yet scaled.
    ///
    /// The vertical recurrence builds (e|0) for e from la to la + lb, summed over primitives and
    /// charges. The horizontal one then moves angular momentum to b; it depends only on A - B.
    fn attraction(&self, charges: &[(f64, [f64; 3])]) -> Vec<f64> {
        let (la, lb) = (usize::from(self.a.l), usize::from(self.b.l));
        let highest = la + lb;
        let mut sums: Vec<Vec<f64>> = (la..=highest).map(|e| vec![0.0; POWERS[e].len()]).collect();
        // levels[e][m] holds (e|0) of auxiliary order m.
        let mut levels: Vec<Vec<f64>> = (0..=highest)
            .map(|e| vec![0.0; POWERS[e].len() * (highest - e + 1)])
            .collect();
        let mut f = [0.0; MAX_PAIR_L + 1];
        for primitive in &self.primitives {
            let p = primitive.p;
            for &(charge, position) in charges {
                let pc = [0, 1, 2].map(|k| primitive.center[k] - position[k]);
                boys(highest, p * pc.iter().map(|x| x * x).sum::<f64>(), &mut f);
                let factor = -charge * primitive.factor * 2.0 * PI / p;
                for (slot, f) in levels[0].iter_mut().zip(f) {
                    *slot = factor * f;
                }
                for e in 1..=highest {
                    let (lower, this) = levels.split_at_mut(e);
                    let size = POWERS[e].len();
                    let one = &lower[e - 1];
                    let one_size = POWERS[e - 1].len();
                    for (m, row) in this[0].chunks_mut(size).enumerate() {
                        for (slot, step) in row.iter_mut().zip(&STEPS[e]) {
                            let k = step.axis;
                            let here = m * one_size + step.one_lower;
                            *slot = primitive.pa[k] * one[here] - pc[k] * one[here + one_size];
                            if step.power > 0.0 {
                                let two = &lower[e - 2];
                                let two_size = POWERS[e - 2].len();
                                let here = m * two_size + step.two_lower;
                                *slot +=
                                    step.power / (2.0 * p) * (two[here] - two[here + two_size]);
                            }
                        }
                    }
                }
                for (sum, level) in sums.iter_mut().zip(&levels[la..]) {
                    for (total, value) in sum.iter_mut().zip(level) {
                        *total += value;
                    }
                }
            }
        }
        self.move_to_b(sums)
    }

    /// (a|b+1) = (a+1|b) + (A-B) (a|b), from (e|0) with e from la to la + lb.
    fn move_to_b(&self, mut blocks: Vec<Vec<f64>>) -> Vec<f64> {
        let (la, lb) = (usize::from(self.a.l), usize::from(self.b.l));
        let ab = [0, 1, 2].map(|k| self.a.center[k] - self.b.center[k]);
        for l in 1..=lb {
            let width = POWERS[l - 1].len();
            blocks = (0..blocks.len() - 1)
                .map(|n| {
                    let mut next = Vec::with_capacity(POWERS[la + n].len() * POWERS[l].len());
                    for (i, &power) in POWERS[la + n].iter().enumerate() {
                        for step in &STEPS[l] {
                            let mut raised = power;
                            raised[step.axis] += 1;
                            next.push(
                                blocks[n + 1][index(raised) * width + step.one_lower]
                                    + ab[step.axis] * blocks[n][i * width + step.one_lower],
                            );
                        }
                    }
                    next
                })
                .collect();
        }
        blocks.swap_remove(0)
    }

    /// Scales a Cartesian block to normalized functions and makes it spherical if asked.
    fn in_kind(&self, mut block: Vec<f64>, kind: AngularKind) -> Vec<f64> {
        let (a, b) = (self.a.l, self.b.l);
        let width = n_cart(b);
        for (row, scale_a) in block.chunks_mut(width).zip(cart_scale(a)) {
            for (value, scale_b) in row.iter_mut().zip(cart_scale(b)) {
                *value *= scale_a * scale_b;
            }
        }
        if kind == AngularKind::Cartesian || (a < 2 && b < 2) {
            return block;
        }
        let mut half = vec![0.0; n_sph(a) * width];
        for (row, weights) in half.chunks_mut(width).zip(cart_to_sph(a).chunks(n_cart(a))) {
            for (weight, from) in weights.iter().zip(block.chunks(width)) {
                for (slot, value) in row.iter_mut().zip(from) {
                    *slot += weight * value;
                }
            }
        }
        let mut full = Vec::with_capacity(n_sph(a) * n_sph(b));
        for row in half.chunks(width) {
            for weights in cart_to_sph(b).chunks(width) {
                full.push(weights.iter().zip(row).map(|(w, v)| w * v).sum());
            }
        }
        full
    }

    /// Calls `visit` with the row, column and value of each element, once per pair of functions.
    fn for_each_element(
        &self,
        block: &[f64],
        kind: AngularKind,
        mut visit: impl FnMut(usize, usize, f64),
    ) {
        let width = match kind {
            AngularKind::Cartesian => n_cart(self.b.l),
            AngularKind::Spherical => n_sph(self.b.l),
        };
        for (i, row) in block.chunks(width).enumerate() {
            for (j, &value) in row.iter().enumerate() {
                let (i, j) = (self.a.offset + i, self.b.offset + j);
                if i >= j {
                    visit(i, j, value);
                }
            }
        }
    }
}

impl Primitive {
    /// One-dimensional integrals along axis `k` for powers up to `la` and `lb`.
    pub fn lines(&self, k: usize, la: usize, lb: usize) -> [[Line; LINE_SIZE]; LINE_SIZE] {
        let (a, b, pa, pb) = (self.a, self.b, self.pa[k], self.pb[k]);
        let half = 0.5 / self.p;
        let mut lines = [[Line::default(); LINE_SIZE]; LINE_SIZE];

        // Overlap, one power beyond each shell.
        lines[0][0].s = (PI / self.p).sqrt();
        for i in 0..=la + 1 {
            if i > 0 {
                let two = if i > 1 { lines[i - 2][0].s } else { 0.0 };
                lines[i][0].s = pa * lines[i - 1][0].s + half * (i - 1) as f64 * two;
            }
            for j in 1..=lb + 1 {
                let mut value = pb * lines[i][j - 1].s;
                if i > 0 {
                    value += half * i as f64 * lines[i - 1][j - 1].s;
                }
                if j > 1 {
                    value += half * (j - 1) as f64 * lines[i][j - 2].s;
                }
                lines[i][j].s = value;
            }
        }

        // Kinetic energy, from itself and the overlap.
        lines[0][0].t = (a - 2.0 * a * a * (pa * pa + half)) * lines[0][0].s;
        for i in 0..=la {
            if i > 0 {
                let mut value = pa * lines[i - 1][0].t + b / self.p * 2.0 * a * lines[i][0].s;
                if i > 1 {
                    let lower = lines[i - 2][0];
                    value += (i - 1) as f64 * (half * lower.t - b / self.p * lower.s);
                }
                lines[i][0].t = value;
            }
            for j in 1..=lb {
                let mut value = pb * lines[i][j - 1].t + a / self.p * 2.0 * b * lines[i][j].s;
                if i > 0 {
                    value += half * i as f64 * lines[i - 1][j - 1].t;
                }
                if j > 1 {
                    let lower = lines[i][j - 2];
                    value += (j - 1) as f64 * (half * lower.t - a / self.p * lower.s);
                }
                lines[i][j].t = value;
            }
        }

        for i in 0..=la {
            for j in 0..=lb {
                lines[i][j].raised = lines[i + 1][j].s;
            }
        }
        lines
    }
}

/// How to reach a Cartesian function by raising one power of a lower function.
struct Step {
    axis: usize,
    /// Index of the function with one power less, in the shell below.
    one_lower: usize,
    /// The power that remains there, and the index with two powers less if it is not 0.
    power: f64,
    two_lower: usize,
}

/// Powers of x, y and z for each l, in the order xx, xy, xz, yy, yz, zz.
pub(crate) static POWERS: LazyLock<Vec<Vec<[usize; 3]>>> =
    LazyLock::new(|| (0..=MAX_PAIR_L).map(cartesian_powers).collect());

static STEPS: LazyLock<Vec<Vec<Step>>> = LazyLock::new(|| {
    let step = |&power: &[usize; 3]| {
        let axis = (0..3).find(|&k| power[k] > 0)?;
        let mut lower = power;
        lower[axis] -= 1;
        let one_lower = index(lower);
        let remaining = lower[axis];
        let two_lower = if remaining > 0 {
            lower[axis] -= 1;
            index(lower)
        } else {
            0
        };
        Some(Step {
            axis,
            one_lower,
            power: remaining as f64,
            two_lower,
        })
    };
    POWERS
        .iter()
        .map(|shell| shell.iter().filter_map(step).collect())
        .collect()
});

/// Place of a Cartesian function in its shell.
fn index([_, y, z]: [usize; 3]) -> usize {
    (y + z) * (y + z + 1) / 2 + z
}
