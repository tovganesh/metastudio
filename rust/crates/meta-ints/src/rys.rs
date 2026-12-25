//! Rys quadrature, for shells of high angular momentum: Dupuis, Rys and King, J. Chem. Phys. 65,
//! 111 (1976), doi:10.1063/1.432807.
//!
//! With x = t², a two-electron integral is ∫₀¹ exp(-T t²) P(x) dt for a polynomial P, so a Gauss
//! rule with enough points for the weight exp(-T t²) is exact. At each point the integral is a
//! product of one-dimensional ones, which have short recurrences.

use std::f64::consts::PI;
use std::sync::LazyLock;

use crate::engine::{Class, Primitive, Scratch, cartesian_powers};
use crate::simd::{LANES, Lanes, Vector};

/// (gg|gg) needs 9 points.
pub(crate) const MAX_ROOTS: usize = 9;

/// Beyond this T the weight has vanished at t = 1, and the rule is a scaled Gauss-Hermite one.
const HERMITE_FROM: f64 = 80.0;

/// Points of the Gauss-Legendre rule that stands in for the integral over t.
const GRID: usize = 48;

type Roots = [f64; MAX_ROOTS];

/// Points x and weights w with Σ w xᵐ = F_m(t) for m < 2n.
fn roots(n: usize, t: f64) -> (Roots, Roots) {
    if t >= HERMITE_FROM {
        let (mut x, mut w) = HERMITE[n - 1];
        for i in 0..n {
            x[i] /= t;
            w[i] /= t.sqrt();
        }
        return (x, w);
    }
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
    let first = diagonalize(&mut diagonal[..n], &mut off[..n]);
    (diagonal, first.map(|z| total * z * z))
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
        let (points, weights) = roots(R, arguments.0[lane]);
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
        let shift = |from: V, to_w: V| {
            let mut shift = [from; R];
            for r in 0..R {
                shift[r] = V::load(&x[r]).mul_add(to_w, from);
            }
            shift
        };
        let to_a = shift(primitive.pa[axis], primitive.wp[axis]);
        let to_b = shift(primitive.pb[axis], primitive.wp[axis]);
        let to_c = shift(primitive.qc[axis], primitive.wq[axis]);
        let to_d = shift(primitive.qd[axis], primitive.wq[axis]);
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
                        let mut add = |(power, step): (usize, usize), factor: &[V; R]| {
                            if power > 0 {
                                let power = V::splat(power as f64);
                                for r in 0..R {
                                    let lower = V::load(&line[from - step][r]);
                                    value[r] = (power * factor[r]).mul_add(lower, value[r]);
                                }
                            }
                        };
                        add(others[0], same);
                        add(others[1], same);
                        if c + d > 0 {
                            add((a, a_step), &half_pq);
                            add((b, b_step), &half_pq);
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
    use approx::assert_relative_eq;

    use super::*;
    use crate::boys;

    #[test]
    fn rys_moments() {
        for t in [0.0, 1e-8, 0.5, 20.0, 79.9, 80.1, 1000.0] {
            let mut exact = [0.0; 2 * MAX_ROOTS];
            boys(2 * MAX_ROOTS - 1, t, &mut exact);
            for n in 1..=MAX_ROOTS {
                let (x, w) = roots(n, t);
                for m in 0..2 * n {
                    let sum: f64 = (0..n).map(|i| w[i] * x[i].powi(m as i32)).sum();
                    assert_relative_eq!(sum, exact[m], max_relative = 2e-13);
                }
            }
        }
    }
}
