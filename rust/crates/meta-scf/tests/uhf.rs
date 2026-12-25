//! Unrestricted Hartree-Fock against PySCF.

mod common;

use approx::assert_abs_diff_eq;
use common::{fixtures, largest_difference, molecule, water};
use faer::Mat;
use meta_basis::AngularKind::Cartesian;
use meta_basis::BasisSet;
use meta_mol::Molecule;
use meta_scf::{Reference, ScfError, ScfOptions, ScfResult, run_hf};

fn uhf(m: &Molecule, basis: &BasisSet) -> Result<ScfResult, ScfError> {
    run_hf(
        m,
        basis,
        Reference::Unrestricted,
        &ScfOptions::default(),
        None,
    )
}

fn fixture(name: &str) -> common::Case {
    fixtures().into_iter().find(|c| c.name == name).unwrap()
}

#[test]
fn oh_radical() {
    let case = fixture("OH");
    let result = uhf(&case.molecule, &case.basis).unwrap();
    assert_abs_diff_eq!(result.energy, -75.3821418719, epsilon = 1e-7);
    assert_abs_diff_eq!(result.s_squared, 0.755341, epsilon = 1e-5);
    assert_eq!(result.spins.len(), 2);
    assert_eq!(
        result.spins.iter().map(|s| s.occupied).collect::<Vec<_>>(),
        [5, 4]
    );
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
}

#[test]
fn open_shell_fixtures() {
    let cases: Vec<_> = fixtures().into_iter().filter(|c| c.unrestricted).collect();
    assert!(cases.len() >= 8);
    // S² is less well converged than the energy; that of NO needs this for five digits.
    let options = ScfOptions {
        gradient_tol: 1e-7,
        ..ScfOptions::default()
    };
    let mut wrong = Vec::new();
    for case in cases {
        let run = run_hf(
            &case.molecule,
            &case.basis,
            Reference::Unrestricted,
            &options,
            None,
        );
        let result = run.unwrap_or_else(|e| panic!("{}: {e}", case.name));
        let energy = (result.energy - case.energy).abs() <= 1e-7;
        if !energy || (result.s_squared - case.s_squared).abs() > 1e-5 {
            wrong.push(format!(
                "{}: {} and {}, S² {} and {}",
                case.name, result.energy, case.energy, result.s_squared, case.s_squared
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn singlet_matches_restricted() {
    let m = water();
    let basis = BasisSet::load("6-31G*", &m, None).unwrap();
    let both = uhf(&m, &basis).unwrap();
    let one = run_hf(
        &m,
        &basis,
        Reference::Restricted,
        &ScfOptions::default(),
        None,
    )
    .unwrap();
    assert_abs_diff_eq!(both.energy, one.energy, epsilon = 1e-8);
    assert_abs_diff_eq!(both.s_squared, 0.0, epsilon = 1e-8);
    let total = &both.spins[0].density + &both.spins[1].density;
    assert!(largest_difference(&total, &one.spins[0].density) <= 1e-5);
}

#[test]
fn hydrogen_atom_and_h2_cation() {
    for name in ["H", "H2+"] {
        let case = fixture(name);
        let result = uhf(&case.molecule, &case.basis).unwrap();
        assert_abs_diff_eq!(result.energy, case.energy, epsilon = 1e-7);
        assert_abs_diff_eq!(result.s_squared, 0.75, epsilon = 1e-10);
        assert_eq!(result.spins[1].occupied, 0);
        assert_eq!(result.spins[1].density.norm_max(), 0.0);
        assert!(result.warnings.is_empty());
    }
}

#[test]
fn spin_contamination_warns() {
    // Nitric oxide in this basis set has an S² of 0.885, not the 0.75 of a doublet.
    let case = fixture("NO");
    let result = uhf(&case.molecule, &case.basis).unwrap();
    assert!(result.s_squared > 0.85);
    let warned = result.warnings.iter().any(|w| w.contains("S²"));
    assert!(warned, "{:?}", result.warnings);
}

#[test]
fn supplied_guess_can_break_the_symmetry() {
    // Far apart, two hydrogen atoms have one electron each, which only a guess that puts the
    // spins on different atoms leads to.
    let m = molecule(&[("H", [0.0; 3]), ("H", [0.0, 0.0, 10.0])], 0, 1);
    let basis = BasisSet::load("6-31G*", &m, Some(Cartesian)).unwrap();
    let half = basis.len() / 2;
    let on = |atom: usize| {
        Mat::from_fn(basis.len(), basis.len(), |i, j| {
            f64::from(u8::from(i == j && i == atom * half))
        })
    };
    let options = ScfOptions::default();
    let guess = [on(0), on(1)];
    let result = run_hf(&m, &basis, Reference::Unrestricted, &options, Some(&guess)).unwrap();
    let atom = molecule(&[("H", [0.0; 3])], 0, 2);
    let alone = uhf(&atom, &BasisSet::load("6-31G*", &atom, None).unwrap()).unwrap();
    assert_abs_diff_eq!(result.energy, 2.0 * alone.energy, epsilon = 1e-6);
    assert_abs_diff_eq!(result.s_squared, 1.0, epsilon = 1e-4);
    // Half singlet, half triplet.
    assert!(result.warnings.iter().any(|w| w.contains("S²")));
}

#[test]
fn one_guess_for_two_spins_is_refused() {
    let m = water();
    let basis = BasisSet::load("6-31G*", &m, None).unwrap();
    let guess = [Mat::zeros(basis.len(), basis.len())];
    let options = ScfOptions::default();
    let error = run_hf(&m, &basis, Reference::Unrestricted, &options, Some(&guess)).err();
    let message = error.unwrap().to_string();
    assert!(message.contains("2 matrices"), "{message}");
}
