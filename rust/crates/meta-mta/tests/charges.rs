//! Charged groups and unpaired electrons.

mod common;

use std::collections::BTreeMap;

use common::*;
use meta_mol::{Molecule, Need, read_sdf};
use meta_mta::{MtaError, MtaModel, MtaOptions, MtaRecord, TermKind};
use meta_scf::{QmEngine, Theory};

fn run(m: &Molecule, mains: &[&[usize]], options: MtaOptions) -> Result<MtaRecord, MtaError> {
    let model = MtaModel::with_fragments(by_hand(m, mains), options, pairs(8.0));
    model.run(m, Need::Energy)
}

fn coefficients(record: &MtaRecord) -> BTreeMap<Vec<usize>, i32> {
    let terms = record.terms.iter();
    terms.map(|t| (t.atoms.clone(), t.coefficient)).collect()
}

fn full(m: &Molecule) -> f64 {
    let engine = QmEngine::new(Theory::HartreeFock, "STO-3G");
    engine.run(m, Need::Energy).unwrap().energy
}

/// Ammonium ions 5 Å apart, then a hydroxide ion. The charges come from a file, because hydroxide is
/// not recognized from distances.
fn ions(ammonium: usize) -> Molecule {
    let (mut atoms, mut bonds) = (String::new(), String::new());
    let mut charges = format!("M  CHG{:3}", ammonium + 1);
    let mut atom = |x: f64, y: f64, z: f64, symbol: &str| {
        atoms += &format!("{x:10.4}{y:10.4}{z:10.4} {symbol:<3} 0  0\n");
    };
    for k in 0..ammonium {
        let x = 5.0 * k as f64;
        atom(x, 0.0, 0.0, "N");
        for [a, b, c] in [[1, 1, 1], [1, -1, -1], [-1, 1, -1], [-1, -1, 1]] {
            let [a, b, c] = [a, b, c].map(|s| 0.59 * f64::from(s));
            atom(x + a, b, c, "H");
        }
        for h in 2..=5 {
            bonds += &format!("{:3}{:3}  1\n", 5 * k + 1, 5 * k + h);
        }
        charges += &format!("{:4}{:4}", 5 * k + 1, 1);
    }
    let (x, last) = (5.0 * ammonium as f64, 5 * ammonium + 1);
    atom(x, 0.0, 0.0, "O");
    atom(x + 0.96, 0.0, 0.0, "H");
    bonds += &format!("{last:3}{:3}  1\n", last + 1);
    charges += &format!("{last:4}  -1\n");
    let counts = format!(
        "{:3}{:3}  0  0  0  0  0  0  0  0999 V2000",
        last + 1,
        4 * ammonium + 1
    );
    let text = format!("\n\n\n{counts}\n{atoms}{bonds}{charges}M  END\n");
    read_sdf(&text, 1).unwrap()
}

#[test]
fn three_charged_groups() {
    let m = ions(3);
    assert_eq!(m.charge(), 2);

    // Ions a, b, c, d in fragments ab and bcd: only a with c and a with d never meet.
    let record = run(&m, &[&[0, 5], &[5, 10, 15]], MtaOptions::default()).unwrap();
    assert_eq!(record.charge_corrections, 2);
    let ion = |k: usize| if k < 3 { 5 * k + 1..5 * k + 6 } else { 16..18 };
    let atoms = |ions: &[usize]| ions.iter().flat_map(|&k| ion(k)).collect::<Vec<_>>();
    let expected = BTreeMap::from([
        (atoms(&[0, 1]), 1),
        (atoms(&[1, 2, 3]), 1),
        (atoms(&[1]), -1),
        (atoms(&[0, 2]), 1),
        (atoms(&[0, 3]), 1),
        (atoms(&[0]), -2),
        (atoms(&[2]), -1),
        (atoms(&[3]), -1),
    ]);
    assert_eq!(coefficients(&record), expected);
    let charges: Vec<i32> = record.terms.iter().map(|t| t.charge).collect();
    let weights = record.terms.iter().map(|t| t.coefficient);
    assert_eq!(
        charges.iter().zip(weights).map(|(q, c)| q * c).sum::<i32>(),
        2
    );
    let kinds = |kind| record.terms.iter().filter(|t| t.kind == kind).count();
    assert_eq!((kinds(TermKind::Overlap), kinds(TermKind::Charges)), (1, 5));

    // Alone, each ion counts once and is taken away for each of its three partners.
    let alone: [&[usize]; 4] = [&[0], &[5], &[10], &[15]];
    let record = run(&m, &alone, MtaOptions::default()).unwrap();
    assert_eq!(record.charge_corrections, 6);
    assert_eq!(coefficients(&record).get(&atoms(&[0])), Some(&-2));
    let model = MtaModel::with_fragments(by_hand(&m, &alone), MtaOptions::default(), pairs(12.0));
    let error = error_of_every_component(&m, &model, 1e-4);
    assert!(error < 1e-6, "{error:.1e}");

    // Of two ions only the pair is left.
    let record = run(&ions(1), &[&[0], &[5]], MtaOptions::default()).unwrap();
    assert_eq!(
        coefficients(&record),
        BTreeMap::from([((1..=7).collect(), 1)])
    );
}

#[test]
fn pairs_that_share_a_fragment_get_no_correction() {
    let m = zwitterion(2, -180.0, 180.0);
    let all: Vec<usize> = (0..m.atoms().len()).collect();
    let together = run(&m, &[&all], MtaOptions::default()).unwrap();
    assert_eq!((together.charge_corrections, together.terms.len()), (0, 1));

    let chain = zwitterion(4, -180.0, 180.0);
    assert_eq!(
        chain.formal_charges().iter().filter(|q| **q != 0).count(),
        2
    );
    let record = automatic(3.0, MtaOptions::default(), pairs(8.0));
    let record = record.run(&chain, Need::Energy).unwrap();
    assert_eq!(record.charge_corrections, 1);

    // A nitro group is written with two charges that cancel.
    let nitro = "\n\n\n 10  9  0  0  0  0  0  0  0  0999 V2000\n\
        \x20   0.0000    0.0000    0.0000 C   0  0\n    1.5000    0.0000    0.0000 C   0  0\n\
        \x20  -0.7000    1.3000    0.0000 N   0  0\n   -0.1000    2.3500    0.0000 O   0  0\n\
        \x20  -1.9200    1.3000    0.0000 O   0  0\n   -0.3600   -0.5100    0.8900 H   0  0\n\
        \x20  -0.3600   -0.5100   -0.8900 H   0  0\n    1.8600    1.0300    0.0000 H   0  0\n\
        \x20   1.8600   -0.5100    0.8900 H   0  0\n    1.8600   -0.5100   -0.8900 H   0  0\n\
        \x20 1  2  1\n  1  3  1\n  3  4  2\n  3  5  1\n  1  6  1\n  1  7  1\n  2  8  1\n  2  9  1\n\
        \x20 2 10  1\nM  CHG  2   3   1   5  -1\nM  END\n";
    let nitro = read_sdf(nitro, 1).unwrap();
    let record = run(&nitro, &[&[0, 1], &[0, 2]], MtaOptions::default()).unwrap();
    assert_eq!((record.charge_corrections, record.terms.len()), (0, 3));
}

#[test]
fn gradient_with_correction() {
    let m = zwitterion(4, -180.0, 180.0);
    let set = automatic(3.0, MtaOptions::default(), pairs(20.0))
        .run(&m, Need::Energy)
        .unwrap();
    assert_eq!(set.charge_corrections, 1);
    let mains: Vec<Vec<usize>> = set
        .fragments
        .iter()
        .map(|f| f.iter().map(|a| a - 1).collect())
        .collect();
    let mains: Vec<&[usize]> = mains.iter().map(Vec::as_slice).collect();
    let model = MtaModel::with_fragments(by_hand(&m, &mains), MtaOptions::default(), pairs(20.0));
    let error = error_of_every_component(&m, &model, 1e-4);
    assert!(error < 1e-6, "{error:.1e}");
}

#[test]
fn charges_too_close_for_a_correction() {
    // Fragments that separate the carboxylate from the ammonium group in glycine: with the
    // carbon atom between them cut off on both sides, two caps would meet.
    let m = zwitterion(1, -180.0, 180.0);
    let error = run(&m, &[&[0, 4], &[4, 7]], MtaOptions::default());
    assert!(
        matches!(error, Err(MtaError::ChargesTooClose { .. })),
        "{error:?}"
    );
}

#[test]
#[ignore = "slow"]
fn correction_brings_the_charges_together() {
    let m = zwitterion(12, -180.0, 180.0);
    let expected = full(&m);
    let record = automatic(4.0, MtaOptions::default(), hartree_fock())
        .run(&m, Need::Energy)
        .unwrap();
    assert_eq!(record.charge_corrections, 1);
    // Without the correction: leave its terms out of the sum again.
    let mains = record.terms.iter().filter(|t| t.kind != TermKind::Charges);
    let without: f64 = mains.map(|t| f64::from(t.coefficient) * t.energy).sum();
    let [with, without] = [record.energy, without].map(|e| 1e3 * (e - expected).abs());
    println!("{with:.3} with the correction, {without:.3} without, in millihartree");
    assert!(with < 5.0 && without > 10.0, "{with} {without}");
}

#[test]
fn radicals() {
    let m = alkane(5, false);
    let expected = full(&m);
    let carbon = 4;
    let with = |radical_atoms: &[usize]| {
        let options = MtaOptions {
            radical_atoms: radical_atoms.to_vec(),
            ..MtaOptions::default()
        };
        let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3, 4]]);
        MtaModel::with_fragments(set, options, hartree_fock()).run(&m, Need::Energy)
    };
    let record = with(&[carbon]).unwrap();
    let multiplicities: Vec<u32> = record.terms.iter().map(|t| t.multiplicity).collect();
    assert_eq!(multiplicities, [1, 2, 1]);
    assert!(
        (record.energy - expected).abs() < 1e-3,
        "{}",
        record.energy - expected
    );

    assert_eq!(
        with(&[]),
        Err(MtaError::RadicalAtomsNeeded { multiplicity: 2 })
    );
    let apart = MtaError::RadicalAtomsApart {
        first: 4,
        second: 0,
    };
    assert_eq!(with(&[4, 0]), Err(apart));
    assert_eq!(
        with(&[99]),
        Err(MtaError::NoSuchAtom {
            atom: 99,
            atoms: 16
        })
    );
    // On the wrong atom, a fragment has an odd number of electrons.
    let error = with(&[0]).unwrap_err();
    assert!(matches!(error, MtaError::UnfitTerm { .. }), "{error}");

    let closed = alkane(5, true);
    let options = MtaOptions {
        radical_atoms: vec![0],
        ..MtaOptions::default()
    };
    let refused = run(&closed, &[&[0, 1, 2], &[1, 2, 3, 4]], options);
    assert_eq!(refused, Err(MtaError::NoUnpairedElectrons));
}
