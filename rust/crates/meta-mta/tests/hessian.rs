//! Second derivatives, of whole molecules and from fragments.

mod common;

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use meta_mol::{
    Atom, BOHR_IN_ANGSTROM, Element, EnergyModel, Evaluation, ModelError, Molecule, Need,
};
use meta_mta::{MakeModel, MtaError, MtaModel, MtaOptions, SecondDerivatives, hessian};
use meta_scf::{QmEngine, Theory};

fn go_on(_: usize, _: usize) -> ControlFlow<String> {
    ControlFlow::Continue(())
}

fn full(m: &Molecule, model: &dyn EnergyModel) -> SecondDerivatives {
    hessian(m, model, &mut go_on).unwrap()
}

fn from_fragments(m: &Molecule, model: &MtaModel) -> SecondDerivatives {
    model.hessian(m, &mut go_on).unwrap()
}

fn largest_difference(a: &SecondDerivatives, b: &SecondDerivatives) -> f64 {
    let (a, b) = (&a.matrix, &b.matrix);
    assert_eq!((a.nrows(), a.ncols()), (b.nrows(), b.ncols()));
    let pairs = (0..a.ncols()).flat_map(|j| (0..a.nrows()).map(move |i| (i, j)));
    pairs.fold(0.0, |most, at| {
        let difference = (a[at] - b[at]).abs();
        assert!(difference.is_finite());
        most.max(difference)
    })
}

fn result(energy: f64, gradient: Vec<[f64; 3]>) -> Evaluation {
    Evaluation {
        energy,
        gradient: Some(gradient),
        warnings: Vec::new(),
        surface: 0,
    }
}

/// A model made of a function of the molecule.
struct Custom<F>(F);

impl<F> EnergyModel for Custom<F>
where
    F: Fn(&Molecule) -> Result<Evaluation, ModelError> + Send + Sync,
{
    fn evaluate(&self, m: &Molecule, _: Need) -> Result<Evaluation, ModelError> {
        (self.0)(m)
    }
}

/// The strength of the spring between two atoms.
fn strength(i: usize, j: usize) -> f64 {
    0.1 * (i + j) as f64 + 0.03 * (i * j) as f64
}

/// Springs without a length of their own, so that the energy is exactly quadratic.
fn springs(m: &Molecule) -> Result<Evaluation, ModelError> {
    let p = positions(m);
    let (mut energy, mut gradient) = (0.0, vec![[0.0; 3]; p.len()]);
    for j in 0..p.len() {
        for i in 0..j {
            for k in 0..3 {
                let apart = p[i][k] - p[j][k];
                energy += 0.5 * strength(i, j) * apart * apart;
                gradient[i][k] += strength(i, j) * apart;
                gradient[j][k] -= strength(i, j) * apart;
            }
        }
    }
    Ok(result(energy, gradient))
}

#[test]
fn harmonic_springs_are_exact() {
    let m = capped_glycines(0, 0.0, 0.0);
    let found = full(&m, &Custom(springs));
    assert!(found.warnings.is_empty());
    assert!(found.asymmetry < 1e-9);
    let n = m.atoms().len();
    assert_eq!(found.matrix.nrows(), 3 * n);
    for (row, column) in (0..3 * n).flat_map(|i| (0..3 * n).map(move |j| (i, j))) {
        let (i, j) = (row / 3, column / 3);
        let expected = if row % 3 != column % 3 {
            0.0
        } else if i == j {
            (0..n).filter(|&k| k != i).map(|k| strength(i, k)).sum()
        } else {
            -strength(i, j)
        };
        assert!((found.matrix[(row, column)] - expected).abs() < 1e-9);
        assert_eq!(found.matrix[(row, column)], found.matrix[(column, row)]);
    }
}

#[test]
fn water_matches_pyscf() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/hessian.json")).unwrap();
    let case = &data["cases"][0];
    let atoms = case["symbols"].as_array().unwrap().iter();
    let atoms = atoms.zip(case["positions"].as_array().unwrap());
    let atoms = atoms.map(|(symbol, p)| Atom {
        element: Element::from_symbol(symbol.as_str().unwrap()).unwrap(),
        position: [0, 1, 2].map(|k| p[k].as_f64().unwrap()),
    });
    let m = Molecule::new(atoms.collect(), 0, 1).unwrap();
    let engine = QmEngine {
        options: tight_engine().options,
        ..QmEngine::new(Theory::HartreeFock, "6-31G*")
    };
    let found = full(&m, &engine.reusing_density());
    assert!(found.warnings.is_empty());
    for i in 0..9 {
        for j in 0..9 {
            let expected = case["hessian"][i][j].as_f64().unwrap();
            let error = (found.matrix[(i, j)] - expected).abs();
            assert!(error < 1e-4, "{i} {j}: {error:.1e}");
        }
    }
}

/// Differences of the gradient of the whole sum must give the same as those of each term.
#[test]
fn fragments_give_the_derivative_of_the_total_gradient() {
    let butane = alkane(4, true);
    let two: &[&[usize]] = &[&[0, 1, 2], &[1, 2, 3]];
    let peptide = capped_glycines(2, -57.0, -47.0);
    let three: &[&[usize]] = &[&[0, 1, 6, 8], &[6, 8, 11, 13], &[11, 13, 15, 18, 20, 22]];
    // Charged ends far from each other, with a correction.
    let charged = zwitterion(5, -180.0, 180.0);
    let default = MtaOptions::default;
    let models = [
        (
            &butane,
            MtaModel::with_fragments(by_hand(&butane, two), default(), pairs(6.0)),
        ),
        (
            &peptide,
            MtaModel::with_fragments(by_hand(&peptide, three), default(), pairs(6.0)),
        ),
        (&charged, automatic(2.5, default(), pairs(6.0))),
    ];
    for (m, model) in &models {
        let record = model.run(m, Need::Energy).unwrap();
        assert!(record.terms.iter().any(|term| !term.caps.is_empty()));
        assert_eq!(record.charge_corrections > 0, std::ptr::eq(*m, &charged));
        let (found, expected) = (from_fragments(m, model), full(m, model));
        let error = largest_difference(&found, &expected);
        assert!(error < 1e-9, "{error:.1e}");
        assert!(found.warnings.is_empty());
    }
}

#[test]
#[ignore = "slow"]
fn fragments_give_the_derivative_with_hartree_fock() {
    let m = alkane(4, true);
    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3]]);
    let model = MtaModel::with_fragments(set, MtaOptions::default(), tight_hartree_fock());
    let error = largest_difference(&from_fragments(&m, &model), &full(&m, &model));
    assert!(error < 1e-5, "{error:.1e}");
}

#[test]
fn published_gradient_is_differentiated_as_it_is() {
    let m = alkane(4, true);
    let options = MtaOptions {
        published_gradient: true,
        ..MtaOptions::default()
    };
    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3]]);
    let model = MtaModel::with_fragments(set.clone(), options, pairs(6.0));
    let (found, expected) = (from_fragments(&m, &model), full(&m, &model));
    assert!(largest_difference(&found, &expected) < 1e-9);
    let exact = MtaModel::with_fragments(set, MtaOptions::default(), pairs(6.0));
    assert!(largest_difference(&found, &from_fragments(&m, &exact)) > 1e-4);
}

/// Counts calculations of the pair potential.
fn counted(count: &Arc<AtomicUsize>) -> MakeModel {
    let count = Arc::clone(count);
    Box::new(move |_| {
        let count = Arc::clone(&count);
        Box::new(Custom(move |m: &Molecule| {
            count.fetch_add(1, Ordering::Relaxed);
            let model = Pairs {
                reach: 6.0,
                only: None,
            };
            model.evaluate(m, Need::Gradient)
        }))
    })
}

#[test]
fn each_term_moves_only_what_it_depends_on() {
    let m = alkane(4, true);
    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3]]);
    let count = Arc::new(AtomicUsize::new(0));
    let model = MtaModel::with_fragments(set, MtaOptions::default(), counted(&count));
    let terms = model.run(&m, Need::Energy).unwrap().terms;
    let each: Vec<usize> = terms.iter().map(|t| t.atoms.len() + t.caps.len()).collect();
    let expected = 6 * each.iter().sum::<usize>();
    count.store(0, Ordering::Relaxed);
    let mut news = Vec::new();
    let found = model.hessian(&m, &mut |done, of| {
        news.push((done, of));
        ControlFlow::Continue(())
    });
    assert_eq!(count.load(Ordering::Relaxed), expected);
    assert!(news.is_sorted() && news.iter().all(|&(_, of)| of == expected));
    assert_eq!(news.last(), Some(&(expected, expected)));

    let options = MtaOptions {
        workers: 2,
        ..MtaOptions::default()
    };
    let set = model.fragments().unwrap();
    let parallel = MtaModel::with_fragments(set, options, pairs(6.0));
    assert_eq!(from_fragments(&m, &parallel), found.unwrap());
}

#[test]
fn can_be_stopped() {
    let m = alkane(4, true);
    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3]]);
    let model = MtaModel::with_fragments(set, MtaOptions::default(), pairs(6.0));
    let stopped = Err(MtaError::Stopped {
        reason: "enough".to_string(),
    });
    let mut calls = 0;
    let mut watch = |_, _| {
        calls += 1;
        if calls % 3 == 0 {
            ControlFlow::Break("enough".to_string())
        } else {
            ControlFlow::Continue(())
        }
    };
    assert_eq!(model.hessian(&m, &mut watch), stopped);
    assert_eq!(hessian(&m, &model, &mut watch), stopped);
    assert_eq!(calls, 6);
}

#[test]
fn asymmetry_is_a_warning() {
    // A force that is not the derivative of an energy.
    let swirl = |m: &Molecule| {
        let p = positions(m);
        let gradient = p.iter().map(|[x, y, _]| [0.01 * y, -0.01 * x, 0.0]);
        Ok(result(0.0, gradient.collect()))
    };
    let found = full(&alkane(1, true), &Custom(swirl));
    assert!((found.asymmetry - 0.02).abs() < 1e-9);
    assert_eq!(found.warnings.len(), 1);
    assert!(found.warnings[0].contains("2.0e-2"), "{found:?}");
    assert!(found.matrix[(0, 1)].abs() < 1e-9);
}

#[test]
fn warnings_of_the_model_appear_once() {
    let noisy = |m: &Molecule| {
        let mut found = springs(m)?;
        found.warnings.push("take care".to_string());
        Ok(found)
    };
    assert_eq!(
        full(&alkane(2, true), &Custom(noisy)).warnings,
        ["take care"]
    );
}

#[test]
fn failures_say_what_was_moved() {
    let m = alkane(4, true);
    let start = positions(&m);
    let fails = move |m: &Molecule| {
        // Only when the second atom has moved along y.
        if positions(m)
            .iter()
            .any(|p| p[0] == start[1][0] && p[1] != 0.0 && p[1].abs() < 0.1)
        {
            return Err(ModelError {
                message: "no luck".to_string(),
                source: None,
            });
        }
        springs(m)
    };
    let error = hessian(&m, &Custom(fails.clone()), &mut go_on).unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains("atom 2 moved") && text.contains("no luck"),
        "{text}"
    );

    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3]]);
    let careful = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&careful);
    let make: MakeModel = Box::new(move |again| {
        seen.lock().unwrap().push(again);
        Box::new(Custom(fails.clone()))
    });
    let model = MtaModel::with_fragments(set, MtaOptions::default(), make);
    let error = model.hessian(&m, &mut go_on).unwrap_err();
    assert!(matches!(error, MtaError::Term { .. }));
    let text = error.to_string();
    assert!(
        text.contains("atom 2 moved") && text.contains("no luck"),
        "{text}"
    );
    // It was tried once more with careful settings.
    assert_eq!(
        careful
            .lock()
            .unwrap()
            .iter()
            .filter(|&&again| again)
            .count(),
        1
    );
}

/// Differences between two energy surfaces mean nothing.
#[test]
fn a_change_of_surface_is_refused() {
    let next = AtomicU64::new(0);
    let restless = move |m: &Molecule| {
        let mut found = springs(m)?;
        found.surface = next.fetch_add(1, Ordering::Relaxed);
        Ok(found)
    };
    let error = hessian(&alkane(1, true), &Custom(restless), &mut go_on).unwrap_err();
    assert_eq!(error, MtaError::SurfaceChanged);
}

/// The fragments are those of the geometry, also where the request is only just met.
#[test]
fn fragments_stay_while_atoms_move() {
    let m = alkane(10, true);
    let probe = automatic(3.0, MtaOptions::default(), pairs(4.0));
    probe.run(&m, Need::Energy).unwrap();
    let set = probe.fragments().unwrap();
    let reached = set.goodness(&m).lowest * BOHR_IN_ANGSTROM;
    let model = automatic(reached - 1e-6, MtaOptions::default(), pairs(4.0));
    let found = from_fragments(&m, &model);
    let before = model.fragments().unwrap();
    model.run(&m, Need::Energy).unwrap();
    assert_eq!(model.fragments().unwrap().id(), before.id());
    let given = MtaModel::with_fragments(before, MtaOptions::default(), pairs(4.0));
    assert!(largest_difference(&found, &from_fragments(&m, &given)) < 1e-12);
}
