//! The optimizer against geomeTRIC, from the same starts with the same limits.

use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use meta_mol::{Atom, BOHR_IN_ANGSTROM, Element, Molecule};
use meta_opt::{OptOptions, Progress, optimize};
use meta_scf::{QmEngine, Theory};
use serde::Deserialize;

/// Kept out of the total, because geomeTRIC needs very many steps for it.
const FLATTERING: &str = "methyl";
/// Hartree-Fock hardly binds it, so there is nothing to compare.
const LOOSE: &str = "neon-water";

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    symbols: Vec<String>,
    charge: i32,
    multiplicity: u32,
    start: Vec<[f64; 3]>,
    #[serde(rename = "final")]
    end: Vec<[f64; 3]>,
    evaluations: usize,
    energy: f64,
}

fn cases() -> Vec<Case> {
    let fixture: Fixture =
        serde_json::from_str(include_str!("../../../fixtures/opt.json")).unwrap();
    fixture.cases
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// In degrees, at `b`.
fn angle(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    let (u, v) = (
        [0, 1, 2].map(|k| a[k] - b[k]),
        [0, 1, 2].map(|k| c[k] - b[k]),
    );
    let (u, v) = (u.map(|x| x / distance(a, b)), v.map(|x| x / distance(c, b)));
    // Exact also near 180 degrees.
    let (sum, difference) = (distance(u, v.map(|x| -x)), distance(u, v));
    2.0 * difference.atan2(sum).to_degrees()
}

/// Runs one case and returns the number of steps, and what is wrong with the result.
fn compare(case: &Case) -> (usize, Vec<String>) {
    let atoms = case.symbols.iter().zip(&case.start);
    let atoms = atoms.map(|(symbol, &position)| Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position,
    });
    let start = Molecule::new(atoms.collect(), case.charge, case.multiplicity).unwrap();
    let model = QmEngine::new(Theory::HartreeFock, "6-31G*").reusing_density();
    let go_on = &mut |_: &Progress| ControlFlow::Continue(());
    let result = match optimize(&start, &model, &OptOptions::default(), Vec::new(), go_on) {
        Ok(result) => result,
        Err(error) => return (0, vec![error.to_string()]),
    };
    let mut wrong: Vec<String> = result.warnings.clone();
    if case.name == LOOSE {
        return (result.steps, wrong);
    }
    let error = result.energy - case.energy;
    if error.abs() > 2e-6 {
        wrong.push(format!("energy off by {error:.1e}"));
    }
    if result.steps > 2 * case.evaluations {
        wrong.push(format!("more than twice {} steps", case.evaluations));
    }

    let x: Vec<[f64; 3]> = result.molecule.atoms().iter().map(|a| a.position).collect();
    let n = x.len();
    let radius: Vec<f64> = start
        .atoms()
        .iter()
        .map(|a| a.element.covalent_radius())
        .collect();
    let bonded = |i: usize, j: usize| {
        i != j && distance(case.end[i], case.end[j]) < 1.3 * (radius[i] + radius[j])
    };
    for j in 0..n {
        for i in (0..n).filter(|&i| bonded(i, j)) {
            let change = distance(x[i], x[j]) - distance(case.end[i], case.end[j]);
            if i < j && change.abs() * BOHR_IN_ANGSTROM > 0.001 {
                wrong.push(format!("bond {i}-{j} off by {change:.4} bohr"));
            }
            for k in (0..i).filter(|&k| bonded(k, j)) {
                let change = angle(x[i], x[j], x[k]) - angle(case.end[i], case.end[j], case.end[k]);
                if !is_cluster(&case.name) && change.abs() > 0.3 {
                    wrong.push(format!("angle {i}-{j}-{k} off by {change:.2} degrees"));
                }
            }
        }
    }
    (result.steps, wrong)
}

/// Their surfaces are too flat to compare angles.
fn is_cluster(name: &str) -> bool {
    [
        "water-dimer",
        "water-trimer",
        "hf-dimer",
        "co2-water",
        "neon-water",
    ]
    .contains(&name)
}

/// Prints a table and returns the steps of both programs for each molecule.
fn check(cases: &[Case]) -> Vec<(usize, usize)> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (steps, wrong) = compare(case);
                    results.lock().unwrap().push((&case.name, steps, wrong));
                }
            });
        }
    });
    let results = results.into_inner().unwrap();
    let mut failed = 0;
    let mut counts = Vec::new();
    for case in cases {
        let (_, steps, wrong) = results.iter().find(|r| *r.0 == case.name).unwrap();
        println!(
            "{:18} {steps:3} {:3}  {}",
            case.name,
            case.evaluations,
            wrong.join("; ")
        );
        failed += usize::from(!wrong.is_empty());
        counts.push((*steps, case.evaluations));
    }
    assert_eq!(failed, 0, "wrong results, see the table");
    counts
}

#[test]
fn small_molecules_match() {
    let chosen = [
        "water",
        "ammonia",
        "methanol",
        "bent-hcn",
        "formamide",
        "water-dimer",
    ];
    let mut cases = cases();
    cases.retain(|c| chosen.contains(&c.name.as_str()));
    assert_eq!(cases.len(), chosen.len());
    check(&cases);
}

#[test]
#[ignore = "slow"]
fn same_minima_as_geometric() {
    let cases = cases();
    assert_eq!(cases.len(), 36);
    let counts = check(&cases);
    let pairs = cases.iter().zip(&counts);
    let counted = pairs.filter(|(case, _)| case.name != FLATTERING);
    let (ours, theirs) = counted.fold((0, 0), |(a, b), (_, (c, d))| (a + c, b + d));
    println!("without {FLATTERING}: {ours} {theirs}");
    assert!(2 * ours <= 3 * theirs, "{ours} steps, geomeTRIC {theirs}");
}
