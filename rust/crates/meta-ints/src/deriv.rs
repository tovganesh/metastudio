//! Derivatives of integrals with respect to the positions of the atoms, contracted with
//! densities as they are formed.
//!
//! The derivative of a Gaussian with respect to its center is 2α times the function with one more
//! power, minus the power times the function with one less.

use std::f64::consts::PI;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use faer::MatRef;
use meta_basis::{AngularKind, BasisSet, MAX_L, cart_scale, cart_to_sph, n_cart, n_sph};
use meta_mol::Molecule;
use rayon::prelude::*;

use crate::boys;
use crate::engine::{EriEngine, Form};
use crate::one_electron::{Line, POWERS, Pair, Primitive, shell_pairs};
use crate::pair::ShellPairs;

/// One vector for each atom.
type Gradient = Vec<[f64; 3]>;

/// Σ W_μν ∂⟨μ|ν⟩ for each of `atoms` atoms.
///
/// # Panics
/// If `w` does not have one row and column per basis function, or the basis set has more atoms.
pub fn overlap_gradient(b: &BasisSet, w: MatRef<f64>, atoms: usize) -> Gradient {
    product_gradient(b, w, atoms, |[x, y, z], [dx, dy, dz]| {
        [dx.s * y.s * z.s, x.s * dy.s * z.s, x.s * y.s * dz.s]
    })
}

/// Σ W_μν ∂⟨μ| -½∇² |ν⟩ for each of `atoms` atoms.
///
/// # Panics
/// If `w` does not have one row and column per basis function, or the basis set has more atoms.
pub fn kinetic_gradient(b: &BasisSet, w: MatRef<f64>, atoms: usize) -> Gradient {
    let energy = |x: Line, y: Line, z: Line| x.t * y.s * z.s + x.s * y.t * z.s + x.s * y.s * z.t;
    product_gradient(b, w, atoms, move |[x, y, z], [dx, dy, dz]| {
        [energy(dx, y, z), energy(x, dy, z), energy(x, y, dz)]
    })
}

/// Σ D_μν ∂⟨μ| -Σ Z/|r - R| |ν⟩ for each atom of `m`, whose nuclei move along.
///
/// The density of each primitive pair is written as derivatives of one Gaussian, after McMurchie
/// and Davidson, J. Comput. Phys. 26, 218 (1978), doi:10.1016/0021-9991(78)90092-X. All nuclei
/// then share that work.
///
/// # Panics
/// If `d` does not have one row and column per basis function, or the basis set has more atoms.
pub fn nuclear_gradient(b: &BasisSet, m: &Molecule, d: MatRef<f64>) -> Gradient {
    let charges: Vec<(f64, [f64; 3])> = m
        .atoms()
        .iter()
        .map(|atom| (f64::from(atom.element.z()), atom.position))
        .collect();
    let new = || (Attraction::default(), vec![[0.0; 3]; charges.len()]);
    check(b, d, charges.len());
    shell_pairs(b)
        .par_iter()
        .fold(new, |(mut work, mut gradient), pair| {
            let density = plain_density(pair, b.kind(), d);
            for primitive in &pair.primitives {
                work.add(pair, primitive, &density, &charges, &mut gradient);
            }
            (work, gradient)
        })
        .map(|(_, gradient)| gradient)
        .reduce(|| vec![[0.0; 3]; charges.len()], add)
}

/// Gradient of integrals that are sums of products of one-dimensional ones. `integral` gets those
/// and their derivatives, and returns the derivatives of the product.
fn product_gradient(
    basis: &BasisSet,
    weights: MatRef<f64>,
    atoms: usize,
    integral: impl Fn([Line; 3], [Line; 3]) -> [f64; 3] + Sync,
) -> Gradient {
    check(basis, weights, atoms);
    let terms: Vec<(usize, usize, [f64; 3])> = shell_pairs(basis)
        .par_iter()
        // On one atom the integrals do not change.
        .filter(|pair| pair.a.atom != pair.b.atom)
        .map(|pair| {
            let (la, lb) = (usize::from(pair.a.l), usize::from(pair.b.l));
            let density = plain_density(pair, basis.kind(), weights);
            let mut sum = [0.0; 3];
            for primitive in &pair.primitives {
                let lines = [0, 1, 2].map(|k| primitive.lines(k, la + 1, lb));
                let mut density = density.iter();
                for i in &POWERS[la] {
                    for (j, weight) in POWERS[lb].iter().zip(&mut density) {
                        let line = [0, 1, 2].map(|k| lines[k][i[k]][j[k]]);
                        let moved = [0, 1, 2].map(|k| {
                            let up = lines[k][i[k] + 1][j[k]];
                            let mut s = 2.0 * primitive.a * up.s;
                            let mut t = 2.0 * primitive.a * up.t;
                            if i[k] > 0 {
                                let down = lines[k][i[k] - 1][j[k]];
                                s -= i[k] as f64 * down.s;
                                t -= i[k] as f64 * down.t;
                            }
                            Line {
                                s,
                                t,
                                ..Line::default()
                            }
                        });
                        let value = integral(line, moved);
                        for k in 0..3 {
                            sum[k] += primitive.factor * weight * value[k];
                        }
                    }
                }
            }
            (pair.a.atom, pair.b.atom, sum)
        })
        .collect();
    let mut gradient = vec![[0.0; 3]; atoms];
    for (a, b, sum) in terms {
        for k in 0..3 {
            gradient[a][k] += sum[k];
            gradient[b][k] -= sum[k];
        }
    }
    gradient
}

fn check(basis: &BasisSet, matrix: MatRef<f64>, atoms: usize) {
    assert_eq!(
        (matrix.nrows(), matrix.ncols()),
        (basis.len(), basis.len()),
        "the density must match the basis set"
    );
    assert!(
        basis.shells().iter().all(|shell| shell.atom < atoms),
        "the basis set has functions on more than {atoms} atoms"
    );
}

fn add(mut a: Gradient, b: Gradient) -> Gradient {
    for (a, b) in a.iter_mut().flatten().zip(b.iter().flatten()) {
        *a += b;
    }
    a
}

/// The density of a shell pair in terms of plain Cartesian functions, both orders of the shells
/// together.
fn plain_density(pair: &Pair, kind: AngularKind, density: MatRef<f64>) -> Vec<f64> {
    let (a, b) = (pair.a, pair.b);
    let (rows, columns) = (n_functions(a.l, kind), n_functions(b.l, kind));
    let mut block = Vec::with_capacity(n_cart(a.l) * n_cart(b.l));
    for i in a.offset..a.offset + rows {
        for j in b.offset..b.offset + columns {
            block.push(if std::ptr::eq(a, b) {
                density[(i, j)]
            } else {
                density[(i, j)] + density[(j, i)]
            });
        }
    }
    let mut spare = Vec::new();
    to_plain(&mut block, &mut spare, rows, b.l, 1, kind);
    to_plain(&mut block, &mut spare, 1, a.l, n_cart(b.l), kind);
    block
}

fn n_functions(l: u8, kind: AngularKind) -> usize {
    match kind {
        AngularKind::Cartesian => n_cart(l),
        AngularKind::Spherical => n_sph(l),
    }
}

/// Rewrites one index of a density, with `before` values ahead of it and `after` behind, for
/// Cartesian functions without their normalization.
fn to_plain(
    block: &mut Vec<f64>,
    spare: &mut Vec<f64>,
    before: usize,
    l: u8,
    after: usize,
    kind: AngularKind,
) {
    // These are the same in either kind.
    if l < 2 {
        return;
    }
    let (size, scale) = (n_functions(l, kind), cart_scale(l));
    match kind {
        AngularKind::Cartesian => {
            for rows in block.chunks_mut(size * after) {
                for (row, scale) in rows.chunks_mut(after).zip(scale) {
                    row.iter_mut().for_each(|value| *value *= scale);
                }
            }
        }
        AngularKind::Spherical => {
            spare.clear();
            spare.resize(before * n_cart(l) * after, 0.0);
            let outputs = spare.chunks_mut(n_cart(l) * after);
            for (input, output) in block.chunks(size * after).zip(outputs) {
                for (input, weights) in input.chunks(after).zip(cart_to_sph(l).chunks(n_cart(l))) {
                    for (n, output) in output.chunks_mut(after).enumerate() {
                        let weight = weights[n] * scale[n];
                        if weight != 0.0 {
                            for (slot, value) in output.iter_mut().zip(input) {
                                *slot += weight * value;
                            }
                        }
                    }
                }
            }
            std::mem::swap(block, spare);
        }
    }
}

/// Highest power of a shell pair, with one more for the derivative.
const HERMITE: usize = 2 * MAX_L as usize + 1;
const SIDE: usize = HERMITE + 1;

/// Coefficients of a product of two powers in derivatives of a Gaussian.
type Coefficients = [[[f64; SIDE]; MAX_L as usize + 1]; MAX_L as usize + 2];

/// Scratch space for the attraction to the nuclei.
#[derive(Default)]
struct Attraction {
    /// The density, and its derivatives with respect to x, y and z of the first center.
    density: [Vec<f64>; 4],
    /// The integrals for one nucleus and, times the charges, for all.
    one: Vec<f64>,
    all: Vec<f64>,
}

impl Attraction {
    fn add(
        &mut self,
        pair: &Pair,
        primitive: &Primitive,
        density: &[f64],
        charges: &[(f64, [f64; 3])],
        gradient: &mut [[f64; 3]],
    ) {
        let (la, lb) = (usize::from(pair.a.l), usize::from(pair.b.l));
        let highest = la + lb + 1;
        let side = highest + 1;
        let place = |t: usize, u: usize, v: usize| (t * side + u) * side + v;
        self.expand(primitive, la, lb, density);

        self.all.clear();
        self.all.resize(side * side * side, 0.0);
        let mut nuclei = [0.0; 3];
        for (&(charge, position), gradient) in charges.iter().zip(gradient.iter_mut()) {
            let pc = [0, 1, 2].map(|k| primitive.center[k] - position[k]);
            hermite_integrals(highest, primitive.p, pc, &mut self.one);
            for (sum, value) in self.all.iter_mut().zip(&self.one) {
                *sum += charge * value;
            }
            let mut force = [0.0; 3];
            for t in 0..highest {
                for u in 0..highest - t {
                    for v in 0..highest - t - u {
                        let weight = self.density[0][place(t, u, v)];
                        force[0] += weight * self.one[place(t + 1, u, v)];
                        force[1] += weight * self.one[place(t, u + 1, v)];
                        force[2] += weight * self.one[place(t, u, v + 1)];
                    }
                }
            }
            // The integrals depend on P - C, and the attraction is negative.
            let factor = charge * primitive.factor * 2.0 * PI / primitive.p;
            for k in 0..3 {
                gradient[k] += factor * force[k];
                nuclei[k] += factor * force[k];
            }
        }
        let factor = -primitive.factor * 2.0 * PI / primitive.p;
        for k in 0..3 {
            let products = self.density[k + 1].iter().zip(&self.all);
            let first = factor * products.map(|(d, v)| d * v).sum::<f64>();
            gradient[pair.a.atom][k] += first;
            // Nothing changes when everything moves together.
            gradient[pair.b.atom][k] -= first + nuclei[k];
        }
    }

    /// Writes the density of one primitive pair, and its derivatives, as derivatives of a
    /// Gaussian.
    fn expand(&mut self, primitive: &Primitive, la: usize, lb: usize, density: &[f64]) {
        let side = la + lb + 2;
        for values in &mut self.density {
            values.clear();
            values.resize(side * side * side, 0.0);
        }
        let plain = [0, 1, 2].map(|k| coefficients(primitive, k, la + 1, lb));
        let moved = [0, 1, 2].map(|k| {
            let mut moved = [[[0.0; SIDE]; MAX_L as usize + 1]; MAX_L as usize + 1];
            for i in 0..=la {
                for j in 0..=lb {
                    for t in 0..side {
                        let mut value = 2.0 * primitive.a * plain[k][i + 1][j][t];
                        if i > 0 {
                            value -= i as f64 * plain[k][i - 1][j][t];
                        }
                        moved[i][j][t] = value;
                    }
                }
            }
            moved
        });
        let mut weights = density.iter();
        for i in &POWERS[la] {
            for (j, &weight) in POWERS[lb].iter().zip(&mut weights) {
                let e = [0, 1, 2].map(|k| &plain[k][i[k]][j[k]]);
                let d = [0, 1, 2].map(|k| &moved[k][i[k]][j[k]]);
                let top = [0, 1, 2].map(|k| i[k] + j[k] + 1);
                for t in 0..=top[0] {
                    for u in 0..=top[1] {
                        let start = (t * side + u) * side;
                        let xy = weight * e[0][t] * e[1][u];
                        let dx = weight * d[0][t] * e[1][u];
                        let dy = weight * e[0][t] * d[1][u];
                        for v in 0..=top[2] {
                            self.density[0][start + v] += xy * e[2][v];
                            self.density[1][start + v] += dx * e[2][v];
                            self.density[2][start + v] += dy * e[2][v];
                            self.density[3][start + v] += xy * d[2][v];
                        }
                    }
                }
            }
        }
    }
}

/// Coefficients along axis `k` for powers up to `la` and `lb`.
fn coefficients(primitive: &Primitive, k: usize, la: usize, lb: usize) -> Coefficients {
    let half = 0.5 / primitive.p;
    let raise = |from: &[f64; SIDE], distance: f64| {
        let mut to = [0.0; SIDE];
        for t in 0..SIDE {
            to[t] = distance * from[t];
            if t > 0 {
                to[t] += half * from[t - 1];
            }
            if t + 1 < SIDE {
                to[t] += (t + 1) as f64 * from[t + 1];
            }
        }
        to
    };
    let mut e = [[[0.0; SIDE]; MAX_L as usize + 1]; MAX_L as usize + 2];
    e[0][0][0] = 1.0;
    for i in 0..=la {
        if i > 0 {
            e[i][0] = raise(&e[i - 1][0], primitive.pa[k]);
        }
        for j in 1..=lb {
            e[i][j] = raise(&e[i][j - 1], primitive.pb[k]);
        }
    }
    e
}

/// Derivatives of ∫ exp(-p (r-P)²) / |r - C| dr times p/2π with respect to P, for up to `highest`
/// in total. The one of order t, u, v is at (t·s + u)·s + v, where s is `highest` + 1.
fn hermite_integrals(highest: usize, p: f64, pc: [f64; 3], out: &mut Vec<f64>) {
    let side = highest + 1;
    let strides = [side * side, side, 1];
    let mut f = [0.0; HERMITE + 1];
    boys(highest, p * pc.iter().map(|x| x * x).sum::<f64>(), &mut f);
    out.clear();
    out.resize(side * side * side, 0.0);
    // After the step for auxiliary order m, everything up to highest - m is of that order.
    for m in (0..=highest).rev() {
        // From the highest down, so that what is needed has not been overwritten.
        for total in (1..=highest - m).rev() {
            for t in 0..=total {
                for u in 0..=total - t {
                    let powers = [t, u, total - t - u];
                    let axis = (0..3).find(|&k| powers[k] > 0).unwrap_or(0);
                    let here = t * strides[0] + u * strides[1] + powers[2];
                    let mut value = pc[axis] * out[here - strides[axis]];
                    if powers[axis] > 1 {
                        value += (powers[axis] - 1) as f64 * out[here - 2 * strides[axis]];
                    }
                    out[here] = value;
                }
            }
        }
        out[0] = (-2.0 * p).powi(m as i32) * f[m];
    }
}

/// Highest angular momentum of the functions in a two-electron gradient.
const MAX_GRADIENT_L: u8 = MAX_L - 1;

/// Quartets handled at once.
const BATCH: usize = 64;

/// Pairs of a group that one task combines with another group.
const PAIRS_PER_TASK: usize = 8;

/// Weights Γ for two-electron integrals (μν|λσ), with the same symmetry: exchanging μ and ν, λ
/// and σ, or the two pairs changes nothing.
pub trait PairDensity: Sync {
    /// Writes Γ for the functions of four shells, given as places in the basis set. The index of
    /// `d` changes fastest.
    fn block(&self, a: usize, b: usize, c: usize, d: usize, out: &mut [f64]);

    /// Not less than the largest element of the block, without regard to sign.
    fn bound(&self, a: usize, b: usize, c: usize, d: usize) -> f64;

    /// Not less than any element at all. A good value saves looking at every quartet.
    fn largest(&self) -> f64 {
        f64::INFINITY
    }
}

/// Σ Γ_μνλσ ∂(μν|λσ), summed over all functions, for each of `atoms` atoms. Shell quartets whose
/// largest integral times weight is estimated below `cutoff` are left out.
///
/// # Panics
/// If the basis set has functions above f, or more atoms.
pub fn eri_gradient(
    b: &BasisSet,
    pairs: &ShellPairs,
    g: &dyn PairDensity,
    cutoff: f64,
    atoms: usize,
) -> Gradient {
    assert!(
        b.shells().iter().all(|shell| shell.l <= MAX_GRADIENT_L),
        "two-electron gradients support basis functions up to f"
    );
    assert!(
        b.shells().iter().all(|shell| shell.atom < atoms),
        "the basis set has functions on more than {atoms} atoms"
    );
    let schwarz = pairs.schwarz();
    let groups: Vec<Vec<u32>> = pairs
        .groups()
        .into_iter()
        .map(|range| {
            let mut group: Vec<u32> = range.map(|i| i as u32).collect();
            group.sort_by(|&i, &j| schwarz[j as usize].total_cmp(&schwarz[i as usize]));
            group
        })
        .collect();
    let smallest = cutoff / g.largest();
    let work = |pair: u32| {
        let (first, second) = pairs.pair(pair as usize);
        let functions = |shell: usize| n_cart(b.shells()[shell].l) as f64;
        functions(first) * functions(second) * pairs.primitive_count(pair as usize) as f64
    };
    let mut tasks = Vec::new();
    for (i, bra) in groups.iter().enumerate() {
        for (j, ket) in groups[..=i].iter().enumerate() {
            for start in (0..bra.len()).step_by(PAIRS_PER_TASK) {
                let first = schwarz[bra[start] as usize];
                let partners = ket.partition_point(|&k| first * schwarz[k as usize] > smallest);
                tasks.push(Task {
                    bra: i,
                    ket: j,
                    range: start..bra.len().min(start + PAIRS_PER_TASK),
                    cost: partners as f64 * work(bra[0]) * work(ket[0]),
                });
            }
        }
    }
    // The most expensive first, so that all threads finish at about the same time.
    tasks.sort_by(|x, y| y.cost.total_cmp(&x.cost));

    let shared = Shared {
        basis: b,
        density: g,
        pairs,
        derived: [0, 1].map(|side| [false, true].map(|up| pairs.derived(side, up))),
        cutoff,
        smallest,
    };
    let next = AtomicUsize::new(0);
    let sums = rayon::broadcast(|_| {
        let mut worker = Worker::new(&shared, atoms);
        while let Some(task) = tasks.get(next.fetch_add(1, Ordering::Relaxed)) {
            worker.run(
                &groups[task.bra],
                &groups[task.ket],
                task.bra == task.ket,
                task.range.clone(),
            );
        }
        worker.gradient
    });
    sums.into_iter().fold(vec![[0.0; 3]; atoms], add)
}

/// Some pairs of one group, to be combined with another group.
struct Task {
    bra: usize,
    ket: usize,
    range: Range<usize>,
    /// Estimated, to put the tasks in order.
    cost: f64,
}

struct Shared<'a> {
    basis: &'a BasisSet,
    density: &'a dyn PairDensity,
    pairs: &'a ShellPairs,
    /// With a power less or more, for the first and the second function.
    derived: [[ShellPairs; 2]; 2],
    cutoff: f64,
    /// Products of two Schwarz bounds up to this cannot matter.
    smallest: f64,
}

struct Worker<'a> {
    shared: &'a Shared<'a>,
    engine: EriEngine,
    quartets: Vec<(u32, u32)>,
    /// Pair densities of the waiting quartets, for plain Cartesian functions.
    density: Vec<f64>,
    block: Vec<f64>,
    spare: Vec<f64>,
    gradient: Gradient,
}

impl<'a> Worker<'a> {
    fn new(shared: &'a Shared<'a>, atoms: usize) -> Self {
        Self {
            shared,
            engine: EriEngine::new(shared.basis),
            quartets: Vec::with_capacity(BATCH),
            density: Vec::new(),
            block: Vec::new(),
            spare: Vec::new(),
            gradient: vec![[0.0; 3]; atoms],
        }
    }

    /// Combines some pairs of `bra` with all of `ket`, or with those up to itself if it is the
    /// `same` group.
    fn run(&mut self, bra: &[u32], ket: &[u32], same: bool, range: Range<usize>) {
        let shared = self.shared;
        let schwarz = shared.pairs.schwarz();
        let atom = |shell: usize| shared.basis.shells()[shell].atom;
        for i in range {
            let ab = bra[i];
            let (a, b) = shared.pairs.pair(ab as usize);
            let ket = if same { &ket[..=i] } else { ket };
            for &cd in ket {
                let bound = schwarz[ab as usize] * schwarz[cd as usize];
                if bound <= shared.smallest {
                    break;
                }
                let (c, d) = shared.pairs.pair(cd as usize);
                // Nothing changes when all four move together.
                let one_atom = [b, c, d].iter().all(|&shell| atom(shell) == atom(a));
                if one_atom || bound * shared.density.bound(a, b, c, d) <= shared.cutoff {
                    continue;
                }
                self.quartets.push((ab, cd));
                if self.quartets.len() == BATCH {
                    self.flush();
                }
            }
        }
        self.flush();
    }

    /// Adds the contributions of the waiting quartets, which are of one class.
    fn flush(&mut self) {
        let shared = self.shared;
        let Some(&(ab, cd)) = self.quartets.first() else {
            return;
        };
        let shells = |(ab, cd): (u32, u32)| {
            let (a, b) = shared.pairs.pair(ab as usize);
            let (c, d) = shared.pairs.pair(cd as usize);
            [a, b, c, d]
        };
        let l = shells((ab, cd)).map(|shell| shared.basis.shells()[shell].l);
        let size: usize = l.iter().map(|&l| n_cart(l)).product();
        self.load_densities(l);

        let atoms: Vec<[usize; 4]> = self
            .quartets
            .iter()
            .map(|&quartet| shells(quartet).map(|shell| shared.basis.shells()[shell].atom))
            .collect();
        // The force on one atom follows from the others. It is the one with the most work.
        let left_out: Vec<usize> = atoms
            .iter()
            .map(|atoms| {
                let work = |atom| {
                    let centers = atoms.iter().zip(l).filter(|(a, _)| **a == atom);
                    centers.map(|(_, l)| 1 + l).sum::<u8>()
                };
                atoms
                    .iter()
                    .copied()
                    .max_by_key(|&atom| work(atom))
                    .unwrap_or(0)
            })
            .collect();
        let mut chosen = Vec::with_capacity(BATCH);
        let mut quartets = Vec::with_capacity(BATCH);
        for center in 0..4 {
            chosen.clear();
            chosen.extend((0..atoms.len()).filter(|&q| atoms[q][center] != left_out[q]));
            quartets.clear();
            quartets.extend(chosen.iter().map(|&q| self.quartets[q]));
            for up in [false, true] {
                if !up && l[center] == 0 {
                    continue;
                }
                let derived = &shared.derived[center % 2][usize::from(up)];
                let (bra, ket) = if center < 2 {
                    (derived, shared.pairs)
                } else {
                    (shared.pairs, derived)
                };
                let contraction = Contraction::new(l, center, up);
                let gradient = &mut self.gradient;
                let density = &self.density;
                let sink = &mut |n: usize, block: &[f64]| {
                    let q = chosen[n];
                    let sum = contraction.sum(&density[q * size..(q + 1) * size], block);
                    for k in 0..3 {
                        gradient[atoms[q][center]][k] += sum[k];
                        gradient[left_out[q]][k] -= sum[k];
                    }
                };
                self.engine
                    .batch_in_form(bra, ket, Form::Plain, &quartets, sink);
            }
        }
        self.quartets.clear();
    }

    /// Fetches the pair densities, for functions of the angular momenta `l`.
    fn load_densities(&mut self, l: [u8; 4]) {
        let shared = self.shared;
        let kind = shared.basis.kind();
        let sizes = l.map(|l| n_functions(l, kind));
        let plain = l.map(n_cart);
        self.density.clear();
        for &(ab, cd) in &self.quartets {
            let (a, b) = shared.pairs.pair(ab as usize);
            let (c, d) = shared.pairs.pair(cd as usize);
            let (block, spare) = (&mut self.block, &mut self.spare);
            block.clear();
            block.resize(sizes.iter().product(), 0.0);
            shared.density.block(a, b, c, d, block);
            for i in (0..4).rev() {
                let before = sizes[..i].iter().product();
                let after = plain[i + 1..].iter().product();
                to_plain(block, spare, before, l[i], after, kind);
            }
            // How many equivalent quartets this one stands for.
            let twice = |different: bool| if different { 2.0 } else { 1.0 };
            let weight = twice(a != b) * twice(c != d) * twice(ab != cd);
            self.density
                .extend(block.iter().map(|value| weight * value));
        }
    }
}

/// How to combine a pair density with integrals that have a power more or less at one center.
struct Contraction {
    /// For each function of the center: its place in the density and that of the derived one in
    /// the integrals, the direction, and the factor.
    terms: Vec<(usize, usize, usize, f64)>,
    /// Size, and distance in the density and in the integrals, of the other three indices. The
    /// last is the innermost.
    others: [(usize, usize, usize); 3],
}

impl Contraction {
    fn new(l: [u8; 4], center: usize, up: bool) -> Self {
        let mut derived = l;
        if up {
            derived[center] += 1;
        } else {
            derived[center] -= 1;
        }
        let in_density = strides([0, 1, 2, 3], l);
        // The engine wants the higher angular momentum first in each pair.
        let mut order = [0, 1, 2, 3];
        for pair in [0, 2] {
            if derived[pair] < derived[pair + 1] {
                order.swap(pair, pair + 1);
            }
        }
        let in_integrals = strides(order, derived);

        let low = &POWERS[usize::from(l[center])];
        let high = &POWERS[usize::from(derived[center])];
        let mut terms = Vec::new();
        for (from, power) in low.iter().enumerate() {
            for axis in 0..3 {
                let mut to = *power;
                let factor = if up {
                    to[axis] += 1;
                    1.0
                } else if to[axis] > 0 {
                    to[axis] -= 1;
                    -(power[axis] as f64)
                } else {
                    continue;
                };
                let to = high.iter().position(|p| *p == to);
                let to = to.expect("every power is in the list");
                terms.push((
                    from * in_density[center],
                    to * in_integrals[center],
                    axis,
                    factor,
                ));
            }
        }
        let mut others = [(0, 0, 0); 3];
        let rest = (0..4).filter(|&i| i != center);
        for (slot, i) in others.iter_mut().zip(rest) {
            *slot = (n_cart(l[i]), in_density[i], in_integrals[i]);
        }
        Self { terms, others }
    }

    fn sum(&self, density: &[f64], integrals: &[f64]) -> [f64; 3] {
        let mut sums = [0.0; 3];
        let [first, second, third] = self.others;
        for &(from, to, axis, factor) in &self.terms {
            let mut sum = 0.0;
            for i in 0..first.0 {
                for j in 0..second.0 {
                    let from = from + i * first.1 + j * second.1;
                    let to = to + i * first.2 + j * second.2;
                    for k in 0..third.0 {
                        sum += density[from + k * third.1] * integrals[to + k * third.2];
                    }
                }
            }
            sums[axis] += factor * sum;
        }
        sums
    }
}

/// Distance between neighbours of each of four indices, when they are stored in this order.
fn strides(order: [usize; 4], l: [u8; 4]) -> [usize; 4] {
    let mut strides = [0; 4];
    let mut stride = 1;
    for i in order.into_iter().rev() {
        strides[i] = stride;
        stride *= n_cart(l[i]);
    }
    strides
}
