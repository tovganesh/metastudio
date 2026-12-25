//! Density-fitted Coulomb against PySCF and against the exact one.

mod common;

use common::{Case, cases, fixture, largest_difference, molecule, water};
use faer::Mat;
use meta_basis::{AngularKind, BasisSet};
use meta_scf::{
    Functional, GridSpec, JkBuilder, JkThresholds, Reference, RiJ, ScfError, ScfOptions, Theory,
    gradient, run_hf, run_scf, sad_density,
};

const FITTING: &str = "def2-universal-jfit";

fn fitted() -> ScfOptions {
    ScfOptions {
        density_fitting: true,
        ..ScfOptions::default()
    }
}

/// The grid of the fixtures.
fn theory(case: &Case) -> Theory {
    Theory::Dft {
        functional: case.functional.unwrap(),
        grid: GridSpec {
            prune: false,
            ..GridSpec::FINE
        },
    }
}

fn reference(case: &Case) -> Reference {
    if case.unrestricted {
        Reference::Unrestricted
    } else {
        Reference::Restricted
    }
}

#[test]
fn energies_equal_reference() {
    let exact = fixture("ri.json");
    for (i, case) in cases("ri.json").iter().enumerate() {
        let (theory, r) = (theory(case), reference(case));
        let result = run_scf(&case.molecule, &case.basis, &theory, r, &fitted(), None).unwrap();
        let error = result.energy - case.energy;
        assert!(error.abs() < 1e-7, "{} {error:.2e}", case.name);
        // The approximation is there, and it is small.
        let exact = exact["cases"][i]["exact_coulomb_energy"].as_f64().unwrap();
        let change = (result.energy - exact).abs() / case.molecule.atoms().len() as f64;
        assert!(1e-6 < change && change < 1e-4, "{} {change:.2e}", case.name);
    }
}

#[test]
fn it_is_off_by_default_and_named_when_on() {
    let m = water();
    let basis = BasisSet::load("STO-3G", &m, None).unwrap();
    let run =
        |options: &ScfOptions| run_hf(&m, &basis, Reference::Restricted, options, None).unwrap();
    let exact = run(&ScfOptions::default());
    assert!(!exact.density_fitted && exact.warnings.is_empty());
    let approximate = run(&fitted());
    assert!(approximate.density_fitted);
    assert!(
        approximate.warnings.iter().any(|w| w.contains(FITTING)),
        "{:?}",
        approximate.warnings
    );
    // PySCF's value. The fitting functions are not made for STO-3G: the change is 8e-4.
    let error = approximate.energy - -74.942908739712;
    assert!(error.abs() < 1e-7, "{error:.1e}");
}

#[test]
fn gradients_are_refused() {
    let m = water();
    let basis = BasisSet::load("STO-3G", &m, None).unwrap();
    let theory = Theory::Dft {
        functional: Functional::Pbe,
        grid: GridSpec::DEFAULT,
    };
    let r = Reference::Restricted;
    let result = run_scf(&m, &basis, &theory, r, &fitted(), None).unwrap();
    assert!(matches!(
        gradient(&m, &basis, &theory, &result),
        Err(ScfError::Unsupported { .. })
    ));
}

/// The largest error of the fitted Coulomb matrix for the density of separate atoms.
fn error_of(basis: &BasisSet, density: &Mat<f64>, fitting: &BasisSet) -> f64 {
    let exact = JkBuilder::new(basis, JkThresholds::default()).build(&[density.as_ref()], false);
    let fitted = RiJ::new(basis, fitting).unwrap().coulomb(density.as_ref());
    largest_difference(&exact[0].0, &fitted)
}

#[test]
fn matrix_is_close_to_the_exact_one() {
    let m = molecule(
        &[
            ("O", [0.0; 3]),
            ("C", [0.3, 2.2, -0.4]),
            ("S", [6.0, -3.0, 2.0]),
        ],
        0,
        1,
    );
    for kind in [AngularKind::Cartesian, AngularKind::Spherical] {
        let basis = BasisSet::load("cc-pVTZ", &m, Some(kind)).unwrap();
        let density = sad_density(&m, &basis).unwrap();
        let fitting = BasisSet::load(FITTING, &m, None).unwrap();
        let error = error_of(&basis, &density, &fitting);
        assert!(1e-7 < error && error < 5e-3, "{kind:?} {error:.1e}");
    }
}

#[test]
fn dependent_fitting_functions_do_no_harm() {
    let m = water();
    let basis = BasisSet::load("def2-SVP", &m, None).unwrap();
    let density = sad_density(&m, &basis).unwrap();
    let fitting = BasisSet::load(FITTING, &m, None).unwrap();
    let mut shells = fitting.shells().to_vec();
    shells.push(shells[0].clone());
    let doubled = BasisSet::from_shells(shells, fitting.kind());
    let once = RiJ::new(&basis, &fitting).unwrap();
    let twice = RiJ::new(&basis, &doubled).unwrap();
    let difference = largest_difference(
        &once.coulomb(density.as_ref()),
        &twice.coulomb(density.as_ref()),
    );
    assert!(difference < 1e-8, "{difference:.1e}");
}

#[test]
fn empty_fitting_set_is_refused() {
    let m = water();
    let basis = BasisSet::load("STO-3G", &m, None).unwrap();
    let empty = BasisSet::from_shells(Vec::new(), AngularKind::Spherical);
    assert!(matches!(
        RiJ::new(&basis, &empty),
        Err(ScfError::Unsupported { .. })
    ));
}

/// Threads add numbers up in a different order each time. That must stay far below the threshold
/// of the SCF, or the energy of a large molecule never settles.
#[test]
fn rounding_errors_are_not_amplified() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../metastudio/benchmarks/molecules/alpha-tocopherol.sdf"
    );
    let m = meta_mol::read_file(path.as_ref(), None, 1).unwrap();
    let basis = BasisSet::load("def2-SVP", &m, None).unwrap();
    let density = sad_density(&m, &basis).unwrap();
    let ri = RiJ::new(&basis, &BasisSet::load(FITTING, &m, None).unwrap()).unwrap();
    let energy = || {
        let coulomb = ri.coulomb(density.as_ref());
        let column = |j: usize| -> f64 {
            (0..basis.len())
                .map(|i| 0.5 * density[(i, j)] * coulomb[(i, j)])
                .sum()
        };
        (0..basis.len()).map(column).sum::<f64>()
    };
    let first = energy();
    for _ in 0..5 {
        let change = (energy() - first).abs();
        assert!(change < 1e-10, "{change:.1e} of {first}");
    }
}
