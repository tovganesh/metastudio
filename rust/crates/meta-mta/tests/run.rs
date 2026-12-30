//! Order, workers, failures and the record of a run.

mod common;

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use meta_mol::{EnergyModel, Evaluation, ModelError, Molecule, Need};
use meta_mta::{FragmentSet, MakeModel, MtaError, MtaModel, MtaOptions, MtaRecord, TermKind};
use meta_scf::{QmEngine, ReusingEngine, Theory};

fn hexane() -> (Molecule, FragmentSet) {
    let m = alkane(6, true);
    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3, 4], &[3, 4, 5]]);
    (m, set)
}

fn with_workers(workers: usize) -> MtaOptions {
    MtaOptions {
        workers,
        ..MtaOptions::default()
    }
}

fn on_threads<T: Send>(threads: usize, f: impl FnOnce() -> T + Send) -> T {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
    pool.unwrap().install(f)
}

/// What happened to the models, in order: the number of atoms, whether careful, and the threads.
type Log = Arc<Mutex<Vec<(usize, bool, usize)>>>;

/// Fails for molecules of `fails` atoms, or if `careful_too` is false only the usual model does.
struct Logged {
    careful: bool,
    fails: usize,
    careful_too: bool,
    log: Log,
}

impl EnergyModel for Logged {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        let atoms = m.atoms().len();
        let entry = (atoms, self.careful, rayon::current_num_threads());
        self.log.lock().unwrap().push(entry);
        if atoms == self.fails && (self.careful_too || !self.careful) {
            return Err(ModelError {
                message: "no luck".to_string(),
                source: None,
            });
        }
        let mut evaluation = Pairs {
            reach: 6.0,
            only: None,
        }
        .evaluate(m, need)?;
        evaluation.warnings.push("common".to_string());
        if atoms == 14 {
            evaluation.warnings.push("rare".to_string());
        }
        Ok(evaluation)
    }
}

fn logged(fails: usize, careful_too: bool) -> (MakeModel, Log) {
    let log = Log::default();
    let copy = Arc::clone(&log);
    let make = Box::new(move |careful| {
        let log = Arc::clone(&copy);
        Box::new(Logged {
            careful,
            fails,
            careful_too,
            log,
        }) as Box<dyn EnergyModel>
    });
    (make, log)
}

#[test]
fn workers_change_nothing() {
    let (m, set) = hexane();
    let expected = MtaModel::with_fragments(set.clone(), with_workers(1), tight_hartree_fock())
        .run(&m, Need::Gradient)
        .unwrap();
    for workers in [2, 5] {
        let model =
            MtaModel::with_fragments(set.clone(), with_workers(workers), tight_hartree_fock());
        let record = on_threads(5, || model.run(&m, Need::Gradient)).unwrap();
        assert!((record.energy - expected.energy).abs() < 1e-10);
        let atoms = |r: &MtaRecord| r.terms.iter().map(|t| t.atoms.clone()).collect::<Vec<_>>();
        assert_eq!(atoms(&record), atoms(&expected));

        let (make, log) = logged(0, true);
        let model = MtaModel::with_fragments(set.clone(), with_workers(workers), make);
        on_threads(5, || model.run(&m, Need::Energy)).unwrap();
        let mut log = log.lock().unwrap().clone();
        // Hexane has 14, 11 and 11 atoms in its fragments and 8 in each overlap, with caps.
        assert_eq!(log.len(), 5);
        let threads: usize = if workers == 2 { 3 } else { 1 };
        assert!(log.iter().all(|&(.., t)| t == threads || t == 5 / workers));
        log.sort_unstable();
        let sizes: Vec<usize> = log.iter().map(|entry| entry.0).collect();
        assert_eq!(sizes, [8, 8, 11, 11, 14]);
    }
    let too_many = MtaModel::with_fragments(set, with_workers(4), pairs(6.0));
    let refused = on_threads(3, || too_many.run(&m, Need::Energy));
    assert_eq!(
        refused,
        Err(MtaError::Workers {
            workers: 4,
            threads: 3
        })
    );
}

#[test]
fn the_largest_starts_first() {
    let (m, set) = hexane();
    let (make, log) = logged(0, true);
    let model = MtaModel::with_fragments(set, with_workers(1), make);
    on_threads(3, || model.run(&m, Need::Energy)).unwrap();
    let expected = [14, 11, 11, 8, 8].map(|atoms| (atoms, false, 3));
    assert_eq!(*log.lock().unwrap(), expected);
}

#[test]
fn a_failed_term_is_tried_again() {
    let (m, set) = hexane();
    let (make, log) = logged(14, false);
    let model = MtaModel::with_fragments(set.clone(), with_workers(1), make);
    let record = model.run(&m, Need::Energy).unwrap();
    assert_eq!(
        log.lock().unwrap()[..2]
            .iter()
            .map(|e| (e.0, e.1))
            .collect::<Vec<_>>(),
        [(14, false), (14, true)]
    );
    let repeated: Vec<bool> = record.terms.iter().map(|t| t.repeated).collect();
    assert_eq!(repeated.iter().filter(|r| **r).count(), 1);
    let expected = MtaModel::with_fragments(set, with_workers(1), pairs(6.0));
    let expected = expected.run(&m, Need::Energy).unwrap();
    assert!((record.energy - expected.energy).abs() < 1e-14);

    // The careful model stays for the next geometry.
    log.lock().unwrap().clear();
    model.run(&m, Need::Energy).unwrap();
    assert_eq!(log.lock().unwrap().len(), 5);
}

#[test]
fn a_term_that_keeps_failing_is_named() {
    let (m, set) = hexane();
    for workers in [1, 2] {
        let (make, log) = logged(14, true);
        let model = MtaModel::with_fragments(set.clone(), with_workers(workers), make);
        let error = on_threads(2, || model.run(&m, Need::Energy)).unwrap_err();
        let MtaError::Term { atoms, reason, .. } = &error else {
            panic!("{error}")
        };
        assert!(atoms[..4] == [1, 2, 3, 4] && reason == "no luck");
        let text = error.to_string();
        assert!(
            text.contains("atoms 2-5, 9-16") && text.contains("no luck"),
            "{text}"
        );
        if workers == 1 {
            assert_eq!(log.lock().unwrap().len(), 2);
        }
    }
}

/// A model that returns nonsense has failed.
#[test]
fn numbers_that_are_not_finite_are_failures() {
    struct Broken;
    impl EnergyModel for Broken {
        fn evaluate(&self, m: &Molecule, _: Need) -> Result<Evaluation, ModelError> {
            Ok(Evaluation {
                energy: 1.0,
                gradient: Some(vec![[f64::NAN; 3]; m.atoms().len()]),
                warnings: Vec::new(),
                surface: 0,
            })
        }
    }
    let (m, set) = hexane();
    let model = MtaModel::with_fragments(set, with_workers(1), Box::new(|_| Box::new(Broken)));
    assert!(model.run(&m, Need::Energy).is_ok());
    let error = model.run(&m, Need::Gradient).unwrap_err().to_string();
    assert!(error.contains("finite"), "{error}");
}

#[test]
fn densities_are_reused_per_term() {
    struct Counting(ReusingEngine, Arc<AtomicUsize>);
    impl EnergyModel for Counting {
        fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
            let record = self.0.run(m, need).map_err(|e| ModelError {
                message: e.to_string(),
                source: None,
            })?;
            self.1.fetch_add(record.iterations, Ordering::Relaxed);
            Ok(Evaluation {
                energy: record.energy,
                gradient: record.gradient,
                warnings: record.warnings,
                surface: 0,
            })
        }
    }
    let (m, set) = hexane();
    let iterations = Arc::new(AtomicUsize::new(0));
    let copy = Arc::clone(&iterations);
    let make = Box::new(move |_| {
        let engine = QmEngine::new(Theory::HartreeFock, "STO-3G").reusing_density();
        Box::new(Counting(engine, Arc::clone(&copy))) as Box<dyn EnergyModel>
    });
    let model = MtaModel::with_fragments(set, with_workers(1), make);
    let first = model.run(&m, Need::Energy).unwrap();
    let from_nothing = iterations.swap(0, Ordering::Relaxed);
    let again = model.run(&m, Need::Energy).unwrap();
    // With the final density at hand each term needs hardly more than a check.
    let from_density = iterations.load(Ordering::Relaxed);
    assert!(
        2 * from_density < from_nothing,
        "{from_density} {from_nothing}"
    );
    assert!((first.energy - again.energy).abs() < 1e-7);
}

#[test]
fn the_record_is_complete() {
    let (m, set) = hexane();
    let (make, _) = logged(0, true);
    let options = MtaOptions {
        model: "pairs".to_string(),
        ..with_workers(1)
    };
    let model = MtaModel::with_fragments(set.clone(), options, make);
    let record = model.run(&m, Need::Gradient).unwrap();
    let sum: f64 = record
        .terms
        .iter()
        .map(|t| f64::from(t.coefficient) * t.energy)
        .sum();
    assert!((sum - record.energy).abs() < 1e-12);
    assert_eq!(
        (record.model.as_str(), record.requested_goodness_angstrom),
        ("pairs", None)
    );
    assert_eq!(record.fragments[0], [1, 2, 3, 7, 8, 9, 10, 11, 12, 19]);
    let kinds = |kind| record.terms.iter().filter(|t| t.kind == kind).count();
    assert_eq!(
        (kinds(TermKind::Fragment), kinds(TermKind::Overlap)),
        (3, 2)
    );
    // Of 20 atoms, the 7 at each end and the 3 inside the first fragment only see part.
    let apart = |i: usize, j: usize| {
        !record
            .terms
            .iter()
            .any(|t| t.atoms.contains(&i) && t.atoms.contains(&j))
    };
    let count = (1..=20)
        .flat_map(|j| (1..j).map(move |i| (i, j)))
        .filter(|&(i, j)| apart(i, j))
        .count();
    assert!((record.pairs_apart - count as f64 / 190.0).abs() < 1e-12 && count > 0);
    let text = record.warnings.join("\n");
    assert!(text.contains("R-goodness"), "{text}");
    assert!(text.contains("5 of 5 terms: common"), "{text}");
    assert!(
        text.contains(": rare") && text.contains("\nterm "),
        "{text}"
    );

    let json = serde_json::to_string(&record).unwrap();
    assert_eq!(serde_json::from_str::<MtaRecord>(&json).unwrap(), record);
}

#[test]
fn a_run_can_be_watched_and_stopped() {
    let (m, set) = hexane();
    for workers in [1, 2] {
        let (make, log) = logged(0, true);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let copy = Arc::clone(&seen);
        let present = std::thread::current().id();
        let model = MtaModel::with_fragments(set.clone(), with_workers(workers), make).watched_by(
            Box::new(move |news| {
                // On the thread that asked, as Python needs it.
                assert_eq!(std::thread::current().id(), present);
                assert_eq!((news.of, news.term.atoms.is_empty()), (5, false));
                copy.lock().unwrap().push(news.done);
                if news.done == 2 {
                    ControlFlow::Break("enough".to_string())
                } else {
                    ControlFlow::Continue(())
                }
            }),
        );
        let error = model.run(&m, Need::Energy).unwrap_err();
        assert_eq!(
            error,
            MtaError::Stopped {
                reason: "enough".to_string()
            }
        );
        assert_eq!(*seen.lock().unwrap(), [1, 2]);
        if workers == 1 {
            assert_eq!(log.lock().unwrap().len(), 2);
        }
    }
}

#[test]
fn fragments_of_another_molecule_are_refused() {
    let (_, set) = hexane();
    for m in [alkane(5, true), alkane(7, true)] {
        let model = MtaModel::with_fragments(set.clone(), with_workers(1), pairs(6.0));
        assert_eq!(model.run(&m, Need::Energy), Err(MtaError::OtherMolecule));
    }
}

/// Other workers finish what they are at, but start nothing new.
#[test]
fn nothing_starts_after_the_end() {
    let m = alkane(10, true);
    let mains: Vec<[usize; 3]> = (0..8).map(|k| [k, k + 1, k + 2]).collect();
    let mains: Vec<&[usize]> = mains.iter().map(|main| &main[..]).collect();
    let set = by_hand(&m, &mains);
    assert_eq!(set.terms().len(), 15);
    // With their caps all fragments have 11 atoms, so the first ones fail.
    for (fails, breaks) in [(11, false), (0, true)] {
        let (make, log) = logged(fails, true);
        let slow: MakeModel = Box::new(move |careful| Box::new(Slow(make(careful))));
        let model = MtaModel::with_fragments(set.clone(), with_workers(2), slow).watched_by(
            Box::new(move |_| {
                if breaks {
                    ControlFlow::Break("enough".to_string())
                } else {
                    ControlFlow::Continue(())
                }
            }),
        );
        on_threads(2, || model.run(&m, Need::Energy)).unwrap_err();
        let started = log.lock().unwrap().len();
        assert!(started < 10, "{started}");
    }
}

/// Takes long enough for the other worker to notice.
struct Slow(Box<dyn EnergyModel>);

impl EnergyModel for Slow {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        std::thread::sleep(std::time::Duration::from_millis(20));
        self.0.evaluate(m, need)
    }
}
