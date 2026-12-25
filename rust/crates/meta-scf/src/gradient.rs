//! Forces of Hartree-Fock and density functional calculations.

use faer::Mat;
use meta_basis::{AngularKind, BasisSet, MAX_L, n_cart, n_sph};
use meta_ints::{
    PairDensity, ShellPairs, eri_gradient, kinetic_gradient, nuclear_gradient, overlap_gradient,
};
use meta_mol::Molecule;

use crate::dft::{Grid, XcBuilder};
use crate::guess::check_centers;
use crate::jk::PRIMITIVE_CUTOFF;
use crate::{ScfError, ScfResult, Theory};

/// Shell quartets whose integrals times density are estimated to be below this are left out. For
/// 81 atoms the largest error is 2e-8 hartree per bohr; with 1e-10 it would be 2e-6.
const CUTOFF: f64 = 1e-12;

/// Derivative of the energy with respect to the position of each atom, in hartree per bohr. The
/// forces are the negative of it.
///
/// `r` must be the result for this molecule, basis set and theory. The gradient is about as
/// accurate as the orbital gradient is small, so converge that well for finite differences or
/// tight geometry optimization.
pub fn gradient(
    m: &Molecule,
    b: &BasisSet,
    t: &Theory,
    r: &ScfResult,
) -> Result<Vec<[f64; 3]>, ScfError> {
    with_cutoff(m, b, t, r, CUTOFF)
}

/// [`gradient`] of a Hartree-Fock result.
pub fn hf_gradient(m: &Molecule, b: &BasisSet, r: &ScfResult) -> Result<Vec<[f64; 3]>, ScfError> {
    gradient(m, b, &Theory::HartreeFock, r)
}

pub(crate) fn no_fitted_gradient() -> ScfError {
    ScfError::Unsupported {
        what: "there are no gradients with density fitting; turn it off".to_string(),
    }
}

fn with_cutoff(
    m: &Molecule,
    b: &BasisSet,
    t: &Theory,
    r: &ScfResult,
    cutoff: f64,
) -> Result<Vec<[f64; 3]>, ScfError> {
    check_centers(m, b)?;
    if b.shells().iter().any(|shell| shell.l >= MAX_L) {
        return Err(ScfError::Unsupported {
            what: "gradients support basis functions up to f; use a smaller basis set".to_string(),
        });
    }
    if r.density_fitted {
        return Err(no_fitted_gradient());
    }
    let fits = |spin: &crate::SpinState| {
        spin.density.nrows() == b.len() && spin.coefficients.nrows() == b.len()
    };
    if !r.spins.iter().all(fits) {
        return Err(ScfError::Unsupported {
            what: "the result is of a calculation with another basis set".to_string(),
        });
    }

    let n = b.len();
    let atoms = m.atoms().len();
    let electrons = if r.spins.len() == 1 { 2.0 } else { 1.0 };
    let mut total = Mat::<f64>::zeros(n, n);
    let mut energy_weighted = Mat::<f64>::zeros(n, n);
    for spin in &r.spins {
        total += &spin.density;
        let occupied = spin.coefficients.as_ref().subcols(0, spin.occupied);
        let weighted = Mat::from_fn(n, spin.occupied, |i, j| {
            electrons * spin.energies[j] * occupied[(i, j)]
        });
        energy_weighted += &weighted * occupied.transpose();
    }

    let pairs = ShellPairs::new(b, PRIMITIVE_CUTOFF);
    let exact_exchange = match t {
        Theory::HartreeFock => 1.0,
        Theory::Dft { functional, .. } => functional.exact_exchange(),
    };
    let density = HfDensity::new(b, &total, r, exact_exchange);
    let mut gradient = m.nuclear_repulsion_gradient();
    let mut add = |sign: f64, term: Vec<[f64; 3]>| {
        for (sum, value) in gradient.iter_mut().flatten().zip(term.iter().flatten()) {
            *sum += sign * value;
        }
    };
    add(1.0, kinetic_gradient(b, total.as_ref(), atoms));
    add(1.0, nuclear_gradient(b, m, total.as_ref()));
    // The orbitals stay orthonormal when the overlaps change.
    add(-1.0, overlap_gradient(b, energy_weighted.as_ref(), atoms));
    add(1.0, eri_gradient(b, &pairs, &density, cutoff, atoms));
    if let Theory::Dft { functional, grid } = *t {
        let grid = Grid::new(m, grid)?;
        let densities: Vec<_> = r.spins.iter().map(|spin| spin.density.as_ref()).collect();
        add(
            1.0,
            XcBuilder::new(b, &grid, functional).gradient(m, &densities),
        );
    }
    Ok(gradient)
}

/// A matrix by rows, with the largest element of each shell block.
struct Blocks {
    values: Vec<f64>,
    largest: Vec<f64>,
}

/// Γ_μνλσ = ½ D_μν D_λσ - x Σ (P_μλ P_νσ + P_μσ P_νλ), with D of all electrons, and P of each
/// spin and x = ¼, or P = D and x = ⅛ if restricted. A functional has only a share of x.
struct HfDensity {
    functions: usize,
    shells: usize,
    ranges: Vec<std::ops::Range<usize>>,
    total: Blocks,
    /// Empty without exact exchange.
    spins: Vec<Blocks>,
    exchange: f64,
}

impl HfDensity {
    fn new(basis: &BasisSet, total: &Mat<f64>, r: &ScfResult, exact_exchange: f64) -> Self {
        let ranges: Vec<_> = basis
            .shells()
            .iter()
            .map(|shell| {
                let size = match basis.kind() {
                    AngularKind::Cartesian => n_cart(shell.l),
                    AngularKind::Spherical => n_sph(shell.l),
                };
                shell.offset..shell.offset + size
            })
            .collect();
        let n = basis.len();
        let blocks = |matrix: &Mat<f64>| {
            let element = |i: usize, j: usize| matrix[(i, j)];
            let values = (0..n * n).map(|k| element(k / n, k % n)).collect();
            let mut largest = Vec::with_capacity(ranges.len() * ranges.len());
            for a in &ranges {
                for b in &ranges {
                    let elements = a.clone().flat_map(|i| b.clone().map(move |j| (i, j)));
                    largest.push(elements.fold(0.0_f64, |m, (i, j)| m.max(element(i, j).abs())));
                }
            }
            Blocks { values, largest }
        };
        Self {
            functions: n,
            shells: ranges.len(),
            total: blocks(total),
            spins: if exact_exchange == 0.0 {
                Vec::new()
            } else {
                r.spins.iter().map(|spin| blocks(&spin.density)).collect()
            },
            exchange: exact_exchange * if r.spins.len() == 1 { 0.125 } else { 0.25 },
            ranges,
        }
    }
}

impl PairDensity for HfDensity {
    fn block(&self, a: usize, b: usize, c: usize, d: usize, out: &mut [f64]) {
        let n = self.functions;
        let [a, b, c, d] = [a, b, c, d].map(|shell| self.ranges[shell].clone());
        let total = &self.total.values;
        let mut rows = out.chunks_exact_mut(d.len());
        for i in a {
            for j in b.clone() {
                let coulomb = 0.5 * total[i * n + j];
                for k in c.clone() {
                    let Some(row) = rows.next() else { return };
                    for (value, x) in row.iter_mut().zip(&total[k * n..][d.clone()]) {
                        *value = coulomb * x;
                    }
                    for spin in &self.spins {
                        let ik = self.exchange * spin.values[i * n + k];
                        let jk = self.exchange * spin.values[j * n + k];
                        let from_i = &spin.values[i * n..][d.clone()];
                        let from_j = &spin.values[j * n..][d.clone()];
                        for ((value, il), jl) in row.iter_mut().zip(from_i).zip(from_j) {
                            *value -= ik * jl + jk * il;
                        }
                    }
                }
            }
        }
    }

    fn bound(&self, a: usize, b: usize, c: usize, d: usize) -> f64 {
        let place = |a: usize, b: usize| a * self.shells + b;
        let mut bound = 0.5 * self.total.largest[place(a, b)] * self.total.largest[place(c, d)];
        for spin in &self.spins {
            let of = |a, b| spin.largest[place(a, b)];
            bound += self.exchange * (of(a, c) * of(b, d) + of(a, d) * of(b, c));
        }
        bound
    }

    fn largest(&self) -> f64 {
        let largest = |blocks: &Blocks| blocks.largest.iter().fold(0.0_f64, |m, x| m.max(*x));
        let exchange: f64 = self.spins.iter().map(|spin| largest(spin).powi(2)).sum();
        0.5 * largest(&self.total).powi(2) + 2.0 * self.exchange * exchange
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Reference, ScfOptions, run_hf};

    /// Many small contributions add up, so small molecules do not show a cutoff that is too large.
    #[test]
    fn cutoff_suits_a_large_molecule() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../metastudio/benchmarks/molecules/alpha-tocopherol.sdf"
        );
        let m = meta_mol::read_sdf(&std::fs::read_to_string(path).unwrap(), 1).unwrap();
        let b = BasisSet::load("STO-3G", &m, None).unwrap();
        // Any density like the real one will do.
        let options = ScfOptions {
            energy_tol: 1e-2,
            gradient_tol: 1e-2,
            ..ScfOptions::default()
        };
        let r = run_hf(&m, &b, Reference::Restricted, &options, None).unwrap();
        let gradient = hf_gradient(&m, &b, &r).unwrap();
        let exact = with_cutoff(&m, &b, &Theory::HartreeFock, &r, 1e-15).unwrap();
        let pairs = gradient.iter().flatten().zip(exact.iter().flatten());
        let error = pairs.fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()));
        assert!(error < 1e-7, "{error:.1e}");
    }
}
