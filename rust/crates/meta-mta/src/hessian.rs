//! Second derivatives of the energy.

use std::ops::ControlFlow;

use faer::Mat;
use meta_mol::{EnergyModel, Molecule, Need};

use crate::MtaError;
use crate::model::evaluate;

/// How far an atom is moved each way, in bohr.
pub(crate) const STEP: f64 = 0.005;
/// Above this asymmetry, in hartree per bohr², there is a warning.
const MOST_ASYMMETRY: f64 = 1e-4;

/// Second derivatives in hartree per bohr². Rows and columns are x, y and z of the first atom, then
/// of the next.
#[derive(Clone, Debug, PartialEq)]
pub struct SecondDerivatives {
    /// Symmetric.
    pub matrix: Mat<f64>,
    /// The largest difference between two elements that should have been equal. It shows how
    /// accurate the gradients were.
    pub asymmetry: f64,
    /// Each one once.
    pub warnings: Vec<String>,
}

/// By central differences of gradients, 0.005 bohr each way. Works for any model that computes
/// gradients, which should be converged to about 1e-7 hartree per bohr: their errors arrive here
/// a hundred times larger. For fragments, [`MtaModel::hessian`](crate::MtaModel::hessian) is faster.
///
/// `watch` is told the number of gradients done and of all, and can end the run by returning the
/// reason.
pub fn hessian(
    m: &Molecule,
    model: &dyn EnergyModel,
    watch: &mut dyn FnMut(usize, usize) -> ControlFlow<String>,
) -> Result<SecondDerivatives, MtaError> {
    let atoms = m.atoms().len();
    let mut columns = Columns::new(atoms);
    let mut surface = None;
    for column in 0..3 * atoms {
        let (atom, axis) = (column / 3, column % 3);
        for (by, weight) in both_ways() {
            let found = evaluate(model, &moved(m, atom, axis, by)?, Need::Gradient)
                .map_err(|reason| MtaError::Moved { atom, reason })?;
            if *surface.get_or_insert(found.surface) != found.surface {
                return Err(MtaError::SurfaceChanged);
            }
            let rows = found.gradient.iter().flatten().flatten();
            for (row, slope) in rows.enumerate() {
                columns.sum[(row, column)] += weight * slope;
            }
            columns.warn(found.warnings);
        }
        if let ControlFlow::Break(reason) = watch(2 * (column + 1), 6 * atoms) {
            return Err(MtaError::Stopped { reason });
        }
    }
    Ok(columns.finish())
}

/// The two steps, with the weights of the gradients there.
pub(crate) fn both_ways() -> [(f64, f64); 2] {
    [STEP, -STEP].map(|by| (by, 0.5 / by))
}

pub(crate) fn moved(m: &Molecule, atom: usize, axis: usize, by: f64) -> Result<Molecule, MtaError> {
    let mut positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    positions[atom][axis] += by;
    Ok(m.with_positions(&positions)?)
}

/// Derivatives of the gradient by each coordinate, as they are collected.
pub(crate) struct Columns {
    pub sum: Mat<f64>,
    warnings: Vec<String>,
}

impl Columns {
    pub fn new(atoms: usize) -> Self {
        Self {
            sum: Mat::zeros(3 * atoms, 3 * atoms),
            warnings: Vec::new(),
        }
    }

    pub fn warn(&mut self, warnings: Vec<String>) {
        for warning in warnings {
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
    }

    pub fn finish(mut self) -> SecondDerivatives {
        let mut asymmetry = 0.0_f64;
        for j in 0..self.sum.ncols() {
            for i in 0..j {
                let (a, b) = (self.sum[(i, j)], self.sum[(j, i)]);
                asymmetry = asymmetry.max((a - b).abs());
                self.sum[(i, j)] = 0.5 * (a + b);
                self.sum[(j, i)] = 0.5 * (a + b);
            }
        }
        if asymmetry > MOST_ASYMMETRY {
            self.warnings.push(format!(
                "second derivatives that should be equal differ by up to {asymmetry:.1e} \
                 hartree/bohr²; the gradients are not accurate enough"
            ));
        }
        SecondDerivatives {
            matrix: self.sum,
            asymmetry,
            warnings: self.warnings,
        }
    }
}
