//! Hartree-Fock forces against PySCF and finite differences.

mod common;

use approx::assert_abs_diff_eq;
use common::{Case, WATER, fixtures, molecule, water};
use meta_basis::AngularKind::{Cartesian, Spherical};
use meta_basis::{BasisSet, Shell};
use meta_mol::Molecule;
use meta_scf::Reference::{Restricted, Unrestricted};
use meta_scf::{JkThresholds, Reference, ScfError, ScfOptions, ScfResult, hf_gradient, run_hf};

fn tight() -> ScfOptions {
    ScfOptions {
        energy_tol: 1e-11,
        gradient_tol: 1e-9,
        thresholds: JkThresholds {
            coulomb: 1e-14,
            exchange: 1e-14,
        },
        ..ScfOptions::default()
    }
}

fn scf(m: &Molecule, basis: &BasisSet, reference: Reference, options: &ScfOptions) -> ScfResult {
    run_hf(m, basis, reference, options, None).unwrap()
}

/// Water, or OH if there are two atoms, turned so that no component of a force is zero.
fn rotated(m: &Molecule) -> Molecule {
    let turned: Vec<[f64; 3]> = m
        .atoms()
        .iter()
        .map(|a| {
            let [x, y, z] = a.position;
            let ((s, c), (t, d)) = (0.7_f64.sin_cos(), 1.1_f64.sin_cos());
            let (x, y) = (c * x - s * y, s * x + c * y);
            let (y, z) = (d * y - t * z, t * y + d * z);
            [0.6 * x + 0.8 * z, y, 0.6 * z - 0.8 * x]
        })
        .collect();
    m.with_positions(&turned).unwrap()
}

#[test]
fn water_and_oh_table() {
    for (name, kind, oxygen, hydrogen) in [
        ("STO-3G", Spherical, -0.09744138, 0.08630006),
        ("6-31G*", Cartesian, -0.12337522, 0.08617364),
        ("6-31G*", Spherical, -0.12252540, 0.08559753),
        ("cc-pVTZ", Spherical, -0.13080050, 0.09063931),
        ("def2-TZVP", Spherical, -0.13081203, 0.08925696),
    ] {
        let m = water();
        let basis = BasisSet::load(name, &m, Some(kind)).unwrap();
        let result = scf(&m, &basis, Restricted, &tight());
        let gradient = hf_gradient(&m, &basis, &result).unwrap();
        assert_abs_diff_eq!(gradient[0][1], oxygen, epsilon = 1e-6);
        assert_abs_diff_eq!(gradient[1][0], hydrogen, epsilon = 1e-6);
    }
    let m = molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.0, 1.8331])], 0, 2);
    let basis = BasisSet::load("6-31G*", &m, Some(Cartesian)).unwrap();
    let result = scf(&m, &basis, Unrestricted, &tight());
    let gradient = hf_gradient(&m, &basis, &result).unwrap();
    assert_abs_diff_eq!(gradient[1][2], 0.01204246, epsilon = 1e-6);
}

#[test]
fn hf_fixture_gradients() {
    let mut wrong = Vec::new();
    for case in fixtures() {
        let Case {
            molecule, basis, ..
        } = &case;
        let reference = if case.unrestricted {
            Unrestricted
        } else {
            Restricted
        };
        let options = ScfOptions {
            gradient_tol: 1e-7,
            ..ScfOptions::default()
        };
        let result = scf(molecule, basis, reference, &options);
        let gradient = hf_gradient(molecule, basis, &result).unwrap();
        assert_eq!(gradient.len(), case.gradient.len());
        let pairs = gradient
            .iter()
            .flatten()
            .zip(case.gradient.iter().flatten());
        let error = pairs.fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()));
        if error.is_nan() || error > 1e-6 {
            wrong.push(format!("{} {}: {error:.1e}", case.name, basis.name()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn h2_along_each_axis() {
    let forces = [0, 1, 2].map(|axis| {
        let mut end = [0.0; 3];
        end[axis] = 1.3;
        let m = molecule(&[("H", [0.0; 3]), ("H", end)], 0, 1);
        let basis = BasisSet::load("6-31G**", &m, Some(Cartesian)).unwrap();
        let gradient = hf_gradient(&m, &basis, &scf(&m, &basis, Restricted, &tight())).unwrap();
        for other in (0..3).filter(|&k| k != axis) {
            assert_abs_diff_eq!(gradient[1][other], 0.0, epsilon = 1e-9);
        }
        gradient[1][axis]
    });
    assert!(forces[0].abs() > 1e-3);
    assert_abs_diff_eq!(forces[0], forces[1], epsilon = 1e-9);
    assert_abs_diff_eq!(forces[0], forces[2], epsilon = 1e-9);
}

#[test]
fn rotated_water_finite_difference() {
    const STEP: f64 = 1e-3;
    for (charge, multiplicity, reference) in [(0, 1, Restricted), (1, 2, Unrestricted)] {
        let m = rotated(&molecule(&WATER, charge, multiplicity));
        let basis = BasisSet::load("6-31G*", &m, Some(Cartesian)).unwrap();
        let result = scf(&m, &basis, reference, &tight());
        let gradient = hf_gradient(&m, &basis, &result).unwrap();
        let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
        for atom in 0..3 {
            for axis in 0..3 {
                let energy = |by: f64| {
                    let mut moved = positions.clone();
                    moved[atom][axis] += by;
                    let m = m.with_positions(&moved).unwrap();
                    scf(&m, &basis.at(&m), reference, &tight()).energy
                };
                let expected = (energy(STEP) - energy(-STEP)) / (2.0 * STEP);
                assert!(expected.abs() > 1e-4, "{atom} {axis}: {expected}");
                assert_abs_diff_eq!(gradient[atom][axis], expected, epsilon = 1e-6);
            }
        }
    }
}

#[test]
fn forces_and_torques_vanish() {
    for name in ["NH3", "CH3", "CH3OH"] {
        let case = fixtures().into_iter().find(|c| c.name == name).unwrap();
        let m = rotated(&case.molecule);
        let basis = case.basis.at(&m);
        let reference = if case.unrestricted {
            Unrestricted
        } else {
            Restricted
        };
        let gradient = hf_gradient(&m, &basis, &scf(&m, &basis, reference, &tight())).unwrap();
        let (mut force, mut torque) = ([0.0; 3], [0.0; 3]);
        for (atom, g) in m.atoms().iter().zip(&gradient) {
            let r = atom.position;
            for k in 0..3 {
                let (i, j) = ((k + 1) % 3, (k + 2) % 3);
                force[k] += g[k];
                torque[k] += r[i] * g[j] - r[j] * g[i];
            }
        }
        for value in force.into_iter().chain(torque) {
            assert_abs_diff_eq!(value, 0.0, epsilon = 1e-7);
        }
    }
}

#[test]
fn g_functions_are_refused() {
    let m = molecule(&[("H", [0.0; 3]), ("H", [0.0, 0.0, 1.4])], 0, 1);
    let mut shells = BasisSet::load("STO-3G", &m, None)
        .unwrap()
        .shells()
        .to_vec();
    shells.push(Shell {
        atom: 0,
        l: 4,
        center: [0.0; 3],
        exps: vec![1.0],
        coefs: vec![1.0],
        offset: 0,
    });
    let basis = BasisSet::from_shells(shells, Spherical);
    let result = scf(&m, &basis, Restricted, &ScfOptions::default());
    let error = hf_gradient(&m, &basis, &result).err().unwrap();
    assert!(matches!(error, ScfError::Unsupported { .. }));
    assert!(error.to_string().contains("up to f"), "{error}");
}

#[test]
fn result_of_another_calculation_is_refused() {
    let m = water();
    let load = |name| BasisSet::load(name, &m, None).unwrap();
    let result = scf(&m, &load("STO-3G"), Restricted, &ScfOptions::default());
    let error = hf_gradient(&m, &load("6-31G*"), &result).err();
    assert!(matches!(error, Some(ScfError::Unsupported { .. })));
    let moved = rotated(&m);
    let error = hf_gradient(&moved, &load("STO-3G"), &result).err();
    assert!(matches!(error, Some(ScfError::Unsupported { .. })));
}
