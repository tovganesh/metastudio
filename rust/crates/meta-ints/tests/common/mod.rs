//! Shared by the integral tests; not every test file uses all of it.
#![allow(dead_code)]

use faer::Mat;
use meta_basis::AngularKind::{self, Cartesian, Spherical};
use meta_basis::{Shell, n_cart, n_sph};
use meta_ints::oracle;
use meta_mol::{Atom, Element, Molecule};

/// A small fixed sequence of numbers from 0 to 1.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    pub fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    /// A point within 6 bohr of any other one from here.
    pub fn center(&mut self) -> [f64; 3] {
        [0; 3].map(|_| self.between(0.0, 3.4))
    }

    /// A normalized shell with exponents from 0.1 to 50 and one to three primitives.
    pub fn shell(&mut self, l: u8, center: [f64; 3]) -> Shell {
        let primitives = 1 + (3.0 * self.next()) as usize;
        let mut shell = Shell {
            atom: 0,
            l,
            center,
            exps: (0..primitives)
                .map(|_| 0.1 * 500_f64.powf(self.next()))
                .collect(),
            coefs: (0..primitives).map(|_| self.between(0.2, 1.0)).collect(),
            offset: 0,
        };
        let norm = oracle::overlap(&shell, &shell, Cartesian)[0].sqrt();
        shell.coefs.iter_mut().for_each(|c| *c /= norm);
        shell
    }

    pub fn symmetric(&mut self, n: usize) -> Mat<f64> {
        let mut matrix = Mat::zeros(n, n);
        for i in 0..n {
            for j in 0..=i {
                let value = self.between(-1.0, 1.0);
                matrix[(i, j)] = value;
                matrix[(j, i)] = value;
            }
        }
        matrix
    }
}

/// Number of functions in a shell.
pub fn size(l: u8, kind: AngularKind) -> usize {
    match kind {
        Cartesian => n_cart(l),
        Spherical => n_sph(l),
    }
}

pub fn water() -> Molecule {
    let atom = |symbol, position| Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position,
    };
    let atoms = vec![
        atom("O", [0.0, -0.143225816552, 0.0]),
        atom("H", [1.638036840407, 1.136548822547, 0.0]),
        atom("H", [-1.638036840407, 1.136548822547, 0.0]),
    ];
    Molecule::new(atoms, 0, 1).unwrap()
}
