//! The engine as other parts of the program use it.

mod common;

use approx::assert_abs_diff_eq;
use common::{molecule, water};
use meta_basis::AngularKind;
use meta_mol::{EnergyModel, Need};
use meta_scf::{
    Functional, GridSpec, QmEngine, Reference, RunRecord, ScfError, ScfOptions, Theory,
};

fn hartree_fock(basis: &str) -> QmEngine {
    QmEngine::new(Theory::HartreeFock, basis)
}

#[test]
fn water_through_the_interface() {
    for (basis, kind, energy, oxygen_y, hydrogen_x) in [
        ("STO-3G", None, -74.9420799540, -0.09744138, 0.08630006),
        ("6-31G(d)", None, -75.9747482612, -0.12337522, 0.08617364),
        (
            "6-31G*",
            Some(AngularKind::Spherical),
            -75.9736804699,
            -0.12252540,
            0.08559753,
        ),
    ] {
        let engine = QmEngine {
            kind,
            ..hartree_fock(basis)
        };
        let model: &dyn EnergyModel = &engine;
        let only_energy = model.evaluate(&water(), Need::Energy).unwrap();
        assert_abs_diff_eq!(only_energy.energy, energy, epsilon = 1e-7);
        assert_eq!(only_energy.gradient, None);
        let both = model.evaluate(&water(), Need::Gradient).unwrap();
        assert_abs_diff_eq!(both.energy, energy, epsilon = 1e-7);
        let gradient = both.gradient.unwrap();
        assert_abs_diff_eq!(gradient[0][1], oxygen_y, epsilon = 1e-6);
        assert_abs_diff_eq!(gradient[1][0], hydrogen_x, epsilon = 1e-6);
    }
}

#[test]
fn failures_carry_their_reason() {
    let engine = QmEngine {
        options: ScfOptions {
            max_iter: 2,
            ..ScfOptions::default()
        },
        ..hartree_fock("STO-3G")
    };
    let error = engine.evaluate(&water(), Need::Energy).unwrap_err();
    assert!(error.message.contains("did not converge"), "{error}");
    let source = error.source.unwrap();
    assert!(matches!(
        source.downcast_ref::<ScfError>(),
        Some(ScfError::NotConverged { iterations: 2, .. })
    ));
}

#[test]
fn the_reference_follows_the_spin() {
    let hydroxyl = molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.0, 1.8331])], 0, 2);
    let record = hartree_fock("6-31G*").run(&hydroxyl, Need::Energy).unwrap();
    assert_eq!(record.reference, "unrestricted");
    assert_abs_diff_eq!(record.energy, -75.3821418719, epsilon = 1e-7);
    assert_abs_diff_eq!(record.s_squared, 0.755341, epsilon = 1e-4);
    let record = hartree_fock("STO-3G").run(&water(), Need::Energy).unwrap();
    assert_eq!(record.reference, "restricted");
    let asked = QmEngine {
        reference: Some(Reference::Unrestricted),
        ..hartree_fock("STO-3G")
    };
    let asked = asked.run(&water(), Need::Energy).unwrap();
    assert_eq!(asked.reference, "unrestricted");
}

#[test]
fn the_record_is_complete_and_survives_json() {
    let engine = QmEngine {
        theory: Theory::Dft {
            functional: Functional::B3lypVwn5,
            grid: GridSpec::DEFAULT,
        },
        ..hartree_fock("6-31g*")
    };
    let record = engine.run(&water(), Need::Gradient).unwrap();
    assert_eq!(record.method, "b3lyp5");
    let variant = record.functional.as_deref().unwrap();
    assert!(variant.contains("VWN5"), "{variant}");
    assert_eq!(record.basis, "6-31G*");
    assert_eq!(record.kind, "cartesian");
    assert_eq!(record.functions, 19);
    let grid = record.grid.as_ref().unwrap();
    assert_eq!((grid.radial, grid.angular, grid.pruned), (75, 302, true));
    assert_eq!(record.thresholds.energy, 1e-8);
    assert_eq!(record.thresholds.orbital_gradient, 1e-6);
    assert_eq!(record.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(record.threads, rayon::current_num_threads());
    assert_eq!((record.charge, record.multiplicity), (0, 1));
    assert_eq!(record.atoms[0].symbol, "O");
    assert_eq!(record.atoms[1].position, water().atoms()[1].position);
    assert_eq!(record.gradient.as_ref().unwrap().len(), 3);
    assert_eq!(record.charges.len(), 3);
    assert!(record.dipole[1] > 0.5);
    assert!(record.iterations > 3 && record.wall_seconds > 0.0);
    assert!(record.approximations.is_empty() && record.warnings.is_empty());

    let text = serde_json::to_string(&record).unwrap();
    assert_eq!(serde_json::from_str::<RunRecord>(&text).unwrap(), record);
}

#[test]
fn density_fitting_is_recorded() {
    let engine = QmEngine {
        options: ScfOptions {
            density_fitting: true,
            ..ScfOptions::default()
        },
        ..hartree_fock("def2-SVP")
    };
    let record = engine.run(&water(), Need::Energy).unwrap();
    assert_eq!(record.approximations.len(), 1);
    assert!(record.approximations[0].contains("def2-universal-jfit"));
    // Known before anything is computed, so not after an SCF that fails.
    let hopeless = QmEngine {
        options: ScfOptions {
            max_iter: 1,
            ..engine.options.clone()
        },
        ..engine
    };
    assert!(matches!(
        hopeless.run(&water(), Need::Gradient),
        Err(ScfError::Unsupported { .. })
    ));
}

#[test]
fn methods_by_name() {
    let grid = GridSpec::FINE;
    assert_eq!(Theory::parse("HF", grid), Ok(Theory::HartreeFock));
    for name in ["svwn5", "pbe", "pbe0", "b3lyp5", "b3lyp-rpa"] {
        let theory = Theory::parse(name, grid).unwrap();
        assert_eq!(theory.name(), name);
        assert!(matches!(theory, Theory::Dft { grid: g, .. } if g == grid));
    }
    let unknown = Theory::parse("mp2", grid).unwrap_err().to_string();
    assert!(
        unknown.contains("hf") && unknown.contains("pbe0"),
        "{unknown}"
    );
    let vague = Theory::parse("b3lyp", grid).unwrap_err().to_string();
    assert!(
        vague.contains("b3lyp5") && vague.contains("b3lyp-rpa"),
        "{vague}"
    );
}

#[test]
fn density_reuse_keeps_the_energy() {
    let hydroxyl = molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.0, 1.8331])], 0, 2);
    let pbe = Theory::parse("pbe", GridSpec::DEFAULT).unwrap();
    for (m, theory) in [
        (water(), Theory::HartreeFock),
        (hydroxyl, Theory::HartreeFock),
        (water(), pbe),
    ] {
        let engine = QmEngine::new(theory, "6-31G*");
        let mut positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
        positions[1][0] += 0.05;
        positions[1][1] -= 0.05;
        let moved = m.with_positions(&positions).unwrap();
        let fresh = engine.run(&moved, Need::Gradient).unwrap();

        let reusing = engine.reusing_density();
        reusing.evaluate(&m, Need::Gradient).unwrap();
        let e = reusing.evaluate(&moved, Need::Gradient).unwrap();
        assert_abs_diff_eq!(e.energy, fresh.energy, epsilon = 1e-8);
        let record = reusing.record_at(&moved).unwrap();
        assert_eq!((record.energy, &record.gradient), (e.energy, &e.gradient));
        assert!(
            record.iterations < fresh.iterations,
            "{} {}",
            record.iterations,
            fresh.iterations
        );
        // A geometry that was not the last is computed.
        let first = reusing.record_at(&m).unwrap();
        assert_eq!(first.atoms[1].position, m.atoms()[1].position);
        assert!(first.gradient.is_some());
    }
}

#[test]
fn bad_density_is_not_fatal() {
    let engine = hartree_fock("6-31G*");
    let mut positions: Vec<[f64; 3]> = water().atoms().iter().map(|a| a.position).collect();
    positions[1] = [-1.0, -2.4, 1.0];
    let bent = water().with_positions(&positions).unwrap();
    let reusing = engine.clone().reusing_density();
    reusing.evaluate(&bent, Need::Gradient).unwrap();
    let e = reusing.evaluate(&water(), Need::Energy).unwrap();
    assert_abs_diff_eq!(e.energy, -75.9747482612, epsilon = 1e-7);
    // Nor is another molecule, with a density of another size, or another spin.
    let cation = molecule(&common::WATER, 1, 2);
    for m in [molecule(&[("He", [0.0; 3])], 0, 1), cation] {
        let fresh = engine.run(&m, Need::Energy).unwrap();
        let e = reusing.evaluate(&m, Need::Energy).unwrap();
        assert_abs_diff_eq!(e.energy, fresh.energy, epsilon = 1e-7);
    }
}

#[test]
fn the_label_names_what_changes_the_energy() {
    let engine = hartree_fock("6-31g(d)");
    let label = engine.label(&water()).unwrap();
    for part in ["method hf", "basis 6-31G*", "cartesian", "restricted"] {
        assert!(label.contains(part), "{label}");
    }
    let changed = |change: &dyn Fn(&mut QmEngine)| {
        let mut other = engine.clone();
        change(&mut other);
        other.label(&water()).unwrap() != label
    };
    assert!(changed(&|e| e.kind = Some(AngularKind::Spherical)));
    assert!(changed(&|e| e.reference = Some(Reference::Unrestricted)));
    assert!(changed(&|e| e.options.density_fitting = true));
    assert!(changed(&|e| e.options.energy_tol = 1e-6));
    assert!(changed(&|e| e.options.gradient_tol = 1e-4));
    assert!(changed(&|e| e.options.overlap_cutoff = 1e-4));
    assert!(changed(&|e| e.options.thresholds.coulomb *= 10.0));
    assert!(changed(&|e| e.options.thresholds.exchange *= 10.0));
    assert!(!changed(&|e| e.options.max_iter = 7));
    assert!(!changed(&|e| e.kind = Some(AngularKind::Cartesian)));
    assert!(hartree_fock("nonsense").label(&water()).is_err());
}
