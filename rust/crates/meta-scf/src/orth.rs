//! Orthonormal combinations of basis functions, and orbitals in terms of them.

use faer::{Mat, MatRef, Side};

use crate::method::ScfError;

/// Eigenvalues, lowest first, and eigenvectors of a symmetric matrix.
pub(crate) fn eigen(
    matrix: MatRef<f64>,
    quantity: &'static str,
) -> Result<(Vec<f64>, Mat<f64>), ScfError> {
    if !is_finite(matrix) {
        return Err(ScfError::NotFinite { quantity });
    }
    let eigen = matrix
        .self_adjoint_eigen(Side::Lower)
        .map_err(|_| ScfError::NotFinite { quantity })?;
    let values = eigen.S().column_vector();
    let values = (0..values.nrows()).map(|i| values[i]).collect();
    Ok((values, eigen.U().to_owned()))
}

/// Columns X with XᵀSX = 1, leaving out eigenvectors of S with eigenvalues below `cutoff`.
pub(crate) fn orthonormal(overlap: MatRef<f64>, cutoff: f64) -> Result<Mat<f64>, ScfError> {
    let (values, vectors) = eigen(overlap, "overlap matrix")?;
    let dropped = values.iter().take_while(|&&v| v < cutoff).count();
    Ok(Mat::from_fn(
        values.len(),
        values.len() - dropped,
        |i, j| vectors[(i, j + dropped)] / values[j + dropped].sqrt(),
    ))
}

/// Orbital energies and coefficients for a Fock matrix.
pub(crate) fn orbitals(
    fock: MatRef<f64>,
    x: MatRef<f64>,
) -> Result<(Vec<f64>, Mat<f64>), ScfError> {
    let (energies, vectors) = eigen((x.transpose() * fock * x).as_ref(), "Fock matrix")?;
    Ok((energies, x * vectors))
}

/// Xᵀ(FDS - SDF)X, which is zero when the density belongs to the Fock matrix's own orbitals.
pub(crate) fn orbital_gradient(
    fock: MatRef<f64>,
    density: MatRef<f64>,
    overlap: MatRef<f64>,
    x: MatRef<f64>,
) -> Mat<f64> {
    let half = x.transpose() * fock * density * overlap * x;
    &half - half.transpose()
}

pub(crate) fn is_finite(matrix: MatRef<f64>) -> bool {
    matrix.is_all_finite()
}

/// Largest absolute element; NaN if there is one.
pub(crate) fn largest(matrix: MatRef<f64>) -> f64 {
    if is_finite(matrix) {
        matrix.norm_max()
    } else {
        f64::NAN
    }
}

/// Tr AB for symmetric matrices.
pub(crate) fn trace_of_product(a: MatRef<f64>, b: MatRef<f64>) -> f64 {
    (0..a.ncols())
        .map(|j| (0..a.nrows()).map(|i| a[(i, j)] * b[(i, j)]).sum::<f64>())
        .sum()
}
