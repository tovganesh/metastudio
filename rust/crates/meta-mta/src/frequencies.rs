//! Vibrations from second derivatives.

use faer::{Mat, Side};
use meta_mol::Molecule;
use serde::{Deserialize, Serialize};

use crate::{MtaError, SecondDerivatives};

/// Electron masses in one dalton.
const DALTON: f64 = 1_822.888_486;
/// cm⁻¹ in one hartree.
const HARTREE: f64 = 219_474.631;
/// A moment of inertia below this share of the largest belongs to the axis of a linear molecule.
const LINEAR: f64 = 1e-6;
/// Above this gradient, in hartree per bohr, a geometry is not at a minimum.
const MOST_GRADIENT: f64 = 1e-3;

/// Harmonic vibrations, the lowest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Vibrations {
    /// In cm⁻¹. Imaginary ones, along which the energy falls, are negative.
    pub wavenumbers: Vec<f64>,
    /// How each vibration moves the atoms, with a sum of squares of 1.
    pub modes: Vec<Vec<[f64; 3]>>,
    /// Half a quantum of every real vibration, in hartree.
    pub zero_point_energy: f64,
}

/// The vibrations of a molecule whose second derivatives, in hartree per bohr², are `h`, with the
/// masses of the most common isotopes. Movements and rotations of the whole molecule are taken
/// out.
pub fn frequencies(m: &Molecule, h: &Mat<f64>) -> Result<Vibrations, MtaError> {
    let atoms = m.atoms();
    let n = 3 * atoms.len();
    let unusable = |reason: &str| MtaError::SecondDerivatives(reason.to_string());
    if (h.nrows(), h.ncols()) != (n, n) {
        return Err(unusable("they are for another number of atoms"));
    }
    if (0..n).any(|j| (0..n).any(|i| !h[(i, j)].is_finite())) {
        return Err(unusable("some are not finite numbers"));
    }
    let masses: Vec<f64> = atoms.iter().map(|a| a.element.mass() * DALTON).collect();
    let roots: Vec<f64> = (0..n).map(|i| masses[i / 3].sqrt()).collect();
    let weighted = Mat::from_fn(n, n, |i, j| {
        0.5 * (h[(i, j)] + h[(j, i)]) / (roots[i] * roots[j])
    });

    let rigid = rigid(m, &masses).ok_or_else(|| unusable("they have no solution"))?;
    let outside = Mat::<f64>::identity(n, n) - &rigid * rigid.transpose();
    let mut projected = &outside * &weighted * &outside;
    // Puts movements of the whole molecule above all vibrations.
    let above = 1.0 + 2.0 * projected.norm_l2();
    projected += faer::Scale(above) * (&rigid * rigid.transpose());
    let eigen = projected
        .self_adjoint_eigen(Side::Lower)
        .map_err(|_| unusable("they have no solution"))?;
    let (squares, vectors) = (eigen.S().column_vector(), eigen.U());

    let count = n - rigid.ncols();
    let wavenumbers: Vec<f64> = (0..count)
        .map(|k| squares[k].abs().sqrt().copysign(squares[k]) * HARTREE)
        .collect();
    let mode = |k: usize| {
        let moves: Vec<f64> = (0..n).map(|i| vectors[(i, k)] / roots[i]).collect();
        let length = moves.iter().map(|x| x * x).sum::<f64>().sqrt();
        let rows = (0..atoms.len()).map(|a| [0, 1, 2].map(|x| moves[3 * a + x] / length));
        rows.collect()
    };
    let real = wavenumbers.iter().filter(|&&w| w > 0.0);
    Ok(Vibrations {
        zero_point_energy: 0.5 * real.sum::<f64>() / HARTREE,
        modes: (0..count).map(mode).collect(),
        wavenumbers,
    })
}

/// Movements along the axes and rotations of the whole molecule, one in each column, in coordinates
/// multiplied by the roots of the masses. They are at right angles to each other.
fn rigid(m: &Molecule, masses: &[f64]) -> Option<Mat<f64>> {
    let total: f64 = masses.iter().sum();
    let places = || m.atoms().iter().map(|a| a.position).zip(masses);
    let centre = [0, 1, 2].map(|k| places().map(|(p, mass)| mass * p[k]).sum::<f64>() / total);
    let from_centre = |p: [f64; 3]| [0, 1, 2].map(|k| p[k] - centre[k]);

    let mut inertia = Mat::<f64>::zeros(3, 3);
    for (p, mass) in places() {
        let p = from_centre(p);
        let square: f64 = p.iter().map(|x| x * x).sum();
        for i in 0..3 {
            inertia[(i, i)] += mass * square;
            for j in 0..3 {
                inertia[(i, j)] -= mass * p[i] * p[j];
            }
        }
    }
    let eigen = inertia.self_adjoint_eigen(Side::Lower).ok()?;
    let (moments, axes) = (eigen.S().column_vector(), eigen.U());

    let mut columns: Vec<Vec<f64>> = Vec::new();
    for k in 0..3 {
        let along = |(_, mass): ([f64; 3], &f64)| {
            let mut row = [0.0; 3];
            row[k] = (mass / total).sqrt();
            row
        };
        columns.push(places().flat_map(along).collect());
    }
    for k in 0..3 {
        // Nothing turns around the axis of a linear molecule, or in a single atom.
        if moments[k] <= LINEAR * moments[2] {
            continue;
        }
        let axis = [0, 1, 2].map(|i| axes[(i, k)]);
        let around = |(p, mass): ([f64; 3], &f64)| {
            let p = from_centre(p);
            [0, 1, 2].map(|i| {
                let (a, b) = ((i + 1) % 3, (i + 2) % 3);
                (axis[a] * p[b] - axis[b] * p[a]) * (mass / moments[k]).sqrt()
            })
        };
        columns.push(places().flat_map(around).collect());
    }
    Some(Mat::from_fn(3 * masses.len(), columns.len(), |i, j| {
        columns[j][i]
    }))
}

/// Everything about the vibrations of a molecule. Atoms count from 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VibrationRecord<R> {
    /// The energy and gradient at this geometry, with the settings that all calculations had.
    pub calculation: R,
    /// Of the most common isotopes.
    pub masses_dalton: Vec<f64>,
    /// See [`Vibrations`].
    pub wavenumbers: Vec<f64>,
    pub modes: Vec<Vec<[f64; 3]>>,
    pub zero_point_energy: f64,
    /// In hartree per bohr², by rows.
    pub second_derivatives: Vec<Vec<f64>>,
    pub asymmetry: f64,
    pub warnings: Vec<String>,
}

/// A warning if this gradient, in hartree per bohr, is too large for a minimum.
pub fn not_optimized(gradient: &[[f64; 3]]) -> Option<String> {
    let slopes = gradient.as_flattened().iter();
    let largest = slopes.fold(0.0_f64, |most, g| most.max(g.abs()));
    (largest > MOST_GRADIENT).then(|| {
        format!(
            "the geometry is not optimized with this method: the largest component of the \
             gradient is {largest:.1e} hartree/bohr, and frequencies mean little there"
        )
    })
}

/// Finds the vibrations and puts all results together, with a warning if the molecule is not at a
/// minimum of the energy.
pub fn vibration_record<R>(
    m: &Molecule,
    calculation: R,
    gradient: &[[f64; 3]],
    found: SecondDerivatives,
) -> Result<VibrationRecord<R>, MtaError> {
    let vibrations = frequencies(m, &found.matrix)?;
    let mut warnings = found.warnings;
    warnings.extend(not_optimized(gradient));
    let imaginary = vibrations.wavenumbers.iter().filter(|&&w| w < 0.0).count();
    if imaginary > 0 {
        let word = if imaginary == 1 {
            "frequency"
        } else {
            "frequencies"
        };
        warnings.push(format!(
            "{imaginary} imaginary {word}, shown as negative: the geometry is not a minimum; move \
             the atoms a little along that mode and optimize again. A few cm⁻¹ can also come from \
             small errors of the gradient"
        ));
    }
    let h = &found.matrix;
    let rows = (0..h.nrows()).map(|i| (0..h.ncols()).map(|j| h[(i, j)]).collect());
    Ok(VibrationRecord {
        calculation,
        masses_dalton: m.atoms().iter().map(|a| a.element.mass()).collect(),
        wavenumbers: vibrations.wavenumbers,
        modes: vibrations.modes,
        zero_point_energy: vibrations.zero_point_energy,
        second_derivatives: rows.collect(),
        asymmetry: found.asymmetry,
        warnings,
    })
}
