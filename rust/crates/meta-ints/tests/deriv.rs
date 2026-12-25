//! Derivatives with respect to the positions of the atoms, against finite differences.

mod common;

use common::{Random, size};
use faer::{Mat, MatRef};
use meta_basis::AngularKind::{Cartesian, Spherical};
use meta_basis::{BasisSet, Shell};
use meta_ints::{kinetic_gradient, nuclear_gradient, oracle, overlap_gradient};
use meta_mol::{Atom, Element, Molecule};

/// Three atoms in no special position.
fn bent() -> Molecule {
    let atoms = [
        ("O", [0.1, -0.3, 0.2]),
        ("C", [1.7, 0.9, -0.6]),
        ("H", [-0.8, 1.1, 1.4]),
    ];
    let atoms = atoms.map(|(symbol, position)| Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position,
    });
    Molecule::new(atoms.to_vec(), 0, 2).unwrap()
}

/// Contracted shells, given as atom and l. Finite differences would be useless for tight ones.
fn shells(m: &Molecule, list: &[(usize, u8)], seed: u64) -> Vec<Shell> {
    let mut random = Random(seed);
    let shell = |&(atom, l): &(usize, u8)| {
        let exps = vec![random.between(0.2, 0.8), random.between(1.0, 4.0)];
        let mut shell = Shell {
            atom,
            l,
            center: m.atoms()[atom].position,
            coefs: vec![random.between(0.3, 1.0), random.between(0.3, 1.0)],
            exps,
            offset: 0,
        };
        let norm = oracle::overlap(&shell, &shell, Cartesian)[0].sqrt();
        shell.coefs.iter_mut().for_each(|c| *c /= norm);
        shell
    };
    list.iter().map(shell).collect()
}

/// Derivative of `value` with respect to each coordinate, correct to fourth order in the step.
fn differences(m: &Molecule, value: impl Fn(&Molecule) -> f64) -> Vec<[f64; 3]> {
    const STEP: f64 = 4e-3;
    let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    let at = |atom: usize, axis: usize, by: f64| {
        let mut moved = positions.clone();
        moved[atom][axis] += by;
        value(&m.with_positions(&moved).unwrap())
    };
    (0..positions.len())
        .map(|atom| {
            [0, 1, 2].map(|axis| {
                let near = at(atom, axis, STEP) - at(atom, axis, -STEP);
                let far = at(atom, axis, 2.0 * STEP) - at(atom, axis, -2.0 * STEP);
                (8.0 * near - far) / (12.0 * STEP)
            })
        })
        .collect()
}

fn compare(name: &str, gradient: &[[f64; 3]], expected: &[[f64; 3]]) {
    assert_eq!(gradient.len(), expected.len());
    let mut largest = 0.0_f64;
    for (atom, (gradient, expected)) in gradient.iter().zip(expected).enumerate() {
        for axis in 0..3 {
            let (value, expected) = (gradient[axis], expected[axis]);
            largest = largest.max(expected.abs());
            assert!(
                (value - expected).abs() <= 1e-7,
                "{name}, atom {atom}, axis {axis}: {value} and {expected}"
            );
        }
    }
    assert!(largest > 1e-3, "{name}: nothing to compare");
}

/// Σ W_μν ⟨μ|O|ν⟩ with the slow integrals.
fn contracted(
    basis: &BasisSet,
    weights: MatRef<f64>,
    integrals: impl Fn(&Shell, &Shell) -> Vec<f64>,
) -> f64 {
    let mut sum = 0.0;
    for a in basis.shells() {
        for b in basis.shells() {
            let width = size(b.l, basis.kind());
            for (n, value) in integrals(a, b).into_iter().enumerate() {
                sum += weights[(a.offset + n / width, b.offset + n % width)] * value;
            }
        }
    }
    sum
}

#[test]
fn one_electron_terms_match_finite_difference() {
    let m = bent();
    let list: Vec<(usize, u8)> = (0..=4).flat_map(|l| [(0, l), (1, l), (2, l)]).collect();
    for kind in [Cartesian, Spherical] {
        let basis = BasisSet::from_shells(shells(&m, &list, 11), kind);
        // Not symmetric, since nothing says that it must be.
        let mut random = Random(12);
        let weights = Mat::from_fn(basis.len(), basis.len(), |_, _| random.between(-1.0, 1.0));
        let w = weights.as_ref();
        let numeric = |integrals: &dyn Fn(&Molecule, &Shell, &Shell) -> Vec<f64>| {
            differences(&m, |m| {
                contracted(&basis.at(m), w, |a, b| integrals(m, a, b))
            })
        };

        let expected = numeric(&|_, a, b| oracle::overlap(a, b, kind));
        compare("overlap", &overlap_gradient(&basis, w, 3), &expected);
        let expected = numeric(&|_, a, b| oracle::kinetic(a, b, kind));
        compare("kinetic", &kinetic_gradient(&basis, w, 3), &expected);
        let expected = numeric(&|m, a, b| {
            let atoms = m.atoms().iter();
            let charges: Vec<_> = atoms
                .map(|a| (f64::from(a.element.z()), a.position))
                .collect();
            oracle::nuclear(a, b, kind, &charges)
        });
        compare("nuclear", &nuclear_gradient(&basis, &m, w), &expected);
    }
}
