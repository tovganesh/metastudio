//! Slow integrals that check the fast ones. Never use them in a calculation.
//!
//! They follow McMurchie and Davidson, J. Comput. Phys. 26, 218 (1978),
//! doi:10.1016/0021-9991(78)90092-X: each product of two Gaussians is written as a sum of
//! Hermite Gaussians, one pair of primitives at a time. To catch mistakes they share no code
//! with the rest of this crate, not even the Boys function.
//!
//! Blocks are row major, with the last shell's functions running fastest.

use std::f64::consts::PI;

use meta_basis::{AngularKind, Shell, cart_scale, cart_to_sph, n_cart, n_sph};

/// ⟨a|b⟩
pub fn overlap(a: &Shell, b: &Shell, kind: AngularKind) -> Vec<f64> {
    let block = one_electron(a, b, |pair, i, j| {
        (0..3).map(|k| pair.overlap(k, i[k], j[k])).product()
    });
    in_kind(block, &[a, b], kind)
}

/// ⟨a| -½∇² |b⟩
pub fn kinetic(a: &Shell, b: &Shell, kind: AngularKind) -> Vec<f64> {
    let block = one_electron(a, b, |pair, i, j| {
        let s = [0, 1, 2].map(|k| pair.overlap(k, i[k], j[k]));
        let t = [0, 1, 2].map(|k| pair.kinetic(k, i[k], j[k]));
        t[0] * s[1] * s[2] + s[0] * t[1] * s[2] + s[0] * s[1] * t[2]
    });
    in_kind(block, &[a, b], kind)
}

/// ⟨a| -Σ Z/|r - R| |b⟩, the attraction of an electron to positive charges Z at R.
pub fn nuclear(a: &Shell, b: &Shell, kind: AngularKind, charges: &[(f64, [f64; 3])]) -> Vec<f64> {
    let mut block = vec![0.0; n_cart(a.l) * n_cart(b.l)];
    let order = usize::from(a.l + b.l);
    let terms = hermite_terms(order);
    for pair in primitive_pairs(a, b) {
        let rows = pair.expansions(a, b, &terms);
        for (charge, position) in charges {
            let r = HermiteCoulomb::new(order, pair.p, separation(pair.center, *position));
            for (slot, row) in block.iter_mut().zip(&rows) {
                let sum: f64 = row.iter().zip(&terms).map(|(e, t)| e * r.get(*t)).sum();
                *slot -= charge * 2.0 * PI / pair.p * sum;
            }
        }
    }
    in_kind(block, &[a, b], kind)
}

/// (ab|cd) in chemists' notation.
pub fn eri(a: &Shell, b: &Shell, c: &Shell, d: &Shell, kind: AngularKind) -> Vec<f64> {
    let (bra_order, ket_order) = (usize::from(a.l + b.l), usize::from(c.l + d.l));
    let (bra_terms, ket_terms) = (hermite_terms(bra_order), hermite_terms(ket_order));
    let ket_size = n_cart(c.l) * n_cart(d.l);
    let mut block = vec![0.0; n_cart(a.l) * n_cart(b.l) * ket_size];
    for bra in primitive_pairs(a, b) {
        let bra_rows = bra.expansions(a, b, &bra_terms);
        for ket in primitive_pairs(c, d) {
            let ket_rows = ket.expansions(c, d, &ket_terms);
            let (p, q) = (bra.p, ket.p);
            let r = HermiteCoulomb::new(
                bra_order + ket_order,
                p * q / (p + q),
                separation(bra.center, ket.center),
            );
            let factor = 2.0 * PI.powf(2.5) / (p * q * (p + q).sqrt());
            for (row, slots) in bra_rows.iter().zip(block.chunks_mut(ket_size)) {
                // The bra charge cloud against each Hermite function of the ket.
                let potential: Vec<f64> = ket_terms
                    .iter()
                    .map(|&[t, u, v]| {
                        let sign = if (t + u + v) % 2 == 0 {
                            factor
                        } else {
                            -factor
                        };
                        let terms = row.iter().zip(&bra_terms);
                        let sum: f64 = terms
                            .map(|(e, term)| e * r.get([term[0] + t, term[1] + u, term[2] + v]))
                            .sum();
                        sign * sum
                    })
                    .collect();
                for (slot, ket_row) in slots.iter_mut().zip(&ket_rows) {
                    *slot += ket_row
                        .iter()
                        .zip(&potential)
                        .map(|(e, v)| e * v)
                        .sum::<f64>();
                }
            }
        }
    }
    in_kind(block, &[a, b, c, d], kind)
}

/// The product of two primitives.
struct PrimitivePair {
    /// Product of the contraction coefficients.
    coefficient: f64,
    /// Exponent of b.
    b: f64,
    /// Sum of the exponents.
    p: f64,
    center: [f64; 3],
    /// For x, y and z: `e[k][i][j][t]` expands xₐⁱ x_bʲ in Hermite Gaussians of order t.
    /// `j` runs two past the shell's own l, as the kinetic energy needs.
    e: [Vec<Vec<Vec<f64>>>; 3],
}

fn primitive_pairs(a: &Shell, b: &Shell) -> Vec<PrimitivePair> {
    let mut pairs = Vec::new();
    for (&exp_a, &coef_a) in a.exps.iter().zip(&a.coefs) {
        for (&exp_b, &coef_b) in b.exps.iter().zip(&b.coefs) {
            let p = exp_a + exp_b;
            let e = [0, 1, 2].map(|k| {
                let distance = a.center[k] - b.center[k];
                expansion(
                    usize::from(a.l),
                    usize::from(b.l) + 2,
                    exp_a,
                    exp_b,
                    distance,
                )
            });
            pairs.push(PrimitivePair {
                coefficient: coef_a * coef_b,
                b: exp_b,
                p,
                center: [0, 1, 2].map(|k| (exp_a * a.center[k] + exp_b * b.center[k]) / p),
                e,
            });
        }
    }
    pairs
}

impl PrimitivePair {
    /// ∫ xₐⁱ x_bʲ exp(…) dx along axis k. Only the Hermite Gaussian of order 0 has an area.
    fn overlap(&self, k: usize, i: usize, j: usize) -> f64 {
        self.e[k][i][j][0] * (PI / self.p).sqrt()
    }

    /// The same with -½ d²/dx² applied to b.
    fn kinetic(&self, k: usize, i: usize, j: usize) -> f64 {
        let b = self.b;
        let mut value = -2.0 * b * b * self.overlap(k, i, j + 2)
            + b * (2 * j + 1) as f64 * self.overlap(k, i, j);
        if j >= 2 {
            value -= 0.5 * (j * (j - 1)) as f64 * self.overlap(k, i, j - 2);
        }
        value
    }

    /// For each pair of Cartesian functions, its coefficient for every Hermite function.
    fn expansions(&self, a: &Shell, b: &Shell, terms: &[[usize; 3]]) -> Vec<Vec<f64>> {
        let mut rows = Vec::new();
        for (i, scale_a) in powers(a.l).into_iter().zip(cart_scale(a.l)) {
            for (j, scale_b) in powers(b.l).into_iter().zip(cart_scale(b.l)) {
                let row = terms.iter().map(|t| {
                    let e: f64 = (0..3)
                        .map(|k| self.e[k][i[k]][j[k]].get(t[k]).copied().unwrap_or(0.0))
                        .product();
                    self.coefficient * scale_a * scale_b * e
                });
                rows.push(row.collect());
            }
        }
        rows
    }
}

/// Hermite expansion coefficients of xₐⁱ x_bʲ for i ≤ la, j ≤ lb, with `distance` = A - B.
fn expansion(la: usize, lb: usize, a: f64, b: f64, distance: f64) -> Vec<Vec<Vec<f64>>> {
    let p = a + b;
    let raise = |old: &[f64], to_center: f64| -> Vec<f64> {
        let at = |t: usize| old.get(t).copied().unwrap_or(0.0);
        (0..=old.len())
            .map(|t| {
                let lower = if t == 0 { 0.0 } else { at(t - 1) };
                lower / (2.0 * p) + to_center * at(t) + (t + 1) as f64 * at(t + 1)
            })
            .collect()
    };
    let mut table = vec![vec![Vec::new(); lb + 1]; la + 1];
    table[0][0] = vec![(-a * b / p * distance * distance).exp()];
    for i in 0..=la {
        if i > 0 {
            table[i][0] = raise(&table[i - 1][0], -b / p * distance);
        }
        for j in 1..=lb {
            table[i][j] = raise(&table[i][j - 1], a / p * distance);
        }
    }
    table
}

/// The Coulomb potential of a Hermite Gaussian and its derivatives, R_{tuv}.
struct HermiteCoulomb {
    side: usize,
    values: Vec<f64>,
}

impl HermiteCoulomb {
    /// All R_{tuv} with t + u + v ≤ `order`.
    fn new(order: usize, alpha: f64, r: [f64; 3]) -> Self {
        let side = order + 1;
        let place = |[t, u, v]: [usize; 3]| (t * side + u) * side + v;
        let boys = boys_series(order, alpha * r.iter().map(|x| x * x).sum::<f64>());
        // Auxiliary integrals of order n, from the highest down to 0.
        let mut values = vec![0.0; side.pow(3)];
        for n in (0..=order).rev() {
            let mut next = vec![0.0; side.pow(3)];
            next[0] = (-2.0 * alpha).powi(n as i32) * boys[n];
            for term in hermite_terms(order - n).into_iter().skip(1) {
                // Lower the first index that is not zero.
                let k = (0..3)
                    .find(|&k| term[k] > 0)
                    .expect("only the first is 000");
                let mut lower = term;
                lower[k] -= 1;
                let mut value = r[k] * values[place(lower)];
                if lower[k] > 0 {
                    let factor = lower[k] as f64;
                    lower[k] -= 1;
                    value += factor * values[place(lower)];
                }
                next[place(term)] = value;
            }
            values = next;
        }
        Self { side, values }
    }

    fn get(&self, [t, u, v]: [usize; 3]) -> f64 {
        self.values[(t * self.side + u) * self.side + v]
    }
}

/// F_0(t) to F_{order}(t), each summed on its own.
fn boys_series(order: usize, t: f64) -> Vec<f64> {
    (0..=order)
        .map(|m| {
            if t > 100.0 {
                // The integral from 0 to infinity; the missing tail is below 1e-24 of it.
                let odd: f64 = (1..=m).map(|k| (2 * k - 1) as f64 / (2.0 * t)).product();
                return 0.5 * (PI / t).sqrt() * odd;
            }
            let (mut term, mut sum, mut n) = (1.0 / (2 * m + 1) as f64, 0.0, 2 * m + 1);
            while sum + term != sum {
                sum += term;
                n += 2;
                term *= 2.0 * t / n as f64;
            }
            sum * (-t).exp()
        })
        .collect()
}

/// Every [t, u, v] with t + u + v ≤ `order`, starting with [0, 0, 0].
fn hermite_terms(order: usize) -> Vec<[usize; 3]> {
    let mut terms = Vec::new();
    for t in 0..=order {
        for u in 0..=order - t {
            for v in 0..=order - t - u {
                terms.push([t, u, v]);
            }
        }
    }
    terms
}

/// Powers of x, y and z in the order xx, xy, xz, yy, yz, zz.
fn powers(l: u8) -> Vec<[usize; 3]> {
    let l = usize::from(l);
    let mut list = Vec::new();
    for x in (0..=l).rev() {
        for y in (0..=l - x).rev() {
            list.push([x, y, l - x - y]);
        }
    }
    list
}

fn separation(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|k| a[k] - b[k])
}

/// Sums a primitive integral over the contraction, for every pair of Cartesian functions.
fn one_electron(
    a: &Shell,
    b: &Shell,
    integral: impl Fn(&PrimitivePair, [usize; 3], [usize; 3]) -> f64,
) -> Vec<f64> {
    let pairs = primitive_pairs(a, b);
    let mut block = Vec::new();
    for (i, scale_a) in powers(a.l).into_iter().zip(cart_scale(a.l)) {
        for (j, scale_b) in powers(b.l).into_iter().zip(cart_scale(b.l)) {
            let sum: f64 = pairs
                .iter()
                .map(|p| p.coefficient * integral(p, i, j))
                .sum();
            block.push(scale_a * scale_b * sum);
        }
    }
    block
}

/// Turns a Cartesian block into the kind asked for, one index at a time.
fn in_kind(mut block: Vec<f64>, shells: &[&Shell], kind: AngularKind) -> Vec<f64> {
    if kind == AngularKind::Cartesian {
        return block;
    }
    // Transform the first index and move it to the end; after all of them the order is back.
    for shell in shells {
        let (from, to) = (n_cart(shell.l), n_sph(shell.l));
        let matrix = cart_to_sph(shell.l);
        let rest = block.len() / from;
        let mut next = vec![0.0; rest * to];
        for i in 0..from {
            for r in 0..rest {
                for m in 0..to {
                    next[r * to + m] += matrix[m * from + i] * block[i * rest + r];
                }
            }
        }
        block = next;
    }
    block
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use approx::{assert_abs_diff_eq, assert_relative_eq};
    use meta_basis::AngularKind::{Cartesian, Spherical};
    use meta_basis::{Shell, cart_scale, n_cart, n_sph};

    use super::*;

    /// A small fixed sequence of numbers from 0 to 1.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1_u64 << 53) as f64
        }

        fn between(&mut self, low: f64, high: f64) -> f64 {
            low + (high - low) * self.next()
        }

        /// A normalized shell with two primitives, diffuse enough to overlap its neighbours.
        fn shell(&mut self, l: u8) -> Shell {
            let exps = (0..2).map(|_| 0.1 * 30_f64.powf(self.next())).collect();
            let coefs = vec![self.between(0.2, 1.0), self.between(0.2, 1.0)];
            let mut shell = plain(l, [0.0; 3].map(|_| self.between(-1.5, 1.5)), exps, coefs);
            let norm = overlap(&shell, &shell, Cartesian)[0].sqrt();
            shell.coefs.iter_mut().for_each(|c| *c /= norm);
            shell
        }
    }

    fn plain(l: u8, center: [f64; 3], exps: Vec<f64>, coefs: Vec<f64>) -> Shell {
        Shell {
            atom: 0,
            l,
            center,
            exps,
            coefs,
            offset: 0,
        }
    }

    fn at(shell: &Shell, center: [f64; 3]) -> Shell {
        Shell {
            center,
            ..shell.clone()
        }
    }

    fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
    }

    /// Center of the product of two Gaussians.
    fn middle(a: f64, x: [f64; 3], b: f64, y: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|k| (a * x[k] + b * y[k]) / (a + b))
    }

    /// The plan's order, written out rather than computed.
    const D: [[i32; 3]; 6] = [
        [2, 0, 0],
        [1, 1, 0],
        [1, 0, 1],
        [0, 2, 0],
        [0, 1, 1],
        [0, 0, 2],
    ];
    const F: [[i32; 3]; 10] = [
        [3, 0, 0],
        [2, 1, 0],
        [2, 0, 1],
        [1, 2, 0],
        [1, 1, 1],
        [1, 0, 2],
        [0, 3, 0],
        [0, 2, 1],
        [0, 1, 2],
        [0, 0, 3],
    ];

    const A: [f64; 3] = [0.1, -0.4, 0.7];
    const B: [f64; 3] = [-0.8, 0.3, 0.2];
    const C: [f64; 3] = [0.5, 0.9, -0.6];
    const E: [f64; 3] = [-0.3, -1.1, 0.4];

    #[test]
    fn boys_matches_the_fast_one() {
        // Two different methods, with their switches at 100 and 36.
        for t in [0.0, 1e-9, 0.3, 7.77, 35.9, 36.1, 80.0, 99.9, 100.1, 5000.0] {
            let slow = boys_series(17, t);
            let mut fast = [0.0; 18];
            crate::boys(17, t, &mut fast);
            for m in 0..=17 {
                assert_relative_eq!(slow[m], fast[m], max_relative = 1e-13);
            }
        }
    }

    #[test]
    fn ssss_closed_form() {
        let [a, b, c, d] = [0.7, 1.9, 0.4, 3.1];
        let shell = |exp, center| plain(0, center, vec![exp], vec![1.0]);
        let value = eri(
            &shell(a, A),
            &shell(b, B),
            &shell(c, C),
            &shell(d, E),
            Cartesian,
        );
        let (p, q) = (a + b, c + d);
        let k_ab = (-a * b / p * distance_squared(A, B)).exp();
        let k_cd = (-c * d / q * distance_squared(C, E)).exp();
        let r2 = distance_squared(middle(a, A, b, B), middle(c, C, d, E));
        let mut f0 = [0.0];
        crate::boys(0, p * q / (p + q) * r2, &mut f0);
        let expected = 2.0 * PI.powf(2.5) / (p * q * (p + q).sqrt()) * k_ab * k_cd * f0[0];
        assert_eq!(value.len(), 1);
        assert_abs_diff_eq!(value[0], expected, epsilon = 1e-13);
    }

    #[test]
    fn nuclear_closed_form() {
        let (a, b) = (0.7, 1.9);
        let shell = |exp, center| plain(0, center, vec![exp], vec![1.0]);
        let charges = [(8.0, C), (1.0, E)];
        let value = nuclear(&shell(a, A), &shell(b, B), Cartesian, &charges);
        let p = a + b;
        let mut expected = 0.0;
        for (charge, position) in charges {
            let mut f0 = [0.0];
            crate::boys(
                0,
                p * distance_squared(middle(a, A, b, B), position),
                &mut f0,
            );
            expected -= charge * 2.0 * PI / p * f0[0];
        }
        expected *= (-a * b / p * distance_squared(A, B)).exp();
        assert_abs_diff_eq!(value[0], expected, epsilon = 1e-13);
    }

    #[test]
    fn numerical_overlap() {
        // The trapezoid rule converges exponentially for Gaussians.
        let d = plain(2, A, vec![0.6, 1.3], vec![0.8, 0.5]);
        let f = plain(3, B, vec![0.5, 0.9], vec![0.4, 0.7]);
        let step = 0.25;
        let mut expected = vec![0.0; 60];
        let values = |shell: &Shell, powers: &[[i32; 3]], r: [f64; 3]| -> Vec<f64> {
            let x = [0, 1, 2].map(|k| r[k] - shell.center[k]);
            let r2: f64 = x.iter().map(|x| x * x).sum();
            let primitives = shell.exps.iter().zip(&shell.coefs);
            let radial: f64 = primitives.map(|(a, c)| c * (-a * r2).exp()).sum();
            let scaled = powers.iter().zip(cart_scale(shell.l));
            scaled
                .map(|(p, scale)| radial * scale * (0..3).map(|k| x[k].powi(p[k])).product::<f64>())
                .collect()
        };
        for i in -32..=32 {
            for j in -32..=32 {
                for k in -32..=32 {
                    let r = [i, j, k].map(|n| f64::from(n) * step);
                    let (d, f) = (values(&d, &D, r), values(&f, &F, r));
                    for (n, slot) in expected.iter_mut().enumerate() {
                        *slot += d[n / 10] * f[n % 10] * step.powi(3);
                    }
                }
            }
        }
        for (value, expected) in overlap(&d, &f, Cartesian).iter().zip(expected) {
            assert_abs_diff_eq!(*value, expected, epsilon = 1e-8);
        }
    }

    /// Fourth-order finite difference of a block along one axis of one center.
    fn derivative(block: impl Fn([f64; 3]) -> Vec<f64>, center: [f64; 3], axis: usize) -> Vec<f64> {
        let h = 4e-3;
        let shifted = |n: f64| {
            let mut center = center;
            center[axis] += n * h;
            block(center)
        };
        let [a, b, c, d] = [-2.0, -1.0, 1.0, 2.0].map(shifted);
        (0..a.len())
            .map(|i| (a[i] - 8.0 * b[i] + 8.0 * c[i] - d[i]) / (12.0 * h))
            .collect()
    }

    /// Moving a Gaussian's center turns xⁱ into 2a xⁱ⁺¹ - i xⁱ⁻¹. Together with the closed forms
    /// for s functions this fixes the value of every integral with higher functions.
    fn check_raising(block: impl Fn(&Shell) -> Vec<f64>) {
        let exponent = 0.8;
        let p = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
        // Blocks of plain xⁱyʲzᵏ exp(-a r²): the scale factors are divided out.
        let raw = |l: u8, center| -> Vec<f64> {
            let values = block(&plain(l, center, vec![exponent], vec![1.0]));
            let rest = values.len() / n_cart(l);
            let scale = cart_scale(l);
            values
                .iter()
                .enumerate()
                .map(|(i, v)| v / scale[i / rest])
                .collect()
        };
        let (s, first, second, third) = (raw(0, A), raw(1, A), raw(2, A), raw(3, A));
        let rest = s.len();
        let index = |list: &[[i32; 3]], power: [i32; 3]| list.iter().position(|&q| q == power);
        for axis in 0..3 {
            let up = |mut power: [i32; 3], n: i32| {
                power[axis] += n;
                power
            };
            let from_s = derivative(|center| raw(0, center), A, axis);
            let from_d = derivative(|center| raw(2, center), A, axis);
            for k in 0..rest {
                let raised = index(&p, up([0; 3], 1)).unwrap();
                let expected = 2.0 * exponent * first[raised * rest + k];
                assert_abs_diff_eq!(from_s[k], expected, epsilon = 1e-8);
            }
            for (n, &power) in D.iter().enumerate() {
                let raised = index(&F, up(power, 1)).unwrap();
                for k in 0..rest {
                    let mut expected = 2.0 * exponent * third[raised * rest + k];
                    if let Some(lowered) = index(&p, up(power, -1)) {
                        expected -= f64::from(power[axis]) * first[lowered * rest + k];
                    }
                    assert_abs_diff_eq!(from_d[n * rest + k], expected, epsilon = 1e-8);
                }
            }
            // The same from p to d, where the lowered function is s.
            let from_p = derivative(|center| raw(1, center), A, axis);
            for (n, &power) in p.iter().enumerate() {
                let raised = index(&D, up(power, 1)).unwrap();
                for k in 0..rest {
                    let mut expected = 2.0 * exponent * second[raised * rest + k];
                    if n == axis {
                        expected -= s[k];
                    }
                    assert_abs_diff_eq!(from_p[n * rest + k], expected, epsilon = 1e-8);
                }
            }
        }
    }

    #[test]
    fn higher_integrals_follow_from_lower_ones() {
        let b = plain(1, B, vec![0.6, 1.7], vec![0.5, 0.3]);
        let c = plain(2, C, vec![0.9], vec![0.7]);
        let d = plain(1, E, vec![0.5], vec![0.6]);
        check_raising(|a| overlap(a, &b, Cartesian));
        check_raising(|a| kinetic(a, &b, Cartesian));
        check_raising(|a| nuclear(a, &b, Cartesian, &[(3.0, C), (1.0, E)]));
        check_raising(|a| eri(a, &b, &c, &d, Cartesian));
        // And on the other electron, whose Hermite functions carry a sign.
        check_raising(|a| {
            let block = eri(&b, &d, a, &c, Cartesian);
            // Bring the raised index to the front: (b d | a c) to (a c | b d).
            let (bra, ket) = (n_cart(1) * n_cart(1), n_cart(a.l) * n_cart(2));
            (0..ket)
                .flat_map(|k| (0..bra).map(move |b| (b, k)))
                .map(|(b, k)| block[b * ket + k])
                .collect()
        });
    }

    #[test]
    fn kinetic_is_the_laplacian_of_the_overlap() {
        // ∇² with respect to r equals ∇² with respect to the center of b.
        let a = plain(2, A, vec![0.6, 1.3], vec![0.8, 0.5]);
        let b = plain(3, B, vec![0.5, 0.9], vec![0.4, 0.7]);
        let mut expected = vec![0.0; 60];
        for axis in 0..3 {
            let slope = |center| derivative(|c| overlap(&a, &at(&b, c), Cartesian), center, axis);
            let curvature = derivative(slope, B, axis);
            for (slot, value) in expected.iter_mut().zip(curvature) {
                *slot -= 0.5 * value;
            }
        }
        for (value, expected) in kinetic(&a, &b, Cartesian).iter().zip(expected) {
            assert_abs_diff_eq!(*value, expected, epsilon = 1e-7);
        }
    }

    #[test]
    fn a_tight_charge_is_a_nucleus() {
        // An s-type charge cloud of total charge 1 with a huge exponent, seen from outside.
        let mut random = Random(3);
        let (a, b) = (random.shell(3), random.shell(2));
        let (half, total) = (5e9, 1e10_f64);
        let cloud = plain(0, C, vec![half], vec![(total / PI).powf(0.75)]);
        for kind in [Cartesian, Spherical] {
            let repulsion = eri(&a, &b, &cloud, &cloud, kind);
            let attraction = nuclear(&a, &b, kind, &[(1.0, C)]);
            assert_eq!(repulsion.len(), attraction.len());
            for (r, n) in repulsion.iter().zip(attraction) {
                assert_abs_diff_eq!(*r, -n, epsilon = 1e-8);
            }
        }
    }

    #[test]
    fn eri_symmetries() {
        let mut random = Random(1);
        for kind in [Cartesian, Spherical] {
            let shells = [1, 2, 0, 3].map(|l| random.shell(l));
            let size = |i: usize| match kind {
                Cartesian => n_cart(shells[i].l),
                Spherical => n_sph(shells[i].l),
            };
            let block = |o: [usize; 4]| {
                let [a, b, c, d] = o.map(|i| &shells[i]);
                eri(a, b, c, d, kind)
            };
            let reference = block([0, 1, 2, 3]);
            assert_eq!(reference.len(), (0..4).map(size).product::<usize>());
            assert!(reference.iter().any(|v| v.abs() > 1e-4));
            for order in [
                [1, 0, 2, 3],
                [0, 1, 3, 2],
                [1, 0, 3, 2],
                [2, 3, 0, 1],
                [3, 2, 0, 1],
                [2, 3, 1, 0],
                [3, 2, 1, 0],
            ] {
                let permuted = block(order);
                for (n, value) in reference.iter().enumerate() {
                    let mut rest = n;
                    let mut index = [0; 4];
                    for i in (0..4).rev() {
                        index[i] = rest % size(i);
                        rest /= size(i);
                    }
                    let place = order.iter().fold(0, |place, &i| place * size(i) + index[i]);
                    assert_abs_diff_eq!(*value, permuted[place], epsilon = 1e-12);
                }
            }
        }
    }

    #[test]
    fn translation_and_rotation() {
        let (sin, cos) = 0.7_f64.sin_cos();
        let (sin2, cos2) = 1.9_f64.sin_cos();
        let moved = |[x, y, z]: [f64; 3]| {
            let [x, y] = [cos * x - sin * y, sin * x + cos * y];
            let [y, z] = [cos2 * y - sin2 * z, sin2 * y + cos2 * z];
            [x + 3.0, y - 2.0, z + 5.0]
        };
        let size = |block: Vec<f64>| block.iter().map(|v| v * v).sum::<f64>();
        let mut random = Random(2);
        for ls in [[1, 2, 0, 3], [4, 1, 2, 2], [3, 0, 4, 1]] {
            let before = ls.map(|l| random.shell(l));
            let after = before.clone().map(|s| at(&s, moved(s.center)));
            let charges = [(2.0, C), (1.0, E)];
            let sizes = |[a, b, c, d]: &[Shell; 4], charges: &[(f64, [f64; 3])]| {
                [
                    size(eri(a, b, c, d, Spherical)),
                    size(overlap(a, b, Spherical)),
                    size(kinetic(a, b, Spherical)),
                    size(nuclear(a, b, Spherical, charges)),
                ]
            };
            let turned = charges.map(|(z, r)| (z, moved(r)));
            let pairs = sizes(&before, &charges)
                .into_iter()
                .zip(sizes(&after, &turned));
            for (x, y) in pairs {
                assert!(x > 1e-8, "too small to test: {x}");
                assert_relative_eq!(x, y, max_relative = 1e-11);
            }
        }
    }
}
