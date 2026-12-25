//! Kohn-Sham energies against PySCF.

mod common;

use common::{
    WATER, dft_fixtures, grid_fixture, largest_difference, molecule, random_symmetric, rotated,
    water,
};
use faer::{Mat, Scale};
use meta_basis::BasisSet;
use meta_mol::Molecule;
use meta_scf::Functional::{B3lypVwn5, B3lypVwnRpa, Pbe, Pbe0, Svwn5};
use meta_scf::Reference::{Restricted, Unrestricted};
use meta_scf::{
    Functional, Grid, GridSpec, Reference, ScfError, ScfOptions, ScfResult, Theory, run_hf,
    run_ks_on_grid, run_scf, xc_matrix,
};

const ALL: [Functional; 5] = [Svwn5, Pbe, B3lypVwn5, B3lypVwnRpa, Pbe0];

const FINE_UNPRUNED: GridSpec = GridSpec {
    prune: false,
    ..GridSpec::FINE
};

fn ks(
    m: &Molecule,
    b: &BasisSet,
    functional: Functional,
    grid: GridSpec,
    r: Reference,
) -> Result<ScfResult, ScfError> {
    let theory = Theory::Dft { functional, grid };
    run_scf(m, b, &theory, r, &ScfOptions::default(), None)
}

fn small(m: &Molecule) -> BasisSet {
    BasisSet::load("6-31G*", m, None).unwrap()
}

#[test]
fn energies_on_the_same_points() {
    let water = water();
    let oh = molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.0, 1.8331])], 0, 2);
    for (file, m, r, count) in [
        ("grid_water.json", water, Restricted, 5),
        ("grid_oh.json", oh, Unrestricted, 1),
    ] {
        let data = grid_fixture(file);
        let grid = Grid::from_points(data.points, data.weights, data.owner);
        assert_eq!(data.energies.len(), count);
        for (name, expected) in data.energies {
            let f = Functional::parse(&name).unwrap();
            let run = run_ks_on_grid(&m, &small(&m), f, &grid, r, &ScfOptions::default());
            let result = run.unwrap();
            let error = result.energy - expected;
            assert!(error.abs() < 1e-7, "{file} {name}: {error:.1e}");
            assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        }
    }
}

fn check_fixtures(chosen: impl Fn(&str, Functional) -> bool) -> usize {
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
        let result = ks(&case.molecule, &case.basis, f, FINE_UNPRUNED, r)
            .unwrap_or_else(|e| panic!("{} {f:?}: {e}", case.name));
        let error = result.energy - case.energy;
        assert!(error.abs() < 1e-7, "{} {f:?}: {error:.1e}", case.name);
        count += 1;
    }
    count
}

/// Every functional and every molecule at least once.
#[test]
fn energies_equal_reference() {
    let chosen = |name: &str, f| match name {
        "HF" => true,
        "OH" => f == B3lypVwn5,
        "CH3" => f == Pbe,
        "O2" => f == Pbe0,
        "HCl" => f == Svwn5,
        _ => f == Pbe,
    };
    assert_eq!(check_fixtures(chosen), 14);
}

#[test]
#[ignore = "slow"]
fn all_energies_equal_reference() {
    assert_eq!(check_fixtures(|_, _| true), 50);
}

/// Rough screening makes the Coulomb matrix a little wrong in every iteration. The energy must not
/// move with these errors, or the calculation goes on long after the orbitals have converged.
#[test]
fn screening_does_not_delay_convergence() {
    let cases = dft_fixtures();
    for (name, theory, r) in [
        ("C2H4", Some(Pbe), Restricted),
        ("H2CO", Some(Pbe), Unrestricted),
        ("H2CO", Some(Pbe0), Restricted),
        ("C2H4", None, Unrestricted),
    ] {
        let m = &cases.iter().find(|c| c.name == name).unwrap().molecule;
        let theory = theory.map_or(Theory::HartreeFock, |functional| Theory::Dft {
            functional,
            grid: GridSpec::DEFAULT,
        });
        let [exact, rough] = [1e-14, 1e-9].map(|coulomb| {
            let mut options = ScfOptions::default();
            options.thresholds.coulomb = coulomb;
            run_scf(m, &small(m), &theory, r, &options, None).unwrap()
        });
        assert!(
            rough.iterations <= exact.iterations + 1,
            "{name} {theory:?} {r:?}: {} iterations instead of {}",
            rough.iterations,
            exact.iterations
        );
        let error = rough.energy - exact.energy;
        assert!(error.abs() < 1e-7, "{name} {theory:?} {r:?}: {error:.1e}");
    }
}

#[test]
fn unrestricted_equals_restricted_for_paired_spins() {
    let m = water();
    for f in [Svwn5, Pbe, B3lypVwn5] {
        let [a, b] = [Restricted, Unrestricted]
            .map(|r| ks(&m, &small(&m), f, GridSpec::DEFAULT, r).unwrap().energy);
        assert!((a - b).abs() < 1e-9, "{f:?}: {a} {b}");
    }
}

#[test]
fn pruning_and_rotation_change_little() {
    let m = water();
    let turned = rotated(&m);
    for f in [Pbe, B3lypVwn5] {
        let energy = |m: &Molecule, grid| ks(m, &small(m), f, grid, Restricted).unwrap().energy;
        let unpruned = GridSpec {
            prune: false,
            ..GridSpec::DEFAULT
        };
        let reference = energy(&m, unpruned);
        for other in [
            energy(&m, GridSpec::DEFAULT),
            energy(&turned, GridSpec::DEFAULT),
        ] {
            assert!(
                (other - reference).abs() < 2e-5,
                "{f:?}: {other} {reference}"
            );
        }
    }
}

/// With one electron nothing is left to screen: exchange has to cancel Coulomb.
#[test]
fn one_electron() {
    let atom = molecule(&[("H", [0.0; 3])], 0, 2);
    let ion = molecule(&[("H", [0.0; 3]), ("H", [0.3, 0.4, 1.93])], 1, 2);
    for m in [atom, ion] {
        let b = BasisSet::load("6-311++G**", &m, None).unwrap();
        let exact = run_hf(&m, &b, Unrestricted, &ScfOptions::default(), None).unwrap();
        for f in ALL {
            let result = ks(&m, &b, f, GridSpec::DEFAULT, Unrestricted).unwrap();
            assert_eq!(result.spins[1].occupied, 0);
            let error = (result.energy - exact.energy).abs();
            assert!(error < 0.03, "{f:?}: {} {}", result.energy, exact.energy);
        }
    }
}

#[test]
fn electrons_are_counted() {
    let m = water();
    let b = small(&m);
    let result = ks(&m, &b, Pbe, GridSpec::DEFAULT, Restricted).unwrap();
    let grid = Grid::new(&m, GridSpec::DEFAULT).unwrap();
    let xc = xc_matrix(&b, &grid, Pbe, &[result.spins[0].density.as_ref()]);
    assert!((xc.electrons - 10.0).abs() < 1e-4, "{}", xc.electrons);
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
}

#[test]
fn coarse_grid_gives_a_warning() {
    let m = water();
    let grid = GridSpec {
        radial: 8,
        angular: 14,
        prune: false,
    };
    let result = ks(&m, &small(&m), Svwn5, grid, Restricted).unwrap();
    let warned = result.warnings.iter().any(|w| w.contains("grid"));
    assert!(warned, "{:?}", result.warnings);
}

#[test]
fn unknown_grid_is_refused() {
    let m = water();
    let grid = GridSpec {
        angular: 300,
        ..GridSpec::DEFAULT
    };
    let error = ks(&m, &small(&m), Pbe, grid, Restricted).unwrap_err();
    assert!(matches!(error, ScfError::UnsupportedGrid { .. }));
}

/// The potential is the derivative of the energy, for f functions and both kinds of basis.
#[test]
fn potential_is_the_derivative_of_the_energy() {
    use meta_basis::AngularKind::{Cartesian, Spherical};
    let mut atoms = WATER;
    atoms[1].1[2] = 0.5;
    let m = molecule(&atoms, 0, 1);
    let spec = GridSpec {
        radial: 20,
        angular: 50,
        prune: false,
    };
    let grid = Grid::new(&m, spec).unwrap();
    for (name, kind) in [("cc-pVTZ", Spherical), ("cc-pVTZ", Cartesian)] {
        let b = BasisSet::load(name, &m, Some(kind)).unwrap();
        let n = b.len();
        let start = run_hf(&m, &b, Restricted, &ScfOptions::default(), None).unwrap();
        let total = &start.spins[0].density;
        let change = random_symmetric(n, 5);
        let product = |v: &Mat<f64>| {
            let pairs = (0..n).flat_map(|i| (0..n).map(move |j| (i, j)));
            pairs.map(|p| v[p] * change[p]).sum::<f64>()
        };
        for f in [Svwn5, Pbe, B3lypVwn5] {
            // Paired electrons, and alpha with a different beta.
            for spins in [
                vec![total.clone()],
                vec![Scale(0.6) * total, Scale(0.4) * total],
            ] {
                for changed in 0..spins.len() {
                    let step = 1e-5;
                    let energy = |by: f64| {
                        let mut spins = spins.clone();
                        spins[changed] += Scale(by * step) * &change;
                        let views: Vec<_> = spins.iter().map(|d| d.as_ref()).collect();
                        xc_matrix(&b, &grid, f, &views).energy
                    };
                    let views: Vec<_> = spins.iter().map(|d| d.as_ref()).collect();
                    let xc = xc_matrix(&b, &grid, f, &views);
                    assert_eq!(xc.potentials.len(), spins.len());
                    let v = &xc.potentials[changed];
                    assert!(largest_difference(v, &v.transpose().to_owned()) < 1e-14);
                    let exact = product(v);
                    let difference = (energy(1.0) - energy(-1.0)) / (2.0 * step);
                    assert!(
                        (exact - difference).abs() < 1e-6 * exact.abs().max(1.0),
                        "{kind:?} {f:?} {} {changed}: {exact} {difference}",
                        spins.len()
                    );
                }
            }
        }
    }
}
