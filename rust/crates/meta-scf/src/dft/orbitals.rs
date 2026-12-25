//! Values of the basis functions, and of their derivatives, at points in space.

use meta_basis::{AngularKind, BasisSet, Shell, cart_scale, cart_to_sph, n_cart, n_sph};

/// A shell is left out where its functions are smaller than this.
const CUTOFF: f64 = 1e-12;

/// Value, first derivatives x, y, z, and second derivatives xx, xy, xz, yy, yz, zz.
pub(crate) const COMPONENTS: usize = 10;

/// The directions of each second derivative.
const SECOND: [(usize, usize); 6] = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];

/// How many derivatives are needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Order {
    Value,
    First,
    #[allow(dead_code)]
    Second,
}

impl Order {
    pub(crate) fn components(self) -> usize {
        match self {
            Self::Value => 1,
            Self::First => 4,
            Self::Second => COMPONENTS,
        }
    }
}

/// The shells of a basis set, ready to be evaluated.
pub(crate) struct Orbitals<'a> {
    shells: &'a [Shell],
    spherical: bool,
    /// Distance from the center beyond which a shell is left out.
    reach: Vec<f64>,
}

/// Values at a block of points. Each component holds one column of points for each function.
#[derive(Default)]
pub(crate) struct Values {
    pub(crate) functions: usize,
    pub(crate) components: [Vec<f64>; COMPONENTS],
    // Memory for one shell.
    offset: [Vec<f64>; 3],
    radial: [Vec<f64>; 3],
    powers: [Vec<Vec<f64>>; 3],
    function: [Vec<f64>; COMPONENTS],
}

impl<'a> Orbitals<'a> {
    pub(crate) fn new(basis: &'a BasisSet) -> Self {
        Self {
            shells: basis.shells(),
            spherical: basis.kind() == AngularKind::Spherical,
            reach: basis.shells().iter().map(reach).collect(),
        }
    }

    pub(crate) fn shells(&self) -> &[Shell] {
        self.shells
    }

    /// Number of functions in a shell.
    pub(crate) fn size(&self, shell: usize) -> usize {
        let l = self.shells[shell].l;
        if self.spherical { n_sph(l) } else { n_cart(l) }
    }

    /// The shells that matter somewhere in a box with these corners.
    pub(crate) fn near(&self, low: [f64; 3], high: [f64; 3]) -> Vec<usize> {
        let near = |i: &usize| {
            let center = self.shells[*i].center;
            let outside = [0, 1, 2].map(|k| (low[k] - center[k]).max(center[k] - high[k]).max(0.0));
            outside.iter().map(|x| x * x).sum::<f64>() < self.reach[*i].powi(2)
        };
        (0..self.shells.len()).filter(near).collect()
    }

    /// Evaluates some shells, one after another.
    pub(crate) fn evaluate(
        &self,
        points: &[[f64; 3]],
        shells: &[usize],
        order: Order,
        out: &mut Values,
    ) {
        out.functions = shells.iter().map(|shell| self.size(*shell)).sum();
        for component in &mut out.components[..order.components()] {
            component.clear();
            component.resize(points.len() * out.functions, 0.0);
        }
        let mut first = 0;
        for &shell in shells {
            self.shell(&self.shells[shell], points, order, first, out);
            first += self.size(shell);
        }
    }

    fn shell(
        &self,
        shell: &Shell,
        points: &[[f64; 3]],
        order: Order,
        first: usize,
        out: &mut Values,
    ) {
        let n = points.len();
        let l = usize::from(shell.l);
        for k in 0..3 {
            out.offset[k].clear();
            out.offset[k].extend(points.iter().map(|p| p[k] - shell.center[k]));
            let powers = &mut out.powers[k];
            powers.resize_with(powers.len().max(l + 1), Vec::new);
            powers[0].clear();
            powers[0].resize(n, 1.0);
            for power in 1..=l {
                let (done, rest) = powers.split_at_mut(power);
                rest[0].clear();
                let factors = done[power - 1].iter().zip(&out.offset[k]);
                rest[0].extend(factors.map(|(a, b)| a * b));
            }
        }
        out.contract(shell, order);

        let spherical = self.spherical && l > 1;
        let to_spherical = cart_to_sph(shell.l);
        let powers = (0..=l).rev().flat_map(|x| {
            let rest = l - x;
            (0..=rest).rev().map(move |y| [x, y, rest - y])
        });
        for (cart, power) in powers.enumerate() {
            let scale = cart_scale(shell.l)[cart];
            out.cartesian(power, order, n);
            let functions = if spherical { n_sph(shell.l) } else { 1 };
            for function in 0..functions {
                let (column, factor) = if spherical {
                    let factor = to_spherical[function * n_cart(shell.l) + cart];
                    (first + function, scale * factor)
                } else {
                    (first + cart, scale)
                };
                if factor == 0.0 {
                    continue;
                }
                for component in 0..order.components() {
                    let column = &mut out.components[component][column * n..][..n];
                    for (sum, value) in column.iter_mut().zip(&out.function[component]) {
                        *sum += factor * value;
                    }
                }
            }
        }
    }
}

impl Values {
    /// The contraction R as a function of the squared distance, and what differentiating it
    /// leaves: ∂R/∂x = x R₁ and ∂R₁/∂x = x R₂.
    fn contract(&mut self, shell: &Shell, order: Order) {
        let n = self.offset[0].len();
        for radial in &mut self.radial {
            radial.clear();
            radial.resize(n, 0.0);
        }
        let [x, y, z] = &self.offset;
        let [value, first, second] = &mut self.radial;
        for (&exponent, &coefficient) in shell.exps.iter().zip(&shell.coefs) {
            for i in 0..n {
                let square = x[i] * x[i] + y[i] * y[i] + z[i] * z[i];
                let term = coefficient * (-exponent * square).exp();
                value[i] += term;
                if order >= Order::First {
                    let term = -2.0 * exponent * term;
                    first[i] += term;
                    second[i] -= 2.0 * exponent * term;
                }
            }
        }
    }

    /// Fills `function` with xᵃ yᵇ zᶜ R and its derivatives.
    fn cartesian(&mut self, power: [usize; 3], order: Order, n: usize) {
        let [r0, r1, r2] = &self.radial;
        let r0 = &r0[..n];
        let [x, y, z] = [0, 1, 2].map(|k| &self.powers[k][power[k]][..n]);
        for component in &mut self.function[..order.components()] {
            component.resize(n, 0.0);
        }
        for i in 0..n {
            self.function[0][i] = x[i] * y[i] * z[i] * r0[i];
        }
        if order == Order::Value {
            return;
        }
        // The power along one axis, differentiated 0, 1 or 2 times.
        let along = |k: usize, i: usize| {
            let a = power[k];
            let lower = |by: usize| {
                if a < by {
                    0.0
                } else {
                    self.powers[k][a - by][i]
                }
            };
            let a = a as f64;
            [lower(0), a * lower(1), a * (a - 1.0) * lower(2)]
        };
        for i in 0..n {
            let factors = [along(0, i), along(1, i), along(2, i)];
            let offset = [0, 1, 2].map(|k| self.offset[k][i]);
            let polynomial = |orders: [usize; 3]| {
                factors[0][orders[0]] * factors[1][orders[1]] * factors[2][orders[2]]
            };
            let whole = polynomial([0; 3]);
            let slope = [
                polynomial([1, 0, 0]),
                polynomial([0, 1, 0]),
                polynomial([0, 0, 1]),
            ];
            for k in 0..3 {
                self.function[1 + k][i] = slope[k] * r0[i] + whole * offset[k] * r1[i];
            }
            if order == Order::First {
                continue;
            }
            for (component, (a, b)) in SECOND.into_iter().enumerate() {
                let mut orders = [0; 3];
                orders[a] += 1;
                orders[b] += 1;
                let mut value = polynomial(orders) * r0[i]
                    + (slope[a] * offset[b] + slope[b] * offset[a]) * r1[i]
                    + whole * offset[a] * offset[b] * r2[i];
                if a == b {
                    value += whole * r1[i];
                }
                self.function[4 + component][i] = value;
            }
        }
    }
}

/// Distance beyond which no function of a shell exceeds the cutoff.
fn reach(shell: &Shell) -> f64 {
    let largest_scale = cart_scale(shell.l).iter().fold(1.0_f64, |m, x| m.max(*x));
    let bound = |r: f64| {
        let terms = shell.exps.iter().zip(&shell.coefs);
        let sum: f64 = terms.map(|(a, c)| c.abs() * (-a * r * r).exp()).sum();
        largest_scale * r.powi(i32::from(shell.l)) * sum
    };
    let smallest = shell.exps.iter().copied().fold(f64::INFINITY, f64::min);
    // Every primitive falls beyond its largest value, at r² = l / 2α.
    let mut low = (f64::from(shell.l) / (2.0 * smallest)).sqrt();
    let mut high = low.max(1.0 / smallest.sqrt());
    while bound(high) > CUTOFF {
        high *= 1.5;
    }
    for _ in 0..40 {
        let middle = 0.5 * (low + high);
        if bound(middle) > CUTOFF {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

#[cfg(test)]
mod tests {
    use meta_mol::{Atom, Element, Molecule};

    use super::*;

    fn neon() -> Molecule {
        let atom = Atom {
            element: Element::from_symbol("Ne").unwrap(),
            position: [0.1, -0.2, 0.3],
        };
        Molecule::new(vec![atom], 0, 1).unwrap()
    }

    #[test]
    fn derivatives_match_finite_differences() {
        let m = neon();
        for kind in [AngularKind::Cartesian, AngularKind::Spherical] {
            let basis = BasisSet::load("def2-TZVP", &m, Some(kind)).unwrap();
            let orbitals = Orbitals::new(&basis);
            let shells: Vec<usize> = (0..basis.shells().len()).collect();
            let points = [[0.9, 0.4, -0.5], [-0.3, 0.8, 1.1], [0.1, -0.2, 0.3]];
            let at = |shift: [f64; 3], order| {
                let points = points.map(|p| [0, 1, 2].map(|k| p[k] + shift[k]));
                let mut out = Values::default();
                orbitals.evaluate(&points, &shells, order, &mut out);
                assert_eq!(out.functions, basis.len());
                out.components
            };
            let exact = at([0.0; 3], Order::Second);
            assert_eq!(exact[0], at([0.0; 3], Order::Value)[0]);
            assert_eq!(exact[..4], at([0.0; 3], Order::First)[..4]);
            let step = 1e-4;
            for axis in 0..3 {
                let mut shift = [0.0; 3];
                shift[axis] = step;
                let up = at(shift, Order::First);
                let down = at(shift.map(|x| -x), Order::First);
                let difference = |c: usize, i: usize| (up[c][i] - down[c][i]) / (2.0 * step);
                for i in 0..3 * basis.len() {
                    let error = (exact[1 + axis][i] - difference(0, i)).abs();
                    assert!(error < 1e-4, "{kind:?} first {axis} {i}: {error:.1e}");
                    for (c, (a, b)) in SECOND.into_iter().enumerate() {
                        if a == axis {
                            let error = (exact[4 + c][i] - difference(1 + b, i)).abs();
                            // The innermost s function is very curved.
                            let size = exact[4 + c][i].abs().max(1.0);
                            assert!(error < 1e-3 * size, "{kind:?} {a}{b} {i}: {error:.1e}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shells_are_small_beyond_their_reach() {
        let m = neon();
        let basis = BasisSet::load("cc-pVTZ", &m, None).unwrap();
        let orbitals = Orbitals::new(&basis);
        for (i, shell) in basis.shells().iter().enumerate() {
            let largest = |distance: f64| {
                let directions = [[1.0, 0.0, 0.0], [0.6, 0.8, 0.0], [0.48, 0.6, 0.64]];
                let points =
                    directions.map(|d| [0, 1, 2].map(|k| shell.center[k] + distance * d[k]));
                let mut out = Values::default();
                orbitals.evaluate(&points, &[i], Order::Value, &mut out);
                out.components[0]
                    .iter()
                    .fold(0.0_f64, |m, x| m.max(x.abs()))
            };
            assert!(largest(orbitals.reach[i]) <= CUTOFF);
            assert!(largest(0.8 * orbitals.reach[i]) > CUTOFF);
            let low = shell.center.map(|x| x + 0.7 * orbitals.reach[i]);
            assert!(!orbitals.near(low, low.map(|x| x + 1.0)).contains(&i));
            let low = shell.center.map(|x| x + 0.5 * orbitals.reach[i]);
            assert!(orbitals.near(low, low.map(|x| x + 1.0)).contains(&i));
        }
    }
}
