//! What the design asks of the molecular tailoring approach, for the benchmark molecules that take
//! minutes. `tools/mta-benchmark.py` compares all of them, and times them.

mod common;

use std::ops::ControlFlow;
use std::path::PathBuf;

use common::*;
use meta_mol::{BOHR_IN_ANGSTROM, EnergyModel, Molecule, Need, read_file};
use meta_mta::MtaOptions;
use meta_opt::{OptOptions, Progress, optimize};
use meta_scf::{QmEngine, Theory};

const MILLIHARTREE: f64 = 1e-3;

/// A geometry all comparisons share, by its path without the ending.
fn fixed(name: &str) -> Molecule {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../metastudio/benchmarks/molecules")
        .join(format!("{name}.xyz"));
    let m = read_file(&path, None, 1).unwrap();
    m.with_connectivity().unwrap()
}

fn differences(a: &[[f64; 3]], b: &[[f64; 3]]) -> Vec<f64> {
    assert_eq!(a.len(), b.len());
    let pairs = a.as_flattened().iter().zip(b.as_flattened());
    pairs.map(|(x, y)| (x - y).abs()).collect()
}

fn largest(values: &[f64]) -> f64 {
    values.iter().copied().fold(0.0, f64::max)
}

fn rms(values: &[f64]) -> f64 {
    (values.iter().map(|x| x * x).sum::<f64>() / values.len() as f64).sqrt()
}

#[test]
#[ignore = "slow"]
fn one_fragment_equals_the_full_calculation() {
    let m = fixed("optimized/folic-acid");
    // No atom is this far from another.
    let model = automatic(100.0, MtaOptions::default(), tight_hartree_fock());
    let found = model.run(&m, Need::Gradient).unwrap();
    assert_eq!(found.fragments.len(), 1);
    let full = tight_engine().run(&m, Need::Gradient).unwrap();
    assert!((found.energy - full.energy).abs() < 1e-9);
    let errors = differences(&found.gradient.unwrap(), &full.gradient.unwrap());
    assert!(largest(&errors) < 1e-8, "{:.1e}", largest(&errors));
}

/// For both atoms of a bond that is cut, where the caps matter most.
#[test]
#[ignore = "slow"]
fn gradient_is_the_derivative_of_the_energy() {
    let m = fixed("optimized/folic-acid");
    let model = automatic(3.0, MtaOptions::default(), tight_hartree_fock());
    let record = model.run(&m, Need::Gradient).unwrap();
    assert!(record.fragments.len() > 1);
    let cap = record.terms.iter().flat_map(|term| &term.caps).next();
    let gradient = record.gradient.unwrap();
    let start = positions(&m);
    let step = 5e-4;
    for atom in cap.unwrap().map(|number| number - 1) {
        for k in 0..3 {
            let energy = |by: f64| {
                let mut moved = start.clone();
                moved[atom][k] += by;
                let moved = m.with_positions(&moved).unwrap();
                let record = model.run(&moved, Need::Energy).unwrap();
                assert_eq!(record.fragments.len(), 2);
                record.energy
            };
            let numeric = (energy(step) - energy(-step)) / (2.0 * step);
            let error = (gradient[atom][k] - numeric).abs();
            assert!(error < 1e-6, "atom {}: {error:.1e}", atom + 1);
        }
    }
}

/// Errors in energy, in millihartree, and in the gradient (rms) at 3 and 5 Å.
fn errors(m: &Molecule) -> [(f64, f64); 2] {
    let full = QmEngine::new(Theory::HartreeFock, "STO-3G");
    let full = full.run(m, Need::Gradient).unwrap();
    let expected = full.gradient.unwrap();
    [3.0, 5.0].map(|goodness| {
        let model = automatic(goodness, MtaOptions::default(), hartree_fock());
        let record = model.run(m, Need::Gradient).unwrap();
        assert!(record.fragments.len() > 1);
        let gradient = rms(&differences(&record.gradient.unwrap(), &expected));
        let energy = (record.energy - full.energy).abs() / MILLIHARTREE;
        println!("{goodness} Å: {energy:.3} millihartree, gradient {gradient:.1e}");
        (energy, gradient)
    })
}

#[test]
#[ignore = "slow"]
fn errors_follow_the_published_trend() {
    let folic_acid = errors(&fixed("optimized/folic-acid"));
    let extended = errors(&capped_glycines(10, -180.0, 180.0));
    let helix = errors(&capped_glycines(10, -57.0, -47.0));
    for [low, high] in [folic_acid, extended, helix] {
        assert!(high.0 < low.0 && high.1 < low.1);
    }
    assert!(folic_acid[1].0 < 0.1);
    // Extended molecules reach about a millihartree, and compact ones need more.
    assert!(extended[1].0 < 1.0);
    assert!(helix[0].0 > 5.0 * extended[0].0);
}

/// From a stretched minimum, to save time. `BENCHMARKS.md` has the whole way.
#[test]
#[ignore = "slow"]
fn fragments_lead_to_the_same_minimum() {
    let m = fixed("optimized/alpha-tocopherol");
    let start: Vec<[f64; 3]> = positions(&m).iter().map(|p| p.map(|x| 1.01 * x)).collect();
    let start = m.with_positions(&start).unwrap();
    let full = QmEngine::new(Theory::HartreeFock, "STO-3G").reusing_density();
    let model = automatic(4.0, MtaOptions::default(), hartree_fock());
    let search = |model: &dyn EnergyModel| {
        let watch = &mut |_: &Progress| ControlFlow::Continue(());
        optimize(&start, model, &OptOptions::default(), Vec::new(), watch).unwrap()
    };
    let (full, found) = (search(&full), search(&model));
    println!("{} and {} steps", full.steps, found.steps);
    assert!(model.fragments().unwrap().mains().len() > 1);
    let length = |m: &Molecule, i: usize, j: usize| {
        let [a, b] = [i, j].map(|k| m.atoms()[k].position);
        let square: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
        square.sqrt() * BOHR_IN_ANGSTROM
    };
    assert!(m.bonds().len() > 80);
    for bond in m.bonds() {
        let [a, b] = [&full, &found].map(|r| length(&r.molecule, bond.i, bond.j));
        assert!((a - b).abs() < 1e-3, "{} {}: {a} {b}", bond.i, bond.j);
    }
}
