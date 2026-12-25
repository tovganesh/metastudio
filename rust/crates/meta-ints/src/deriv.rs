//! Derivatives of integrals with respect to the positions of the atoms, contracted with
//! densities as they are formed.
//!
//! The derivative of a Gaussian with respect to its center is 2α times the function with one more
//! power, minus the power times the function with one less.

use std::f64::consts::PI;

use faer::MatRef;
use meta_basis::{AngularKind, BasisSet, MAX_L, cart_scale, cart_to_sph, n_cart, n_sph};
use meta_mol::Molecule;
use rayon::prelude::*;

use crate::boys;
use crate::one_electron::{Line, POWERS, Pair, Primitive, shell_pairs};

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
