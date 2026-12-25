//! Restricted Hartree-Fock against PySCF, and how the SCF behaves when things are difficult.

mod common;

use approx::assert_abs_diff_eq;
use common::{WATER, fixtures, largest_difference, molecule, water};
use faer::Mat;
use meta_basis::AngularKind::{self, Cartesian, Spherical};
use meta_basis::{BasisError, BasisSet, Shell};
use meta_mol::Molecule;
use meta_scf::{
    JkBuilder, JkThresholds, Reference, ScfError, ScfOptions, ScfResult, run_hf, sad_density,
};

fn load(name: &str, m: &Molecule, kind: AngularKind) -> BasisSet {
    BasisSet::load(name, m, Some(kind)).unwrap()
}

fn rhf(m: &Molecule, basis: &BasisSet) -> Result<ScfResult, ScfError> {
    run_hf(
        m,
        basis,
        Reference::Restricted,
        &ScfOptions::default(),
        None,
    )
}

fn total_electrons(m: &Molecule, basis: &BasisSet, density: &Mat<f64>) -> f64 {
    assert_eq!(density.nrows(), basis.len(), "{} atoms", m.atoms().len());
    let overlap = meta_ints::overlap(basis);
    let mut sum = 0.0;
    for i in 0..basis.len() {
        for j in 0..basis.len() {
            sum += density[(i, j)] * overlap[(j, i)];
        }
    }
    sum
}

#[test]
fn water_table() {
    for (name, kind, energy) in [
        ("STO-3G", Spherical, -74.9420799540),
        ("6-31G*", Cartesian, -75.9747482612),
        ("6-31G*", Spherical, -75.9736804699),
        ("cc-pVTZ", Spherical, -76.0179218512),
        ("def2-TZVP", Spherical, -76.0205776849),
    ] {
        let m = water();
        let basis = load(name, &m, kind);
        let result = rhf(&m, &basis).unwrap();
        assert_abs_diff_eq!(result.energy, energy, epsilon = 1e-7);
        assert_eq!(result.spins.len(), 1);
        assert_eq!(result.spins[0].occupied, 5);
        assert_eq!(result.dropped_functions, 0);
        assert_eq!(result.s_squared, 0.0);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let electrons = total_electrons(&m, &basis, &result.spins[0].density);
        assert_abs_diff_eq!(electrons, 10.0, epsilon = 1e-9);
    }
}

#[test]
fn closed_shell_fixtures() {
    let cases: Vec<_> = fixtures().into_iter().filter(|c| !c.unrestricted).collect();
    assert!(cases.len() >= 20);
    for case in cases {
        let result =
            rhf(&case.molecule, &case.basis).unwrap_or_else(|e| panic!("{}: {e}", case.name));
        let error = (result.energy - case.energy).abs();
        assert!(
            error <= 1e-7,
            "{}: {} and {}",
            case.name,
            result.energy,
            case.energy
        );
    }
}

#[test]
fn orbitals_are_orthonormal_and_make_the_density() {
    let m = water();
    let basis = load("6-31G*", &m, Cartesian);
    let result = rhf(&m, &basis).unwrap();
    let spin = &result.spins[0];
    let overlap = meta_ints::overlap(&basis);
    let product = spin.coefficients.transpose() * &overlap * &spin.coefficients;
    let identity = Mat::<f64>::identity(product.nrows(), product.ncols());
    assert!(largest_difference(&product, &identity) <= 1e-10);
    let occupied = spin.coefficients.subcols(0, spin.occupied);
    let density = occupied * occupied.transpose() * faer::Scale(2.0);
    assert!(largest_difference(&density, &spin.density) <= 1e-5);
    assert!(spin.energies.is_sorted());
    // Koopmans: water's highest occupied orbital lies near -0.5 hartree.
    assert_abs_diff_eq!(spin.energies[4], -0.49, epsilon = 0.03);
}

#[test]
fn moved_and_rotated() {
    let m = water();
    let moved: Vec<[f64; 3]> = m
        .atoms()
        .iter()
        .map(|a| {
            // About z by 0.7, then about x by 1.1, then a shift.
            let [x, y, z] = a.position;
            let (x, y) = (
                0.7_f64.cos() * x - 0.7_f64.sin() * y,
                0.7_f64.sin() * x + 0.7_f64.cos() * y,
            );
            let (y, z) = (
                1.1_f64.cos() * y - 1.1_f64.sin() * z,
                1.1_f64.sin() * y + 1.1_f64.cos() * z,
            );
            [x + 3.0, y - 2.0, z + 5.0]
        })
        .collect();
    let moved = m.with_positions(&moved).unwrap();
    for kind in [Cartesian, Spherical] {
        let before = rhf(&m, &load("6-31G*", &m, kind)).unwrap();
        let after = rhf(&moved, &load("6-31G*", &moved, kind)).unwrap();
        assert_abs_diff_eq!(before.energy, after.energy, epsilon = 1e-8);
    }
}

#[test]
fn incremental_equals_full() {
    let m = water();
    let basis = load("cc-pVTZ", &m, Spherical);
    let energy = |full_rebuild_every| {
        let options = ScfOptions {
            full_rebuild_every,
            ..ScfOptions::default()
        };
        run_hf(&m, &basis, Reference::Restricted, &options, None)
            .unwrap()
            .energy
    };
    assert_abs_diff_eq!(energy(1), energy(10), epsilon = 1e-8);
}

#[test]
fn final_energy_is_from_a_full_build() {
    // With coarse screening, the errors of the increments would show in the energy.
    let m = water();
    let basis = load("cc-pVTZ", &m, Spherical);
    let thresholds = JkThresholds {
        coulomb: 1e-7,
        exchange: 1e-7,
    };
    let options = ScfOptions {
        thresholds,
        energy_tol: 1e-5,
        gradient_tol: 1e-4,
        full_rebuild_every: 1000,
        ..ScfOptions::default()
    };
    let result = run_hf(&m, &basis, Reference::Restricted, &options, None).unwrap();
    let density = &result.spins[0].density;
    let (j, k) = JkBuilder::new(&basis, thresholds)
        .build(&[density.as_ref()], true)
        .remove(0);
    let core = meta_ints::kinetic(&basis) + meta_ints::nuclear(&basis, &m);
    let mut energy = m.nuclear_repulsion();
    for i in 0..basis.len() {
        for l in 0..basis.len() {
            let two = 0.5 * j[(i, l)] - 0.25 * k.as_ref().unwrap()[(i, l)];
            energy += density[(i, l)] * (core[(i, l)] + two);
        }
    }
    assert_abs_diff_eq!(result.energy, energy, epsilon = 1e-11);
}

#[test]
fn not_converged_is_an_error() {
    let m = water();
    let options = ScfOptions {
        max_iter: 2,
        ..ScfOptions::default()
    };
    let error = run_hf(
        &m,
        &load("6-31G*", &m, Cartesian),
        Reference::Restricted,
        &options,
        None,
    )
    .expect_err("two iterations cannot be enough");
    assert!(
        matches!(error, ScfError::NotConverged { iterations: 2, .. }),
        "{error}"
    );
}

/// Fourteen hydrogen atoms in a ring, 1.2 bohr apart. With twelve the highest pair of orbitals
/// would be half filled, which gives several solutions to choose from.
fn hydrogen_ring() -> Molecule {
    let radius = 0.6 / (std::f64::consts::PI / 14.0).sin();
    let atoms: Vec<_> = (0..14)
        .map(|i| {
            let angle = std::f64::consts::PI / 7.0 * f64::from(i);
            ("H", [radius * angle.cos(), radius * angle.sin(), 0.0])
        })
        .collect();
    molecule(&atoms, 0, 1)
}

#[test]
fn diffuse_near_dependence() {
    let m = hydrogen_ring();
    let basis = load("6-31++G**", &m, Cartesian);
    let result = rhf(&m, &basis).unwrap();
    assert!(result.dropped_functions > 0);
    assert_eq!(
        result.spins[0].coefficients.ncols(),
        basis.len() - result.dropped_functions
    );
    let warned = result
        .warnings
        .iter()
        .any(|w| w.contains("nearly dependent"));
    assert!(warned, "{:?}", result.warnings);
    // Dropping a few more must not matter to this many digits.
    let options = ScfOptions {
        overlap_cutoff: 1e-5,
        ..ScfOptions::default()
    };
    let other = run_hf(&m, &basis, Reference::Restricted, &options, None).unwrap();
    assert_abs_diff_eq!(result.energy, other.energy, epsilon = 1e-6);
}

#[test]
fn sad_electron_count() {
    let hbr = molecule(&[("H", [0.0; 3]), ("Br", [0.0, 0.0, 2.67])], 0, 1);
    let potassium = molecule(&[("K", [0.0; 3])], 0, 2);
    for (m, electrons) in [(water(), 10.0), (hbr, 36.0), (potassium, 19.0)] {
        for kind in [Cartesian, Spherical] {
            let basis = load("6-31G*", &m, kind);
            let density = sad_density(&m, &basis).unwrap();
            assert_abs_diff_eq!(
                total_electrons(&m, &basis, &density),
                electrons,
                epsilon = 1e-6
            );
        }
    }
}

#[test]
fn sad_atoms_are_round() {
    // The three p functions of an oxygen atom are equally occupied, although it has only four
    // p electrons.
    let m = molecule(&[("O", [0.0; 3])], 0, 3);
    let basis = load("6-31G*", &m, Spherical);
    let density = sad_density(&m, &basis).unwrap();
    for shell in basis.shells().iter().filter(|s| s.l == 1) {
        let [x, y, z] = [0, 1, 2].map(|k| density[(shell.offset + k, shell.offset + k)]);
        assert!(x > 0.01);
        assert_abs_diff_eq!(x, y, epsilon = 1e-10);
        assert_abs_diff_eq!(x, z, epsilon = 1e-10);
    }
}

#[test]
fn sad_beats_core_guess() {
    let case = fixtures().into_iter().find(|c| c.name == "C2H4").unwrap();
    let sad = rhf(&case.molecule, &case.basis).unwrap();
    // From no electrons at all, the first Fock matrix is the core Hamiltonian.
    let none = Mat::zeros(case.basis.len(), case.basis.len());
    let core = run_hf(
        &case.molecule,
        &case.basis,
        Reference::Restricted,
        &ScfOptions::default(),
        Some(&[none]),
    )
    .unwrap();
    assert_abs_diff_eq!(sad.energy, core.energy, epsilon = 1e-8);
    assert!(
        sad.iterations <= core.iterations,
        "{} and {}",
        sad.iterations,
        core.iterations
    );
}

#[test]
fn a_stall_does_not_end_in_a_higher_state() {
    // Without the recovery this ends 0.013 hartree higher.
    let m = molecule(&[("Li", [0.0; 3]), ("F", [0.0, 0.0, 12.0])], 0, 1);
    let result = rhf(&m, &load("3-21G", &m, Cartesian)).unwrap();
    assert_abs_diff_eq!(result.energy, -106.066027, epsilon = 1e-6);
}

#[test]
fn supplied_guess_converges_quickly() {
    let m = water();
    let basis = load("6-31G*", &m, Cartesian);
    let first = rhf(&m, &basis).unwrap();
    let guess = [first.spins[0].density.clone()];
    let options = ScfOptions::default();
    let again = run_hf(&m, &basis, Reference::Restricted, &options, Some(&guess)).unwrap();
    assert!(again.iterations <= 3, "{} iterations", again.iterations);
    assert_abs_diff_eq!(first.energy, again.energy, epsilon = 1e-8);
}

#[test]
fn unusable_guesses_are_refused() {
    let m = water();
    let basis = load("6-31G*", &m, Cartesian);
    let run = |guess: &[Mat<f64>]| {
        run_hf(
            &m,
            &basis,
            Reference::Restricted,
            &ScfOptions::default(),
            Some(guess),
        )
        .err()
    };
    assert!(matches!(
        run(&[Mat::zeros(3, 3)]),
        Some(ScfError::Unsupported { .. })
    ));
    assert!(matches!(run(&[]), Some(ScfError::Unsupported { .. })));
    let nan = Mat::from_fn(basis.len(), basis.len(), |_, _| f64::NAN);
    assert!(matches!(run(&[nan]), Some(ScfError::NotFinite { .. })));
}

#[test]
fn only_the_symmetric_part_of_a_guess_counts() {
    let m = water();
    let basis = load("6-31G*", &m, Cartesian);
    let run = |guess: Mat<f64>| {
        let options = ScfOptions::default();
        run_hf(&m, &basis, Reference::Restricted, &options, Some(&[guess])).unwrap()
    };
    let guess = sad_density(&m, &basis).unwrap();
    let skew = Mat::from_fn(basis.len(), basis.len(), |i, j| 0.1 * (i as f64 - j as f64));
    let (even, odd) = (run(guess.clone()), run(guess + skew));
    assert_abs_diff_eq!(even.energy, odd.energy, epsilon = 1e-9);
    assert_eq!(even.iterations, odd.iterations);
}

#[test]
fn basis_of_another_geometry_is_refused() {
    let m = water();
    let basis = load("6-31G*", &m, Cartesian);
    let mut positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    positions[1][0] += 0.1;
    let moved = m.with_positions(&positions).unwrap();
    assert!(matches!(
        rhf(&moved, &basis),
        Err(ScfError::Unsupported { .. })
    ));
    assert!(matches!(
        sad_density(&moved, &basis),
        Err(ScfError::Unsupported { .. })
    ));
    assert!(rhf(&moved, &basis.at(&moved)).is_ok());
    // Fewer atoms than the basis set was made for.
    let atom = molecule(&WATER[..1], 0, 1);
    assert!(matches!(
        rhf(&atom, &basis),
        Err(ScfError::Unsupported { .. })
    ));
}

#[test]
fn empty_basis() {
    let basis = BasisSet::from_shells(Vec::new(), Cartesian);
    let error = rhf(&water(), &basis).err();
    let expected = matches!(
        error,
        Some(ScfError::TooFewFunctions {
            functions: 0,
            electrons: 10
        })
    );
    assert!(expected, "{error:?}");
}

/// No atom has electrons in g functions, so the starting guess must leave them empty.
#[test]
fn g_functions_lower_the_energy() {
    let m = water();
    let basis = load("6-31G*", &m, Spherical);
    let mut shells = basis.shells().to_vec();
    let exponent = 1.5_f64;
    // The normalization of x⁴ exp(-αr²), with ∫ x⁸ exp(-2αx²) dx = 105/16 (2α)⁻⁴ (π/2α)^½.
    let square = 105.0 / 16.0
        * (2.0 * exponent).powi(-4)
        * (std::f64::consts::PI / (2.0 * exponent)).powf(1.5);
    shells.push(Shell {
        atom: 0,
        l: 4,
        center: m.atoms()[0].position,
        exps: vec![exponent],
        coefs: vec![square.sqrt().recip()],
        offset: 0,
    });
    let without = rhf(&m, &basis).unwrap().energy;
    let with = rhf(&m, &BasisSet::from_shells(shells, Spherical))
        .unwrap()
        .energy;
    assert!(
        with < without - 1e-5 && with > without - 1e-2,
        "{with} {without}"
    );
}

#[test]
fn restricted_triplet_is_rejected() {
    let m = molecule(&WATER, 0, 3);
    let error = rhf(&m, &load("6-31G*", &m, Cartesian)).err();
    assert!(matches!(
        error,
        Some(ScfError::RestrictedNeedsSinglet { multiplicity: 3 })
    ));
}

#[test]
fn too_few_functions() {
    // Water with four electrons too many for STO-3G's seven functions.
    let m = molecule(&WATER, -6, 1);
    let error = rhf(&m, &load("STO-3G", &m, Spherical)).err();
    let expected = matches!(
        error,
        Some(ScfError::TooFewFunctions {
            functions: 7,
            electrons: 16
        })
    );
    assert!(expected, "{error:?}");
}

#[test]
fn basis_errors_are_passed_up() {
    let missing = BasisError::MissingElement {
        basis: "cc-pVTZ",
        symbol: "K",
    };
    let error = ScfError::from(missing.clone());
    assert_eq!(error.to_string(), missing.to_string());
}
