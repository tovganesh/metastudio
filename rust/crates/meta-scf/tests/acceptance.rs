//! What the design asks of the engine (section 5.6), one test for each row of its table.
//!
//! `cargo test --release -p meta-scf --test acceptance -- --ignored`

mod common;

use std::time::Instant;

use common::{Case, dft_fixtures, fixture, fixtures, molecule, rotated, water};
use meta_basis::{AngularKind, BasisSet, Shell};
use meta_ints::{EriEngine, ShellPairs, oracle};
use meta_mol::{Molecule, Need, read_file};
use meta_scf::{
    Functional, GridSpec, JkThresholds, QmEngine, Reference, RunRecord, ScfOptions, Theory,
    gradient, run_scf,
};

fn reference(unrestricted: bool) -> Reference {
    if unrestricted {
        Reference::Unrestricted
    } else {
        Reference::Restricted
    }
}

fn energy(case: &Case, theory: &Theory) -> f64 {
    let (m, b) = (&case.molecule, &case.basis);
    let r = reference(case.unrestricted);
    match run_scf(m, b, theory, r, &ScfOptions::default(), None) {
        Ok(result) => result.energy,
        Err(error) => panic!("{}: {error}", case.name),
    }
}

/// Two-electron integrals agree with the independent version to 1e-12 for every class up to g.
#[test]
#[ignore = "acceptance"]
fn integrals() {
    // Two shells of each angular momentum, so that every class has four centers.
    let shells: Vec<Shell> = (0..10)
        .map(|i| {
            let mut shell = Shell {
                atom: 0,
                l: i / 2,
                center: [2, 3, 5].map(|k| 2.0 * (f64::from(i) * f64::from(k).sqrt()).fract()),
                exps: vec![0.4 + 0.3 * f64::from(i), 3.0],
                coefs: vec![0.7, 0.5],
                offset: 0,
            };
            let norm = oracle::overlap(&shell, &shell, AngularKind::Cartesian)[0].sqrt();
            shell.coefs.iter_mut().for_each(|c| *c /= norm);
            shell
        })
        .collect();
    for kind in [AngularKind::Cartesian, AngularKind::Spherical] {
        let basis = BasisSet::from_shells(shells.clone(), kind);
        let pairs = ShellPairs::new(&basis, 1e-14);
        let mut engine = EriEngine::new(&basis);
        // One pair for each two angular momenta: the last of its class.
        let mut chosen: Vec<u32> = Vec::new();
        for la in 0..5 {
            for lb in 0..=la {
                let of_class = |&i: &u32| {
                    let (a, b) = pairs.pair(i as usize);
                    a != b && (basis.shells()[a].l, basis.shells()[b].l) == (la, lb)
                };
                chosen.extend((0..pairs.len() as u32).rfind(of_class));
            }
        }
        assert_eq!(chosen.len(), 15);
        for &ab in &chosen {
            for &cd in &chosen {
                let (a, b) = pairs.pair(ab as usize);
                let (c, d) = pairs.pair(cd as usize);
                let [sa, sb, sc, sd] = [a, b, c, d].map(|i| &basis.shells()[i]);
                let exact = oracle::eri(sa, sb, sc, sd, kind);
                engine.batch(&pairs, &[(ab, cd)], &mut |_, block| {
                    for (x, y) in block.iter().zip(&exact) {
                        let error = (x - y).abs() / y.abs().max(1.0);
                        let class = [sa.l, sb.l, sc.l, sd.l];
                        assert!(error < 1e-12, "{class:?} {kind:?}: {error:.1e}");
                    }
                });
            }
        }
    }
}

/// Hartree-Fock energies are within 1e-7 hartree of PySCF.
#[test]
#[ignore = "acceptance"]
fn hartree_fock_energies() {
    let cases = fixtures();
    assert!(cases.len() >= 30);
    for case in &cases {
        let error = energy(case, &Theory::HartreeFock) - case.energy;
        assert!(error.abs() < 1e-7, "{}: {error:.1e}", case.name);
    }
}

/// Density functional energies are within 1e-6 hartree of PySCF with the same grid.
#[test]
#[ignore = "acceptance"]
fn density_functional_energies() {
    let cases = dft_fixtures();
    assert_eq!(cases.len(), 50);
    for case in &cases {
        let theory = Theory::Dft {
            functional: case.functional.unwrap(),
            grid: GridSpec {
                prune: false,
                ..GridSpec::FINE
            },
        };
        let error = energy(case, &theory) - case.energy;
        assert!(error.abs() < 1e-6, "{} {theory:?}: {error:.1e}", case.name);
    }
}

/// Gradients are within 1e-6 hartree/bohr of finite differences of the energy, with open shells
/// and with d and f functions.
#[test]
#[ignore = "acceptance"]
fn gradients() {
    let hydroxyl = molecule(&[("O", [0.0; 3]), ("H", [0.3, -0.4, 1.76])], 0, 2);
    let b3lyp = Theory::Dft {
        functional: Functional::B3lypVwn5,
        grid: GridSpec::DEFAULT,
    };
    for (m, basis, theory) in [
        (rotated(&water()), "6-31G*", Theory::HartreeFock),
        (rotated(&water()), "def2-TZVP", Theory::HartreeFock),
        (hydroxyl.clone(), "6-31G*", Theory::HartreeFock),
        (rotated(&water()), "6-31G*", b3lyp),
        (hydroxyl, "6-31G*", b3lyp),
    ] {
        const STEP: f64 = 1e-3;
        let r = reference(m.multiplicity() != 1);
        let options = ScfOptions {
            energy_tol: 1e-11,
            gradient_tol: 1e-9,
            thresholds: JkThresholds {
                coulomb: 1e-14,
                exchange: 1e-14,
            },
            ..ScfOptions::default()
        };
        let b = BasisSet::load(basis, &m, None).unwrap();
        let result = run_scf(&m, &b, &theory, r, &options, None).unwrap();
        let exact = gradient(&m, &b, &theory, &result).unwrap();
        let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
        for (atom, row) in exact.iter().enumerate() {
            for axis in 0..3 {
                let moved = |by: f64| {
                    let mut positions = positions.clone();
                    positions[atom][axis] += by;
                    let m = m.with_positions(&positions).unwrap();
                    let result = run_scf(&m, &b.at(&m), &theory, r, &options, None);
                    result.unwrap().energy
                };
                let slope = (moved(STEP) - moved(-STEP)) / (2.0 * STEP);
                let error = (row[axis] - slope).abs();
                assert!(
                    error < 1e-6,
                    "{basis} {theory:?} {atom} {axis}: {error:.1e}"
                );
            }
        }
    }
}

/// Moving a molecule leaves the energy alone; turning it changes a functional's by no more than
/// the error of the grid.
#[test]
#[ignore = "acceptance"]
fn invariance() {
    let moved = |m: &Molecule| {
        let far = |a: &meta_mol::Atom| [0, 1, 2].map(|k| a.position[k] + [12.3, -7.7, 31.1][k]);
        let positions: Vec<[f64; 3]> = m.atoms().iter().map(far).collect();
        m.with_positions(&positions).unwrap()
    };
    let pbe = Theory::Dft {
        functional: Functional::Pbe,
        grid: GridSpec::DEFAULT,
    };
    for (theory, turning) in [(Theory::HartreeFock, 1e-8), (pbe, 2e-5)] {
        let engine = QmEngine::new(theory, "cc-pVTZ");
        let energy = |m: &Molecule| engine.run(m, Need::Energy).unwrap().energy;
        let here = energy(&water());
        let shift = (energy(&moved(&water())) - here).abs();
        assert!(shift < 1e-8, "{theory:?} moved: {shift:.1e}");
        let turn = (energy(&rotated(&water())) - here).abs();
        assert!(turn < turning, "{theory:?} turned: {turn:.1e}");
    }
}

/// α-tocopherol with Hartree-Fock/6-31G* takes at most 3 times as long as PySCF did, with as many
/// threads. The time only means something on the computer that `timing.json` names.
#[test]
#[ignore = "acceptance"]
fn speed() {
    let timing = fixture("timing.json");
    let number = |key: &str| timing[key].as_f64().unwrap();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../metastudio/benchmarks/molecules/alpha-tocopherol.sdf"
    );
    let m = read_file(path.as_ref(), None, 1).unwrap();
    let threads = rayon::ThreadPoolBuilder::new()
        .num_threads(number("threads") as usize)
        .build()
        .unwrap();
    let start = Instant::now();
    let record: RunRecord = threads.install(|| {
        let engine = QmEngine::new(Theory::HartreeFock, "6-31G*");
        engine.run(&m, Need::Energy).unwrap()
    });
    let seconds = start.elapsed().as_secs_f64();
    assert_eq!(record.functions as f64, number("functions"));
    let error = record.energy - number("energy");
    assert!(error.abs() < 1e-6, "{error:.1e}");
    let ratio = seconds / number("scf_seconds");
    println!("{seconds:.1} s, {ratio:.2} times PySCF");
    assert!(ratio < 3.0, "{seconds:.1} s, {ratio:.2} times PySCF");
}
