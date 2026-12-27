//! Approximate second derivatives of the energy.

use faer::{Mat, Scale};
use meta_mol::Molecule;

use crate::coords::Coordinates;
use crate::primitive::Primitive;
use crate::vector::{norm, sub};

/// Stiffness that the atoms get in Cartesian coordinates on top of that of the internal ones.
const EVERYWHERE: f64 = 0.05;
/// Share of the expected curvature that is always kept.
const KEPT: f64 = 0.2;

/// A guess from the distances between the atoms, after Swart and Bickelhaupt, Int. J. Quantum
/// Chem. 106, 2536 (2006), doi:10.1002/qua.21049.
pub(crate) fn model_hessian(m: &Molecule, c: &Coordinates) -> Mat<f64> {
    if !c.is_cartesian() {
        return Mat::from_fn(c.primitives().len(), c.primitives().len(), |i, j| {
            if i == j {
                stiffness(m, &c.primitives()[i])
            } else {
                0.0
            }
        });
    }
    let internal = Coordinates::new(m);
    let x: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    let b = internal.b_matrix(&x);
    let springs = Mat::from_fn(b.nrows(), b.ncols(), |i, j| {
        stiffness(m, &internal.primitives()[i]) * b[(i, j)]
    });
    b.transpose() * springs + Scale(EVERYWHERE) * Mat::<f64>::identity(b.ncols(), b.ncols())
}

fn stiffness(m: &Molecule, p: &Primitive) -> f64 {
    // 1 for a bond of the usual length, less for longer ones.
    let bond = |i: usize, j: usize| {
        let (a, b) = (&m.atoms()[i], &m.atoms()[j]);
        let usual = a.element.covalent_radius() + b.element.covalent_radius();
        (1.0 - norm(sub(a.position, b.position)) / usual).exp()
    };
    match *p {
        Primitive::Distance { i, j } => 0.35 * bond(i, j),
        Primitive::Angle { i, j, k } | Primitive::LinearBend { i, j, k, .. } => {
            0.15 * bond(i, j) * bond(j, k)
        }
        Primitive::Torsion { i, j, k, l } => 0.005 * bond(i, j) * bond(j, k) * bond(k, l),
        Primitive::OutOfPlane { .. }
        | Primitive::Translation { .. }
        | Primitive::Rotation { .. }
        | Primitive::Direction { .. } => 0.05,
    }
}

/// Learns from the change `dg` of the gradient over the step `dq`, by BFGS. Where the curvature
/// is negative or far below the expected one, only a part is believed, so that the matrix stays
/// positive: Powell, Lect. Notes Math. 630, 144 (1978), doi:10.1007/BFb0067703.
pub(crate) fn update(h: &mut Mat<f64>, dq: &[f64], dg: &[f64]) {
    let column = |v: &[f64]| Mat::from_fn(v.len(), 1, |i, _| v[i]);
    let (dq, mut dg) = (column(dq), column(dg));
    let dot = |a: &Mat<f64>, b: &Mat<f64>| (a.transpose() * b)[(0, 0)];
    let expected = &*h * &dq;
    let old = dot(&dq, &expected);
    if old < 1e-14 {
        return;
    }
    let mut new = dot(&dq, &dg);
    if new < KEPT * old {
        let believed = (1.0 - KEPT) * old / (old - new);
        dg = Scale(believed) * &dg + Scale(1.0 - believed) * &expected;
        new = KEPT * old;
    }
    *h += Scale(1.0 / new) * (&dg * dg.transpose())
        - Scale(1.0 / old) * (&expected * expected.transpose());
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;
    use faer::Side;
    use meta_mol::{Atom, Element, read_xyz};

    use super::*;
    use crate::random::Random;

    fn times(h: &Mat<f64>, v: &[f64]) -> Vec<f64> {
        let product = h * Mat::from_fn(v.len(), 1, |i, _| v[i]);
        (0..v.len()).map(|i| product[(i, 0)]).collect()
    }

    fn dot(a: &[f64], b: &[f64]) -> f64 {
        a.iter().zip(b).map(|(a, b)| a * b).sum()
    }

    fn lowest(h: &Mat<f64>) -> f64 {
        h.self_adjoint_eigenvalues(Side::Lower).unwrap()[0]
    }

    #[test]
    fn updated_hessian_reproduces_the_last_step() {
        let mut h = Mat::from_fn(4, 4, |i, j| if i == j { 0.3 + i as f64 } else { 0.1 });
        let dq = [0.1, -0.2, 0.05, 0.3];
        let dg = [0.2, -0.3, 0.0, 0.6];
        update(&mut h, &dq, &dg);
        for (found, expected) in times(&h, &dq).iter().zip(dg) {
            assert_abs_diff_eq!(*found, expected, epsilon = 1e-10);
        }
    }

    #[test]
    fn updated_hessian_stays_positive() {
        let mut random = Random(7);
        let mut h = Mat::<f64>::identity(6, 6);
        let mut negative = 0;
        for _ in 0..50 {
            let dq: Vec<f64> = (0..6).map(|_| 0.3 * random.next()).collect();
            let dg: Vec<f64> = (0..6).map(|_| 0.3 * random.next()).collect();
            negative += usize::from(dot(&dq, &dg) < 0.0);
            let before = dot(&dq, &times(&h, &dq));
            update(&mut h, &dq, &dg);
            // Unrelated steps and gradients press it down to rounding errors, not below.
            assert!(lowest(&h) > -1e-14 * h.norm_max(), "{}", lowest(&h));
            let after = dot(&dq, &times(&h, &dq));
            let expected = dot(&dq, &dg).max(0.2 * before);
            assert_abs_diff_eq!(after, expected, epsilon = 1e-9 * (1.0 + before));
        }
        assert!(negative > 10);
    }

    #[test]
    fn no_step_teaches_nothing() {
        let mut h = Mat::<f64>::identity(3, 3);
        update(&mut h, &[0.0; 3], &[0.1, 0.0, 0.0]);
        assert_eq!(h, Mat::<f64>::identity(3, 3));
    }

    #[test]
    fn model_hessian_has_known_values() {
        let hydrogen = Element::from_symbol("H").unwrap();
        let atoms = [0.0, 1.4].map(|z| Atom {
            element: hydrogen,
            position: [0.0, 0.0, z],
        });
        let m = Molecule::new(atoms.to_vec(), 0, 1).unwrap();
        let h = model_hessian(&m, &Coordinates::new(&m));
        assert_eq!((h.nrows(), h.ncols()), (1, 1));
        let expected = 0.35 * (1.0 - 1.4 / (2.0 * hydrogen.covalent_radius())).exp();
        assert_abs_diff_eq!(h[(0, 0)], expected, epsilon = 1e-14);
    }

    #[test]
    fn cartesian_model_describes_the_same_springs() {
        let text = include_str!("../tests/geometries/ethanol.xyz");
        let m = read_xyz(text, 0, 1).unwrap();
        let internal = Coordinates::new(&m);
        let h = model_hessian(&m, &internal);
        let full = model_hessian(&m, &Coordinates::cartesian(&m));
        assert!(lowest(&full) > 0.049);
        let x: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
        let mut random = Random(3);
        let dx: Vec<f64> = (0..27).map(|_| random.next()).collect();
        let b = internal.b_matrix(&x);
        let dq = &b * Mat::from_fn(27, 1, |i, _| dx[i]);
        let dq: Vec<f64> = (0..dq.nrows()).map(|i| dq[(i, 0)]).collect();
        let expected = dot(&dq, &times(&h, &dq)) + 0.05 * dot(&dx, &dx);
        assert_abs_diff_eq!(dot(&dx, &times(&full, &dx)), expected, epsilon = 1e-10);
    }
}
