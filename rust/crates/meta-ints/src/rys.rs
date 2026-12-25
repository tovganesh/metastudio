//! Rys quadrature, for shells of high angular momentum: Dupuis, Rys and King, J. Chem. Phys. 65,
//! 111 (1976), doi:10.1063/1.432807.
//!
//! With x = t², a two-electron integral is ∫₀¹ exp(-T t²) P(x) dt for a polynomial P, so a Gauss
//! rule with enough points for the weight exp(-T t²) is exact. At each point the integral is a
//! product of one-dimensional ones, which have short recurrences.

use std::f64::consts::PI;
use std::sync::{LazyLock, OnceLock};

use crate::engine::{Class, Primitive, Scratch, cartesian_powers};
use crate::simd::{LANES, Lanes, Vector};

/// (gg|gg) needs 9 points.
pub(crate) const MAX_ROOTS: usize = 9;

/// Beyond this T the weight has vanished at t = 1, and the rule is a scaled Gauss-Hermite one.
const HERMITE_FROM: f64 = 80.0;

/// Points of the Gauss-Legendre rule that stands in for the integral over t.
const GRID: usize = 48;

type Roots = [f64; MAX_ROOTS];

/// Points x and weights w with Σ w xᵐ = F_m(t) for m < 2n, where n is `N`.
///
/// Computing them takes microseconds, so below [`HERMITE_FROM`] they come from polynomials in t,
/// one for each unit of t, fitted to computed points on first use.
#[inline(always)]
fn roots<const N: usize>(t: f64) -> ([f64; N], [f64; N]) {
    let (mut x, mut w) = ([0.0; N], [0.0; N]);
    if t < HERMITE_FROM {
        let interval = t as usize;
        let u = 2.0 * (t - interval as f64) - 1.0;
        let table = FITS[N - 1].get_or_init(|| fit(N));
        let size = 2 * N;
        let terms = &table[interval * TERMS * size..(interval + 1) * TERMS * size];
        for term in terms.chunks_exact(size) {
            for i in 0..N {
                x[i] = x[i] * u + term[i];
                w[i] = w[i] * u + term[N + i];
            }
        }
    } else {
        let (points, weights) = &HERMITE[N - 1];
        let scale = 1.0 / t.sqrt();
        for i in 0..N {
            x[i] = points[i] / t;
            w[i] = weights[i] * scale;
        }
    }
    (x, w)
}

/// Coefficients of each polynomial in [`roots`].
const TERMS: usize = 12;

/// For each n: interval, power from the highest down, then n points and n weights.
static FITS: [OnceLock<Vec<f64>>; MAX_ROOTS] = [const { OnceLock::new() }; MAX_ROOTS];

/// Interpolates points and weights at Chebyshev points of each interval.
fn fit(n: usize) -> Vec<f64> {
    let angle = |j: usize| PI * (j as f64 + 0.5) / TERMS as f64;
    // chebyshev[k] holds the coefficients of T_k, lowest power first.
    let mut chebyshev = [[0.0; TERMS]; TERMS];
    chebyshev[0][0] = 1.0;
    chebyshev[1][1] = 1.0;
    for k in 2..TERMS {
        for i in 0..TERMS {
            let raised = if i > 0 {
                2.0 * chebyshev[k - 1][i - 1]
            } else {
                0.0
            };
            chebyshev[k][i] = raised - chebyshev[k - 2][i];
        }
    }
    let mut table = Vec::new();
    for interval in 0..HERMITE_FROM as usize {
        let samples: Vec<Vec<f64>> = (0..TERMS)
            .map(|j| {
                let (x, w) = compute_roots(n, interval as f64 + 0.5 + 0.5 * angle(j).cos());
                [&x[..n], &w[..n]].concat()
            })
            .collect();
        for power in (0..TERMS).rev() {
            for i in 0..2 * n {
                let mut coefficient = 0.0;
                for k in power..TERMS {
                    let sum: f64 = (0..TERMS)
                        .map(|j| samples[j][i] * (k as f64 * angle(j)).cos())
                        .sum();
                    let share = if k == 0 { 1.0 } else { 2.0 } / TERMS as f64;
                    coefficient += share * sum * chebyshev[k][power];
                }
                table.push(coefficient);
            }
        }
    }
    table
}

/// The points and weights for t below [`HERMITE_FROM`], points in ascending order.
fn compute_roots(n: usize, t: f64) -> (Roots, Roots) {
    // Recurrence coefficients of the polynomials orthogonal on the grid, by Stieltjes' procedure.
    let grid = &*LEGENDRE;
    let weight = grid.map(|(u, w)| w * (-t * u * u).exp());
    let mut previous = [0.0; GRID];
    let mut current = [1.0; GRID];
    let mut norm = 1.0;
    let (mut diagonal, mut off) = ([0.0; MAX_ROOTS], [0.0; MAX_ROOTS]);
    let mut total = 0.0;
    for k in 0..n {
        let (mut sum, mut first) = (0.0, 0.0);
        for i in 0..GRID {
            let x = grid[i].0 * grid[i].0;
            let square = weight[i] * current[i] * current[i];
            sum += square;
            first += x * square;
        }
        let beta = if k == 0 {
            total = sum;
            0.0
        } else {
            off[k - 1] = (sum / norm).sqrt();
            sum / norm
        };
        diagonal[k] = first / sum;
        norm = sum;
        for i in 0..GRID {
            let x = grid[i].0 * grid[i].0;
            let next = (x - diagonal[k]) * current[i] - beta * previous[i];
            previous[i] = current[i];
            current[i] = next;
        }
    }
    let first: Roots = diagonalize(&mut diagonal[..n], &mut off[..n]);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| diagonal[i].total_cmp(&diagonal[j]));
    let (mut x, mut w) = ([0.0; MAX_ROOTS], [0.0; MAX_ROOTS]);
    for (slot, i) in order.into_iter().enumerate() {
        x[slot] = diagonal[i];
        w[slot] = total * first[i] * first[i];
    }
    (x, w)
}

/// Eigenvalues of a symmetric tridiagonal matrix, left in `d`, and the first component of each
/// eigenvector, by the QL method with implicit shifts. `e[i]` couples i and i + 1.
fn diagonalize<const N: usize>(d: &mut [f64], e: &mut [f64]) -> [f64; N] {
    let n = d.len();
    let mut z = [0.0; N];
    z[0] = 1.0;
    e[n - 1] = 0.0;
    for l in 0..n {
        loop {
            let m = (l..n - 1)
                .find(|&m| e[m].abs() <= f64::EPSILON * 0.5 * (d[m].abs() + d[m + 1].abs()))
                .unwrap_or(n - 1);
            if m == l {
                break;
            }
            let mut g = (d[l + 1] - d[l]) / (2.0 * e[l]);
            g = d[m] - d[l] + e[l] / (g + g.hypot(1.0).copysign(g));
            let (mut s, mut c, mut p) = (1.0, 1.0, 0.0);
            let mut split = false;
            for i in (l..m).rev() {
                let f = s * e[i];
                let b = c * e[i];
                let r = f.hypot(g);
                e[i + 1] = r;
                if r == 0.0 {
                    d[i + 1] -= p;
                    split = true;
                    break;
                }
                s = f / r;
                c = g / r;
                g = d[i + 1] - p;
                let r = (d[i] - g) * s + 2.0 * c * b;
                p = s * r;
                d[i + 1] = g + p;
                g = c * r - b;
                (z[i], z[i + 1]) = (c * z[i] - s * z[i + 1], s * z[i] + c * z[i + 1]);
            }
            e[m] = 0.0;
            if !split {
                d[l] -= p;
                e[l] = g;
            }
        }
    }
    z
}

/// Points and weights of the Gauss-Legendre rule on 0 to 1.
static LEGENDRE: LazyLock<[(f64, f64); GRID]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let mut x = (PI * (i as f64 + 0.75) / (GRID as f64 + 0.5)).cos();
        let mut slope = 0.0;
        for _ in 0..10 {
            let (mut p, mut below) = (1.0, 0.0);
            for k in 1..=GRID {
                let k = k as f64;
                (p, below) = (((2.0 * k - 1.0) * x * p - (k - 1.0) * below) / k, p);
            }
            slope = GRID as f64 * (x * p - below) / (x * x - 1.0);
            x -= p / slope;
        }
        (0.5 * (1.0 + x), 1.0 / ((1.0 - x * x) * slope * slope))
    })
});

/// For each n, y² and weights of the positive points of the Gauss-Hermite rule with 2n points.
static HERMITE: LazyLock<[(Roots, Roots); MAX_ROOTS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let size = 2 * (i + 1);
        let mut y = [0.0; 2 * MAX_ROOTS];
        let mut off: [f64; 2 * MAX_ROOTS] = std::array::from_fn(|k| (0.5 * (k + 1) as f64).sqrt());
        let z: [f64; 2 * MAX_ROOTS] = diagonalize(&mut y[..size], &mut off[..size]);
        let (mut x, mut w) = ([0.0; MAX_ROOTS], [0.0; MAX_ROOTS]);
        let positive = (0..size).filter(|&k| y[k] > 0.0);
        for (slot, k) in positive.enumerate() {
            x[slot] = y[k] * y[k];
            w[slot] = PI.sqrt() * z[k] * z[k];
        }
        (x, w)
    })
});

/// Adds one primitive quartet's Cartesian integrals to `scratch.block`, bra by ket.
///
/// `t` is the argument of the Boys function.
#[inline(always)]
pub(crate) fn add_primitive<V: Vector>(
    class: &Class,
    primitive: &Primitive<V>,
    t: V,
    prefactor: V,
    scratch: &mut Scratch,
) {
    macro_rules! with_roots {
        ($($n:literal)*) => {
            match class.total() / 2 + 1 {
                $($n => add_with_roots::<V, $n>(class, primitive, t, prefactor, scratch),)*
                n => unreachable!("{n} roots"),
            }
        };
    }
    with_roots!(1 2 3 4 5 6 7 8 9);
}

#[inline(always)]
fn add_with_roots<V: Vector, const R: usize>(
    class: &Class,
    primitive: &Primitive<V>,
    t: V,
    prefactor: V,
    scratch: &mut Scratch,
) {
    let mut arguments = Lanes::default();
    t.store(&mut arguments);
    let (mut x, mut w) = ([Lanes::default(); R], [Lanes::default(); R]);
    for lane in 0..LANES {
        let (points, weights) = roots::<R>(arguments.0[lane]);
        for r in 0..R {
            x[r].0[lane] = points[r];
            w[r].0[lane] = weights[r];
        }
    }

    let [la, lb, lc, ld] = class.l;
    let (c_step, bra_size) = (ld + 1, (la + 1) * (lb + 1));
    let ket_size = (lc + 1) * c_step;
    // Steps in the lists of one-dimensional integrals that lower one power by one.
    let (a_step, b_step) = ((lb + 1) * ket_size, ket_size);
    let Scratch { block, lines, .. } = scratch;

    let mut half_p = [V::splat(0.0); R];
    let (mut half_q, mut half_pq) = (half_p, half_p);
    for r in 0..R {
        let x = V::load(&x[r]);
        half_p[r] = primitive.half_p - primitive.half_p * primitive.rho_p * x;
        half_q[r] = primitive.half_q - primitive.half_q * primitive.rho_q * x;
        half_pq[r] = primitive.half_pq * x;
    }
    for axis in 0..3 {
        let line = &mut lines[axis].as_chunks_mut::<R>().0[..bra_size * ket_size];
        let to_a = shift(&x, primitive.pa[axis], primitive.wp[axis]);
        let to_b = shift(&x, primitive.pb[axis], primitive.wp[axis]);
        let to_c = shift(&x, primitive.qc[axis], primitive.wq[axis]);
        let to_d = shift(&x, primitive.qd[axis], primitive.wq[axis]);
        // One coordinate carries the weight and the prefactor.
        for r in 0..R {
            let start = if axis == 2 {
                V::load(&w[r]) * prefactor
            } else {
                V::splat(1.0)
            };
            start.store(&mut line[0][r]);
        }
        // Each integral from lower ones, raising the power on its own center. Raising all of
        // them on A and C and moving them to B and D afterwards takes fewer steps, but loses
        // digits when the charge sits close to B or D.
        for a in 0..=la {
            for b in 0..=lb {
                for c in 0..=lc {
                    for d in 0..=ld {
                        let here = a * a_step + b * b_step + c * c_step + d;
                        // The power that is raised, and the lower powers that it couples to.
                        let (center, step, same, others) = if d > 0 {
                            (&to_d, 1, &half_q, [(c, c_step), (d - 1, 1)])
                        } else if c > 0 {
                            (&to_c, c_step, &half_q, [(c - 1, c_step), (0, 0)])
                        } else if b > 0 {
                            (&to_b, b_step, &half_p, [(a, a_step), (b - 1, b_step)])
                        } else if a > 0 {
                            (&to_a, a_step, &half_p, [(a - 1, a_step), (0, 0)])
                        } else {
                            continue;
                        };
                        let from = here - step;
                        let mut value = [V::splat(0.0); R];
                        for r in 0..R {
                            value[r] = center[r] * V::load(&line[from][r]);
                        }
                        let coupled = [
                            (others[0], same),
                            (others[1], same),
                            ((a, a_step), &half_pq),
                            ((b, b_step), &half_pq),
                        ];
                        // The bra and the ket only couple when a power of the ket is raised.
                        let count = if c + d > 0 { 4 } else { 2 };
                        for &((power, step), factor) in &coupled[..count] {
                            if power > 0 {
                                let power = V::splat(power as f64);
                                for r in 0..R {
                                    let lower = V::load(&line[from - step][r]);
                                    value[r] = (power * factor[r]).mul_add(lower, value[r]);
                                }
                            }
                        }
                        for r in 0..R {
                            value[r].store(&mut line[here][r]);
                        }
                    }
                }
            }
        }
    }

    let [xs, ys, zs] = lines.each_ref().map(|line| line.as_chunks::<R>().0);
    let kets = component_pairs(lc, ld);
    let mut slots = block.iter_mut();
    for i in component_pairs(la, lb) {
        let [xs, ys, zs] = [(xs, 0), (ys, 1), (zs, 2)]
            .map(|(line, k)| &line[i[k] * ket_size..(i[k] + 1) * ket_size]);
        for (j, slot) in kets.iter().zip(&mut slots) {
            let (x, y, z) = (&xs[j[0]], &ys[j[1]], &zs[j[2]]);
            let mut sum = V::load(slot);
            for r in 0..R {
                sum = (V::load(&x[r]) * V::load(&y[r])).mul_add(V::load(&z[r]), sum);
            }
            sum.store(slot);
        }
    }
}

/// Distance from a center, `from`, plus x times that to the common center, `to_w`.
#[inline(always)]
fn shift<V: Vector, const R: usize>(x: &[Lanes; R], from: V, to_w: V) -> [V; R] {
    let mut shift = [from; R];
    for r in 0..R {
        shift[r] = V::load(&x[r]).mul_add(to_w, from);
    }
    shift
}

/// For every pair of Cartesian functions, the place of its powers of x, y and z among the
/// (first power, second power) pairs.
fn component_pairs(first: usize, second: usize) -> &'static [[usize; 3]] {
    const SIDE: usize = meta_basis::MAX_L as usize + 1;
    static PAIRS: LazyLock<Vec<Vec<[usize; 3]>>> = LazyLock::new(|| {
        (0..SIDE * SIDE)
            .map(|n| {
                let (first, second) = (n / SIDE, n % SIDE);
                let second_powers = cartesian_powers(second);
                cartesian_powers(first)
                    .into_iter()
                    .flat_map(|a| {
                        second_powers
                            .iter()
                            .map(move |b| [0, 1, 2].map(|k| a[k] * (second + 1) + b[k]))
                    })
                    .collect()
            })
            .collect()
    });
    &PAIRS[first * SIDE + second]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boys;

    /// Largest relative error of the moments that an N-point rule must reproduce.
    fn error<const N: usize>(t: f64) -> f64 {
        let mut exact = [0.0; 2 * MAX_ROOTS];
        boys(2 * MAX_ROOTS - 1, t, &mut exact);
        let (x, w) = roots::<N>(t);
        let errors = (0..2 * N).map(|m| {
            let sum: f64 = (0..N).map(|i| w[i] * x[i].powi(m as i32)).sum();
            (sum / exact[m] - 1.0).abs()
        });
        errors.fold(0.0, f64::max)
    }

    #[test]
    fn rys_moments() {
        let special = [0.0, 1e-8, 0.5, 20.0, 79.9, 80.1, 1000.0];
        let sweep = (0..900).map(|i| 0.0937 * f64::from(i));
        for t in sweep.chain(special) {
            let errors = [
                error::<1>(t),
                error::<2>(t),
                error::<3>(t),
                error::<4>(t),
                error::<5>(t),
                error::<6>(t),
                error::<7>(t),
                error::<8>(t),
                error::<9>(t),
            ];
            assert!(errors.iter().all(|e| *e <= 2e-13), "t = {t}: {errors:?}");
        }
    }
}
