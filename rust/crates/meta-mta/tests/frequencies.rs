//! Vibrations, against PySCF and of molecules made of fragments.

mod common;

use std::ops::ControlFlow;

use common::*;
use faer::Mat;
use meta_mol::{Atom, Element, EnergyModel, Molecule, Need};
use meta_mta::{MtaError, MtaOptions, Vibrations, frequencies, hessian, vibration_record};
use meta_opt::{OptOptions, optimize};
use meta_scf::{QmEngine, Theory};
use serde_json::Value;

struct Case {
    name: String,
    basis: String,
    molecule: Molecule,
    hessian: Mat<f64>,
    wavenumbers: Vec<f64>,
}

fn numbers(value: &Value) -> Vec<f64> {
    let list = value.as_array().unwrap().iter();
    list.map(|x| x.as_f64().unwrap()).collect()
}

fn cases() -> Vec<Case> {
    let data: Value =
        serde_json::from_str(include_str!("../../../fixtures/frequencies.json")).unwrap();
    let cases = data["cases"].as_array().unwrap().iter();
    let read = |case: &Value| {
        let element = |s: &Value| Element::from_symbol(s.as_str().unwrap()).unwrap();
        let symbols = case["symbols"].as_array().unwrap().iter().map(element);
        let positions = case["positions"].as_array().unwrap().iter();
        let atoms: Vec<Atom> = symbols
            .zip(positions)
            .map(|(element, p)| Atom {
                element,
                position: numbers(p).try_into().unwrap(),
            })
            .collect();
        for (atom, mass) in atoms.iter().zip(numbers(&case["masses"])) {
            assert!((atom.element.mass() - mass).abs() < 1e-5);
        }
        let n = 3 * atoms.len();
        let rows: Vec<Vec<f64>> = (0..n).map(|i| numbers(&case["hessian"][i])).collect();
        Case {
            name: case["name"].as_str().unwrap().to_string(),
            basis: case["basis"].as_str().unwrap().to_string(),
            molecule: Molecule::new(atoms, 0, 1).unwrap(),
            hessian: Mat::from_fn(n, n, |i, j| rows[i][j]),
            wavenumbers: numbers(&case["wavenumbers"]),
        }
    };
    cases.map(read).collect()
}

fn largest_difference(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let pairs = a.iter().zip(b);
    pairs.fold(0.0, |most, (x, y)| most.max((x - y).abs()))
}

fn full(m: &Molecule, model: &dyn EnergyModel) -> Vibrations {
    let watch = &mut |_, _| ControlFlow::Continue(());
    let found = hessian(m, model, watch).unwrap();
    frequencies(m, &found.matrix).unwrap()
}

#[test]
fn second_derivatives_of_pyscf_give_its_frequencies() {
    let cases = cases();
    assert_eq!(cases.len(), 4);
    for case in cases {
        let found = frequencies(&case.molecule, &case.hessian).unwrap();
        let error = largest_difference(&found.wavenumbers, &case.wavenumbers);
        assert!(error < 0.05, "{}: {error}", case.name);
        assert!(found.wavenumbers.is_sorted());
        let real = case.wavenumbers.iter().filter(|&&w| w > 0.0);
        // Half a quantum each. 1 hartree is 219474.63 cm⁻¹.
        let expected = 0.5 * real.sum::<f64>() / 219_474.63;
        assert!((found.zero_point_energy - expected).abs() < 1e-6);
        if case.name == "carbon-dioxide" {
            // Linear: four vibrations, and the two bends are the same.
            assert_eq!(found.wavenumbers.len(), 4);
            assert!((found.wavenumbers[0] - found.wavenumbers[1]).abs() < 0.01);
        }
        assert_eq!(found.wavenumbers[0] < 0.0, case.name == "flat-urea");
    }
}

/// Every mode is a solution of the equations of motion, and moves or turns nothing as a whole.
#[test]
fn modes_are_vibrations() {
    for case in cases() {
        let atoms = case.molecule.atoms();
        let found = frequencies(&case.molecule, &case.hessian).unwrap();
        assert_eq!(found.modes.len(), found.wavenumbers.len());
        for (mode, wavenumber) in found.modes.iter().zip(&found.wavenumbers) {
            let flat = mode.as_flattened();
            let length: f64 = flat.iter().map(|x| x * x).sum();
            assert!((length - 1.0).abs() < 1e-12);
            let frequency = wavenumber / 219_474.631;
            let square = frequency * frequency.abs();
            let (mut momentum, mut angular) = ([0.0_f64; 3], [0.0_f64; 3]);
            for (i, atom) in atoms.iter().enumerate() {
                let (mass, p, d) = (atom.element.mass(), atom.position, mode[i]);
                for k in 0..3 {
                    let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                    momentum[k] += mass * d[k];
                    angular[k] += mass * (p[a] * d[b] - p[b] * d[a]);
                    let force: f64 = (0..flat.len())
                        .map(|j| case.hessian[(3 * i + k, j)] * flat[j])
                        .sum();
                    let expected = square * 1_822.888_486 * mass * d[k];
                    assert!((force - expected).abs() < 2e-5, "{}", case.name);
                }
            }
            for sum in momentum.into_iter().chain(angular) {
                assert!(sum.abs() < 1e-6, "{}: {sum:.1e}", case.name);
            }
        }
    }
}

#[test]
fn frequencies_match_pyscf() {
    for case in cases() {
        let engine = QmEngine::new(Theory::HartreeFock, &case.basis).for_second_derivatives();
        let found = full(&case.molecule, &engine.reusing_density());
        let error = largest_difference(&found.wavenumbers, &case.wavenumbers);
        println!("{}: {error:.3} cm⁻¹", case.name);
        assert!(error < 2.0, "{}: {error}", case.name);
    }
}

#[test]
fn small_molecules() {
    let atom = read("1\n\nHe 1 2 3\n");
    let alone = frequencies(&atom, &Mat::zeros(3, 3)).unwrap();
    assert!(alone.wavenumbers.is_empty() && alone.modes.is_empty());
    assert_eq!(alone.zero_point_energy, 0.0);

    // A spring between two hydrogen atoms, not along an axis.
    let pair = read("2\n\nH 0 0 0\nH 0.3 0.6 0.3\n");
    let direction = [1.0, 2.0, 1.0].map(|x: f64| x / 6_f64.sqrt());
    let h = Mat::from_fn(6, 6, |i, j| {
        let sign = if (i < 3) == (j < 3) { 1.0 } else { -1.0 };
        0.37 * sign * direction[i % 3] * direction[j % 3]
    });
    let found = frequencies(&pair, &h).unwrap();
    let reduced = 0.5 * 1.007_825 * 1_822.888_486;
    let expected = (0.37_f64 / reduced).sqrt() * 219_474.631;
    assert_eq!(found.wavenumbers.len(), 1);
    assert!((found.wavenumbers[0] - expected).abs() < 1e-2);
}

fn read(text: &str) -> Molecule {
    meta_mol::read_xyz(text, 0, 1).unwrap()
}

#[test]
fn useless_second_derivatives_are_refused() {
    let m = read("2\n\nH 0 0 0\nH 0 0 0.74\n");
    for h in [Mat::zeros(3, 3), Mat::full(6, 6, f64::NAN)] {
        let error = frequencies(&m, &h).unwrap_err();
        assert!(matches!(error, MtaError::SecondDerivatives(_)), "{error}");
    }
}

#[test]
fn records_warn() {
    let cases = cases();
    let warnings = |name: &str, slope: f64| {
        let case = cases.iter().find(|case| case.name == name).unwrap();
        let mut gradient = vec![[0.0; 3]; case.molecule.atoms().len()];
        gradient[1][2] = -slope;
        let found = meta_mta::SecondDerivatives {
            matrix: case.hessian.clone(),
            asymmetry: 0.0,
            warnings: vec!["from below".to_string()],
        };
        let record = vibration_record(&case.molecule, 7, &gradient, found).unwrap();
        assert_eq!(record.calculation, 7);
        assert_eq!(record.wavenumbers.len(), case.wavenumbers.len());
        assert_eq!(record.second_derivatives.len(), 3 * gradient.len());
        assert_eq!(record.warnings[0], "from below");
        record.warnings[1..].to_vec()
    };
    assert!(warnings("water", 0.9e-3).is_empty());
    let moving = warnings("water", 1.1e-3);
    assert!(
        moving.len() == 1 && moving[0].contains("not optimized"),
        "{moving:?}"
    );
    let saddle = warnings("flat-urea", 0.0);
    assert!(saddle.len() == 1, "{saddle:?}");
    assert!(saddle[0].contains("2 imaginary") && saddle[0].contains("not a minimum"));
}

#[test]
#[ignore = "slow"]
fn mta_frequencies() {
    let engine = || QmEngine::new(Theory::HartreeFock, "STO-3G").for_second_derivatives();
    let whole = engine().reusing_density();
    let options = OptOptions::default();
    let watch = &mut |_: &meta_opt::Progress| ControlFlow::Continue(());
    let m = optimize(&alkane(6, true), &whole, &options, Vec::new(), watch).unwrap();
    let m = m.molecule;
    let expected = full(&m, &whole);
    let make: meta_mta::MakeModel = Box::new(move |_| Box::new(engine().reusing_density()));
    let model = automatic(3.0, MtaOptions::default(), make);
    let record = model.run(&m, Need::Energy).unwrap();
    assert_eq!(record.fragments.len(), 2);
    assert!(record.goodness_angstrom.unwrap() >= 3.0);
    let found = model.hessian(&m, &mut |_, _| ControlFlow::Continue(()));
    let found = frequencies(&m, &found.unwrap().matrix).unwrap();
    let pairs = found.wavenumbers.iter().zip(&expected.wavenumbers);
    let errors: Vec<f64> = pairs.map(|(a, b)| (a - b).abs()).collect();
    assert_eq!(errors.len(), 54);
    let mean = errors.iter().sum::<f64>() / errors.len() as f64;
    let largest = errors.iter().copied().fold(0.0, f64::max);
    let zero_point = 1e3 * (found.zero_point_energy - expected.zero_point_energy);
    println!("mean {mean:.2}, largest {largest:.2} cm⁻¹, zero point {zero_point:.3} millihartree");
    println!(
        "lowest {:.1?} {:.1?}",
        &found.wavenumbers[..6],
        &expected.wavenumbers[..6]
    );
    assert!(mean < 5.0);
}
