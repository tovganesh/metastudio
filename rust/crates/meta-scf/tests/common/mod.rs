//! Shared by the tests; not every test file uses all of it.
#![allow(dead_code)]

use faer::Mat;
use meta_mol::{Atom, Element, Molecule};

pub fn molecule(atoms: &[(&str, [f64; 3])], charge: i32, multiplicity: u32) -> Molecule {
    let atoms = atoms
        .iter()
        .map(|&(symbol, position)| Atom {
            element: Element::from_symbol(symbol).unwrap(),
            position,
        })
        .collect();
    Molecule::new(atoms, charge, multiplicity).unwrap()
}

pub const WATER: [(&str, [f64; 3]); 3] = [
    ("O", [0.0, -0.143225816552, 0.0]),
    ("H", [1.638036840407, 1.136548822547, 0.0]),
    ("H", [-1.638036840407, 1.136548822547, 0.0]),
];

pub fn water() -> Molecule {
    molecule(&WATER, 0, 1)
}

/// A symmetric matrix with elements from -1 to 1, the same one for the same seed.
pub fn random_symmetric(n: usize, seed: u64) -> Mat<f64> {
    let mut state = seed;
    let mut matrix = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..=i {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let value = (state >> 11) as f64 / (1_u64 << 52) as f64 - 1.0;
            matrix[(i, j)] = value;
            matrix[(j, i)] = value;
        }
    }
    matrix
}

pub fn largest_difference(a: &Mat<f64>, b: &Mat<f64>) -> f64 {
    assert_eq!((a.nrows(), a.ncols()), (b.nrows(), b.ncols()));
    let mut largest = 0.0;
    for j in 0..a.ncols() {
        for i in 0..a.nrows() {
            let difference = (a[(i, j)] - b[(i, j)]).abs();
            // f64::max would drop a NaN.
            assert!(!difference.is_nan(), "not a number at ({i}, {j})");
            largest = f64::max(largest, difference);
        }
    }
    largest
}
