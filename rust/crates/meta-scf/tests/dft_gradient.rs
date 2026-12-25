//! Forces of density functionals against finite differences and PySCF.

mod common;

use common::{WATER, dft_fixtures, molecule, rotated};
use meta_basis::BasisSet;
use meta_mol::Molecule;
use meta_scf::Functional::{B3lypVwn5, B3lypVwnRpa, Pbe, Pbe0, Svwn5};
use meta_scf::Reference::{Restricted, Unrestricted};
use meta_scf::{
    Functional, GridSpec, JkThresholds, Reference, ScfError, ScfOptions, ScfResult, Theory,
    gradient, hf_gradient, run_hf, run_scf,
};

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

fn dft(functional: Functional, grid: GridSpec) -> Theory {
    Theory::Dft { functional, grid }
}

fn scf(m: &Molecule, b: &BasisSet, t: &Theory, r: Reference) -> ScfResult {
    run_scf(m, b, t, r, &tight(), None).unwrap()
}

/// Largest component of the sum over all atoms.
fn total_force(gradient: &[[f64; 3]]) -> f64 {
    let sum = [0, 1, 2].map(|k| gradient.iter().map(|g| g[k]).sum::<f64>());
    sum.iter().fold(0.0, |m, x| m.max(x.abs()))
}

fn compare_with_finite_differences(m: &Molecule, basis: &str, t: &Theory, r: Reference) {
    const STEP: f64 = 1e-3;
    let b = BasisSet::load(basis, m, None).unwrap();
    let exact = gradient(m, &b, t, &scf(m, &b, t, r)).unwrap();
    assert!(total_force(&exact) < 1e-6);
    let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    for atom in 0..positions.len() {
        for axis in 0..3 {
            let energy = |by: f64| {
                let mut moved = positions.clone();
                moved[atom][axis] += by;
                let m = m.with_positions(&moved).unwrap();
                scf(&m, &b.at(&m), t, r).energy
            };
            let expected = (energy(STEP) - energy(-STEP)) / (2.0 * STEP);
            let error = (exact[atom][axis] - expected).abs();
            assert!(
                error < 1e-6,
                "{t:?} {atom} {axis}: {} {expected} {error:.1e}",
                exact[atom][axis]
            );
        }
    }
}

fn water_finite_differences(functional: Functional) {
    let m = rotated(&molecule(&WATER, 0, 1));
    let theory = dft(functional, GridSpec::DEFAULT);
    compare_with_finite_differences(&m, "6-31G*", &theory, Restricted);
}

// Separate tests run at the same time.

#[test]
fn water_svwn5() {
    water_finite_differences(Svwn5);
}

#[test]
fn water_pbe() {
    water_finite_differences(Pbe);
}

#[test]
fn water_b3lyp5() {
    water_finite_differences(B3lypVwn5);
}

#[test]
fn water_b3lyp_rpa() {
    water_finite_differences(B3lypVwnRpa);
}

#[test]
fn water_pbe0() {
    water_finite_differences(Pbe0);
}

#[test]
fn oh_radical() {
    let m = rotated(&molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.3, 1.8])], 0, 2));
    for f in [Pbe, B3lypVwn5] {
        let theory = dft(f, GridSpec::DEFAULT);
        compare_with_finite_differences(&m, "6-31G*", &theory, Unrestricted);
    }
}

/// On a coarse grid the derivatives of the weights matter most.
#[test]
fn f_functions_on_a_coarse_grid() {
    let m = rotated(&molecule(&[("F", [0.0; 3]), ("H", [0.0, 0.2, 1.7])], 0, 1));
    let grid = GridSpec {
        radial: 30,
        angular: 50,
        prune: true,
    };
    compare_with_finite_differences(&m, "cc-pVTZ", &dft(Pbe, grid), Restricted);
}

fn check_fixtures(chosen: impl Fn(&str, Functional) -> bool) -> usize {
    let grid = GridSpec {
        prune: false,
        ..GridSpec::FINE
    };
    let options = ScfOptions {
        gradient_tol: 1e-7,
        ..ScfOptions::default()
    };
    let mut count = 0;
    for case in dft_fixtures() {
        let f = case.functional.unwrap();
        if !chosen(&case.name, f) {
            continue;
        }
        let r = if case.unrestricted {
            Unrestricted
        } else {
            Restricted
        };
        let (m, b, theory) = (&case.molecule, &case.basis, dft(f, grid));
        let result = run_scf(m, b, &theory, r, &options, None).unwrap();
        let ours = gradient(m, b, &theory, &result).unwrap();
        assert!(total_force(&ours) < 1e-6);
        let pairs = ours.iter().flatten().zip(case.gradient.iter().flatten());
        let error = pairs.fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()));
        assert!(error < 1e-6, "{} {f:?}: {error:.1e}", case.name);
        count += 1;
    }
    count
}

#[test]
fn gradients_equal_reference() {
    let chosen = |name: &str, f| match name {
        "HF" => true,
        "OH" => f == B3lypVwn5,
        "O2" => f == Pbe0,
        "HCl" => f == Svwn5,
        _ => f == Pbe,
    };
    assert_eq!(check_fixtures(chosen), 14);
}

#[test]
#[ignore = "slow"]
fn all_gradients_equal_reference() {
    assert_eq!(check_fixtures(|_, _| true), 50);
}

#[test]
fn hartree_fock_is_a_theory_too() {
    let m = molecule(&WATER, 0, 1);
    let b = BasisSet::load("6-31G*", &m, None).unwrap();
    let result = run_hf(&m, &b, Restricted, &tight(), None).unwrap();
    let general = gradient(&m, &b, &Theory::HartreeFock, &result).unwrap();
    let special = hf_gradient(&m, &b, &result).unwrap();
    for (a, b) in general.iter().flatten().zip(special.iter().flatten()) {
        assert!((a - b).abs() < 1e-12);
    }
}

#[test]
fn one_electron_and_one_atom() {
    let ion = molecule(&[("H", [0.0; 3]), ("H", [0.3, 0.4, 1.93])], 1, 2);
    let theory = dft(Pbe, GridSpec::DEFAULT);
    compare_with_finite_differences(&ion, "6-31G**", &theory, Unrestricted);
    let atom = molecule(&[("Ne", [0.1, 0.2, 0.3])], 0, 1);
    let b = BasisSet::load("6-31G*", &atom, None).unwrap();
    let forces = gradient(&atom, &b, &theory, &scf(&atom, &b, &theory, Restricted)).unwrap();
    assert!(total_force(&forces) < 1e-9);
}

#[test]
fn unknown_grid_is_refused() {
    let m = molecule(&WATER, 0, 1);
    let b = BasisSet::load("STO-3G", &m, None).unwrap();
    let result = run_hf(&m, &b, Restricted, &ScfOptions::default(), None).unwrap();
    let grid = GridSpec {
        angular: 300,
        ..GridSpec::DEFAULT
    };
    let error = gradient(&m, &b, &dft(Pbe, grid), &result).unwrap_err();
    assert!(matches!(error, ScfError::UnsupportedGrid { .. }));
}
