//! Energies and gradients from fragments against those of whole molecules.

mod common;

use common::*;
use meta_mol::{BOHR_IN_ANGSTROM, EnergyModel, Molecule, Need, read_xyz};
use meta_mta::{MtaModel, MtaOptions};
use meta_scf::{QmEngine, Theory};

const MILLIHARTREE: f64 = 1e-3;

fn largest_difference(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    assert_eq!(a.len(), b.len());
    let pairs = a.as_flattened().iter().zip(b.as_flattened());
    pairs.fold(0.0, |m, (x, y)| m.max((x - y).abs()))
}

fn full(m: &Molecule) -> f64 {
    let engine = QmEngine::new(Theory::HartreeFock, "STO-3G");
    engine.run(m, Need::Energy).unwrap().energy
}

#[test]
fn one_fragment_is_the_molecule() {
    let m = capped_glycines(0, 0.0, 0.0);
    let all: Vec<usize> = (0..m.atoms().len()).collect();
    let set = by_hand(&m, &[&all]);
    let model = MtaModel::with_fragments(set, MtaOptions::default(), tight_hartree_fock());
    let record = model.run(&m, Need::Gradient).unwrap();
    let expected = tight_engine().run(&m, Need::Gradient).unwrap();
    assert!((record.energy - expected.energy).abs() < 1e-10);
    let (found, expected) = (record.gradient.unwrap(), expected.gradient.unwrap());
    assert!(largest_difference(&found, &expected) < 1e-9);
    assert_eq!(record.goodness_angstrom, None);
    assert_eq!(record.pairs_apart, 0.0);
    assert!(record.warnings.is_empty());
}

#[test]
fn gradient_is_the_derivative() {
    // Every coordinate with a potential that also acts on the caps, in different divisions.
    let butane = alkane(4, true);
    let amide = capped_glycines(0, 0.0, 0.0);
    let peptide = capped_glycines(2, -57.0, -47.0);
    let options = MtaOptions::default;
    let cases: [(&Molecule, &[&[usize]]); 3] = [
        (&butane, &[&[0, 1, 2], &[1, 2, 3]]),
        // The nitrogen atom is 6, the methyl carbon at it 8.
        (&amide, &[&[0, 1, 6], &[1, 6, 8]]),
        (
            &peptide,
            &[&[0, 1, 6, 8], &[6, 8, 11, 13], &[11, 13, 15, 18, 20, 22]],
        ),
    ];
    for (m, mains) in cases {
        let set = by_hand(m, mains);
        assert!(set.caps().iter().flatten().count() > 0);
        let model = MtaModel::with_fragments(set.clone(), options(), pairs(6.0));
        let error = error_of_every_component(m, &model, 1e-4);
        assert!(error < 1e-7, "{error:.1e}");
        // The published form is something else.
        let published = MtaOptions {
            published_gradient: true,
            ..options()
        };
        let model = MtaModel::with_fragments(set, published, pairs(6.0));
        assert!(error_of_every_component(m, &model, 1e-4) > 1e-4);
    }
    for (m, mains) in &cases[..2] {
        let set = by_hand(m, mains);
        let model = MtaModel::with_fragments(set, options(), tight_hartree_fock());
        let error = error_along_directions(m, &model, 5e-4);
        assert!(error < 5e-6, "{error:.1e}");
    }
}

/// The published gradient adds up what the fragments have on the real atoms, and nothing else.
#[test]
fn published_gradient_ignores_the_caps() {
    let m = alkane(4, true);
    let options = MtaOptions {
        published_gradient: true,
        ..MtaOptions::default()
    };
    let set = by_hand(&m, &[&[0, 1, 2], &[1, 2, 3]]);
    let record = MtaModel::with_fragments(set, options, pairs(6.0))
        .run(&m, Need::Gradient)
        .unwrap();
    let mut expected = vec![[0.0; 3]; m.atoms().len()];
    for term in &record.terms {
        let gradient = term.gradient.as_ref().unwrap();
        assert_eq!(gradient.len(), term.atoms.len() + term.caps.len());
        for (atom, row) in term.atoms.iter().zip(gradient) {
            for k in 0..3 {
                expected[atom - 1][k] += f64::from(term.coefficient) * row[k];
            }
        }
    }
    assert!(record.published_gradient);
    assert!(largest_difference(&expected, &record.gradient.unwrap()) < 1e-14);
}

#[test]
fn pair_potentials_are_exact_within_reach() {
    for m in [alkane(10, true), benchmark("alpha-tocopherol")] {
        let potential = Pairs {
            reach: 3.0 / BOHR_IN_ANGSTROM,
            only: Some(positions(&m)),
        };
        let expected = potential.evaluate(&m, Need::Gradient).unwrap();
        let make = Box::new(move |_| Box::new(potential.clone()) as Box<dyn EnergyModel>);
        let model = automatic(3.0, MtaOptions::default(), make);
        let record = model.run(&m, Need::Gradient).unwrap();
        assert!(record.fragments.len() > 1);
        assert!((record.energy - expected.energy).abs() < 1e-10 * expected.energy.abs());
        let error = largest_difference(&record.gradient.unwrap(), &expected.gradient.unwrap());
        assert!(error < 1e-10, "{error:.1e}");
    }
}

/// Water molecules on the corners of a cube with edges of 2.9 Å. Nothing is cut.
fn waters() -> Molecule {
    let mut text = String::from("24\n\n");
    for k in 0..8 {
        let [x, y, z] = [k & 1, k >> 1 & 1, k >> 2].map(|i| 2.9 * f64::from(i));
        text += &format!("O {x} {y} {z}\n");
        // Neighbours are turned differently.
        let s = if (k & 1) ^ (k >> 1 & 1) ^ (k >> 2) == 1 {
            -1.0
        } else {
            1.0
        };
        text += &format!("H {} {y} {z}\n", x + 0.96 * s);
        text += &format!("H {} {} {z}\n", x - 0.24 * s, y + 0.93 * s);
    }
    read_xyz(&text, 0, 1).unwrap()
}

#[test]
fn clusters() {
    let m = waters();
    let expected = full(&m);
    let run = |goodness: f64| {
        let model = automatic(goodness, MtaOptions::default(), hartree_fock());
        model.run(&m, Need::Energy).unwrap()
    };
    let (small, large) = (run(2.0), run(3.0));
    assert!(large.fragments.len() > 1);
    assert!(large.terms.iter().all(|term| term.caps.is_empty()));
    let [small, large] = [small, large].map(|r| (r.energy - expected).abs());
    assert!(large < small, "{small:.1e} {large:.1e}");
    assert!(large < 5.0 * MILLIHARTREE, "{large:.1e}");
}

#[test]
fn energy_does_not_depend_on_position() {
    let m = alkane(6, true);
    let (sin, cos) = 0.7_f64.sin_cos();
    let turn = |[x, y, z]: [f64; 3]| {
        let (x, y) = (cos * x - sin * y, sin * x + cos * y);
        [x + 3.0, cos * y - sin * z - 7.0, sin * y + cos * z + 1.0]
    };
    let moved: Vec<[f64; 3]> = positions(&m).into_iter().map(turn).collect();
    let moved = m.with_positions(&moved).unwrap();
    let model = automatic(2.5, MtaOptions::default(), tight_hartree_fock());
    let [a, b] = [&m, &moved].map(|m| model.run(m, Need::Energy).unwrap());
    assert!(a.fragments.len() > 1);
    assert_eq!(a.fragments, b.fragments);
    assert!((a.energy - b.energy).abs() < 1e-8);
}

/// Different fragments are different surfaces for the optimizer.
#[test]
fn surface_is_that_of_the_fragments() {
    let m = alkane(10, true);
    let surface = |goodness: f64| {
        let model = automatic(goodness, MtaOptions::default(), pairs(4.0));
        model.evaluate(&m, Need::Energy).unwrap().surface
    };
    assert_eq!(surface(3.0), surface(3.0));
    assert_ne!(surface(3.0), surface(5.0));
}

#[test]
#[ignore = "slow"]
fn errors_fall_with_goodness() {
    let cases = [
        ("extended", capped_glycines(10, -180.0, 180.0), 0.3),
        ("helix", capped_glycines(10, -57.0, -47.0), 2.0),
        ("α-tocopherol", benchmark("alpha-tocopherol"), 0.05),
    ];
    for (name, m, most) in cases {
        let expected = full(&m);
        let error = |goodness: f64| {
            let model = automatic(goodness, MtaOptions::default(), hartree_fock());
            let record = model.run(&m, Need::Energy).unwrap();
            assert!(record.fragments.len() > 1, "{name}");
            (record.energy - expected).abs() / MILLIHARTREE
        };
        let (low, high) = (error(3.0), error(5.0));
        println!("{name}: {low:.4} at 3 Å, {high:.4} at 5 Å, in millihartree");
        assert!(high < most && high < low, "{name}: {low} {high}");
        assert!(name != "helix" || low > 3.0, "{low}");
    }
}
