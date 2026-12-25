//! Derivatives with respect to the positions of the atoms, against finite differences.

mod common;

use common::{Random, size};
use faer::{Mat, MatRef};
use meta_basis::AngularKind::{self, Cartesian, Spherical};
use meta_basis::{BasisSet, Shell};
use meta_ints::{
    EriEngine, PairDensity, ShellPairs, eri_gradient, kinetic_gradient, nuclear_gradient, oracle,
    overlap_gradient,
};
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

/// A pair density with the symmetry of the integrals and no other.
struct Products<'a> {
    basis: &'a BasisSet,
    matrix: Mat<f64>,
}

impl PairDensity for Products<'_> {
    fn block(&self, a: usize, b: usize, c: usize, d: usize, out: &mut [f64]) {
        let shells = [a, b, c, d].map(|i| &self.basis.shells()[i]);
        let [a, b, c, d] = shells.map(|s| s.offset..s.offset + size(s.l, self.basis.kind()));
        let x = &self.matrix;
        let mut out = out.iter_mut();
        for i in a {
            for j in b.clone() {
                for k in c.clone() {
                    for l in d.clone() {
                        *out.next().unwrap() = x[(i, j)] * x[(k, l)]
                            + 0.3 * (x[(i, k)] * x[(j, l)] + x[(i, l)] * x[(j, k)]);
                    }
                }
            }
        }
        assert!(out.next().is_none());
    }

    fn bound(&self, _: usize, _: usize, _: usize, _: usize) -> f64 {
        1.6
    }
}

/// Σ Γ (μν|λσ) over all functions. The integrals themselves are tested in `eri.rs`.
fn two_electron(density: &Products, basis: &BasisSet) -> f64 {
    let pairs = ShellPairs::new(basis, 1e-16);
    let mut engine = EriEngine::new(basis);
    let mut sum = 0.0;
    let mut gamma = Vec::new();
    for i in 0..pairs.len() as u32 {
        for j in 0..=i {
            engine.batch(&pairs, &[(i, j)], &mut |_, block| {
                let ((a, b), (c, d)) = (pairs.pair(i as usize), pairs.pair(j as usize));
                gamma.resize(block.len(), 0.0);
                density.block(a, b, c, d, &mut gamma);
                let twice = |different: bool| if different { 2.0 } else { 1.0 };
                let weight = twice(a != b) * twice(c != d) * twice(i != j);
                let product: f64 = gamma.iter().zip(block).map(|(g, v)| g * v).sum();
                sum += weight * product;
            });
        }
    }
    sum
}

fn check_two_electron(list: &[(usize, u8)], kind: AngularKind, seed: u64) {
    let m = bent();
    let basis = BasisSet::from_shells(shells(&m, list, seed), kind);
    let density = Products {
        basis: &basis,
        matrix: Random(seed + 1).symmetric(basis.len()),
    };
    let pairs = ShellPairs::new(&basis, 1e-14);
    let gradient = eri_gradient(&basis, &pairs, &density, 1e-12, 3);
    let expected = differences(&m, |m| two_electron(&density, &basis.at(m)));
    compare(&format!("{list:?} {kind:?}"), &gradient, &expected);
}

#[test]
fn eri_gradient_matches_finite_difference() {
    let with_d = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (2, 0),
        (2, 1),
        (2, 2),
    ];
    let with_f = [(0, 0), (0, 3), (1, 1), (1, 3), (2, 2), (2, 3)];
    for kind in [Cartesian, Spherical] {
        check_two_electron(&with_d, kind, 21);
        check_two_electron(&with_f, kind, 31);
    }
}

#[test]
fn cutoff_only_leaves_out_what_is_small() {
    let m = bent();
    let list = [(0, 0), (0, 1), (1, 1), (1, 2), (2, 0)];
    let basis = BasisSet::from_shells(shells(&m, &list, 41), Cartesian);
    let density = Products {
        basis: &basis,
        matrix: Random(42).symmetric(basis.len()),
    };
    let pairs = ShellPairs::new(&basis, 1e-14);
    let run = |cutoff| eri_gradient(&basis, &pairs, &density, cutoff, 3);
    let (exact, coarse, nothing) = (run(0.0), run(1e-3), run(1e6));
    let difference = |a: &[[f64; 3]]| {
        let pairs = a.iter().flatten().zip(exact.iter().flatten());
        pairs.fold(0.0_f64, |m, (a, b)| m.max((a - b).abs()))
    };
    assert!(difference(&coarse) < 0.1);
    assert_eq!(nothing, vec![[0.0; 3]; 3]);
}

#[test]
fn threads_do_not_matter() {
    let m = bent();
    let list = [(0, 0), (0, 1), (1, 1), (1, 2), (2, 0)];
    let basis = BasisSet::from_shells(shells(&m, &list, 51), Cartesian);
    let density = Products {
        basis: &basis,
        matrix: Random(52).symmetric(basis.len()),
    };
    let pairs = ShellPairs::new(&basis, 1e-14);
    let run = |threads| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads);
        let pool = pool.build().unwrap();
        pool.install(|| eri_gradient(&basis, &pairs, &density, 1e-12, 3))
    };
    for (a, b) in run(1).iter().flatten().zip(run(8).iter().flatten()) {
        assert!((a - b).abs() <= 1e-11);
    }
}

#[test]
#[should_panic(expected = "up to f")]
fn g_functions_are_refused() {
    let m = bent();
    let basis = BasisSet::from_shells(shells(&m, &[(0, 4), (1, 0)], 61), Cartesian);
    let density = Products {
        basis: &basis,
        matrix: Random(62).symmetric(basis.len()),
    };
    eri_gradient(&basis, &ShellPairs::new(&basis, 1e-14), &density, 0.0, 3);
}
