//! Fragments along a path and in optimizations.

mod common;

use std::ops::ControlFlow;

use common::*;
use meta_mol::{BOHR_IN_ANGSTROM, EnergyModel, Molecule, Need};
use meta_mta::{FragmentLimits, MtaModel, MtaOptions, SphereFragmenter};
use meta_opt::{Header, OptOptions, Optimized, Progress, Step, optimize, optimize_with_history};
use meta_scf::{QmEngine, Theory};

#[test]
fn fragments_change_only_when_they_must() {
    // From an extended chain to a helix.
    let turn = |k: u32| {
        let part = f64::from(k) / 40.0;
        capped_glycines(6, -180.0 + 123.0 * part, 180.0 - 227.0 * part)
    };
    let request = 3.5;
    let model = automatic(request, MtaOptions::default(), pairs(8.0));
    let start = turn(0);
    let (mut same, mut changed) = (0, 0);
    let mut surface = model.evaluate(&start, Need::Energy).unwrap().surface;
    for k in 1..=40 {
        // With the bonds of the start, as in an optimization.
        let m = start.with_positions(&positions(&turn(k))).unwrap();
        let before = model.fragments().unwrap();
        let now = model.evaluate(&m, Need::Energy).unwrap().surface;
        let after = model.fragments().unwrap();
        assert_eq!(now, after.id());
        let meets = |set: &meta_mta::FragmentSet| {
            set.goodness(&m).lowest * BOHR_IN_ANGSTROM >= request && !set.has_clash(&m)
        };
        assert!(meets(&after), "step {k}");
        if meets(&before) {
            assert_eq!(now, surface, "step {k}");
            same += 1;
        } else {
            assert_ne!(now, surface, "step {k}");
            changed += 1;
        }
        surface = now;
    }
    assert!(same > 10 && changed > 0, "{same} {changed}");
}

fn distance(m: &Molecule, i: usize, j: usize) -> f64 {
    let [a, b] = [i, j].map(|k| m.atoms()[k].position);
    let square: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
    square.sqrt() * BOHR_IN_ANGSTROM
}

fn search(m: &Molecule, model: &dyn EnergyModel, earlier: Vec<Step>) -> (Optimized, Vec<Step>) {
    let mut steps = earlier.clone();
    let result = optimize(m, model, &OptOptions::default(), earlier, &mut |progress| {
        steps.push(progress.step.clone());
        ControlFlow::Continue(())
    });
    (result.unwrap(), steps)
}

#[test]
fn same_minimum_as_in_full() {
    let m = alkane(6, true);
    let engine = QmEngine::new(Theory::HartreeFock, "STO-3G").reusing_density();
    let (full, _) = search(&m, &engine, Vec::new());
    let limits = FragmentLimits {
        goodness: 3.0 / BOHR_IN_ANGSTROM,
        most_atoms: Some(16),
    };
    let fragmenter = Box::new(SphereFragmenter);
    let model = MtaModel::new(fragmenter, limits, MtaOptions::default(), hartree_fock());
    let (found, _) = search(&m, &model, Vec::new());
    assert_eq!(model.fragments().unwrap().mains().len(), 2);
    for bond in m.bonds() {
        let [a, b] = [&full, &found].map(|r| distance(&r.molecule, bond.i, bond.j));
        assert!((a - b).abs() < 1e-3, "{} {}: {a} {b}", bond.i, bond.j);
    }
    assert!((found.energy - full.energy).abs() < 1e-3);
}

/// Stretched hexane, which contracts until its first fragments no longer meet the request.
fn stretched() -> (Molecule, impl Fn() -> MtaModel) {
    let m = alkane(6, true);
    let longer: Vec<[f64; 3]> = positions(&m).iter().map(|p| p.map(|x| 1.06 * x)).collect();
    let m = m.with_positions(&longer).unwrap();
    let probe = automatic(2.6, MtaOptions::default(), pairs(8.0));
    probe.run(&m, Need::Energy).unwrap();
    let reached = probe.fragments().unwrap().goodness(&m).lowest * BOHR_IN_ANGSTROM;
    let model = move || automatic(reached - 0.02, MtaOptions::default(), hartree_fock());
    (m, model)
}

#[test]
fn resumed_run_keeps_its_fragments() {
    let (m, model) = stretched();
    let (through, steps) = search(&m, &model(), Vec::new());
    let surfaces: Vec<u64> = steps.iter().map(|step| step.surface).collect();
    let change = surfaces.windows(2).position(|pair| pair[0] != pair[1]);
    let change = change.expect("the fragments must change once");
    // Just before the change, and just after it.
    for stop in [change + 1, change + 2] {
        let earlier = steps[..stop].to_vec();
        let model = model();
        let places: Vec<_> = earlier.iter().map(|step| step.positions.clone()).collect();
        model.follow(&m, &places).unwrap();
        assert_eq!(model.fragments().unwrap().id(), surfaces[stop - 1]);
        let (resumed, again) = search(&m, &model, earlier);
        let again: Vec<u64> = again.iter().map(|step| step.surface).collect();
        assert_eq!(again, surfaces);
        assert_eq!(resumed.steps, through.steps);
        assert!((resumed.energy - through.energy).abs() < 1e-7);
    }
}

#[test]
fn other_goodness_is_refused() {
    let m = alkane(6, true);
    let path = std::env::temp_dir().join(format!("mta-goodness-{}.jsonl", std::process::id()));
    let run = |goodness: f64, resume: bool| {
        let model = automatic(goodness, MtaOptions::default(), hartree_fock());
        let header = Header::new(&m, &model.label());
        let options = OptOptions {
            max_steps: 1,
            ..OptOptions::default()
        };
        let watch = &mut |_: &Progress| ControlFlow::Continue(());
        let result = optimize_with_history(&m, &model, &header, &options, &path, resume, watch);
        result.unwrap_err().to_string()
    };
    let first = run(3.0, false);
    let same = run(3.0, true);
    let other = run(3.5, true);
    std::fs::remove_file(&path).unwrap();
    assert!(first.contains("1 step") && same == first, "{first} {same}");
    assert!(
        other.contains("it used R-goodness 3 Å, not R-goodness 3.5 Å"),
        "{other}"
    );
}
