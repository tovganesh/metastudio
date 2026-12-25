//! Coulomb matrices by density fitting: Eichkorn, Treutler, Öhm, Häser and Ahlrichs, Chem. Phys.
//! Lett. 240, 283 (1995), doi:10.1016/0009-2614(95)00621-A.
//!
//! The density is replaced by the combination of fitting functions P whose error repels itself the
//! least. Then J_μν = Σ (μν|P) c_P, where Σ (P|Q) c_Q = Σ (P|μν) D_μν.

use std::ops::Range;

use faer::{Mat, MatRef};
use meta_basis::{AngularKind, BasisSet, n_cart, n_sph};
use meta_ints::{EriEngine, ShellPairs};
use rayon::prelude::*;

use crate::ScfError;
use crate::jk::PRIMITIVE_CUTOFF;
use crate::orth::eigen;

/// Name of the fitting functions used by [`ScfOptions`](crate::ScfOptions).
pub(crate) const FITTING_SET: &str = "def2-universal-jfit";
/// Integrals whose contribution is estimated to be below this are left out. For 81 atoms, that
/// changes the Coulomb energy by about 1e-12 hartree.
const CUTOFF: f64 = 1e-12;
/// Combinations of fitting functions are left out when their repulsion with themselves is below
/// this, with that of each function scaled to 1. They cannot be told from rounding errors.
const DEPENDENT: f64 = 1e-10;
/// Shell pairs handled at once.
const CHUNK: usize = 16;

/// Computes Coulomb matrices of one basis set with one set of fitting functions.
pub struct RiJ {
    functions: usize,
    fitting_functions: usize,
    pairs: ShellPairs,
    /// The functions of both shells of each pair.
    ranges: Vec<[Range<usize>; 2]>,
    fitting: ShellPairs,
    fitting_ranges: Vec<Range<usize>>,
    /// X with XXᵀ the inverse of the repulsion between the fitting functions.
    half_inverse: Mat<f64>,
    /// Shell pairs of one class each.
    chunks: Vec<Range<usize>>,
}

impl RiJ {
    /// Prepares fitting with the functions of `aux`, which are taken to be Cartesian or spherical
    /// as those of `b` are.
    pub fn new(b: &BasisSet, aux: &BasisSet) -> Result<Self, ScfError> {
        if aux.is_empty() {
            return Err(ScfError::Unsupported {
                what: "density fitting needs at least one fitting function".to_string(),
            });
        }
        let aux = BasisSet::from_shells(aux.shells().to_vec(), b.kind());
        let pairs = ShellPairs::new(b, PRIMITIVE_CUTOFF);
        let fitting = ShellPairs::single(&aux, PRIMITIVE_CUTOFF);
        let chunks = pairs.groups().into_iter().flat_map(|group| {
            let end = group.end;
            group.step_by(CHUNK).map(move |i| i..end.min(i + CHUNK))
        });
        Ok(Self {
            functions: b.len(),
            fitting_functions: aux.len(),
            ranges: (0..pairs.len())
                .map(|i| <[usize; 2]>::from(pairs.pair(i)).map(|shell| functions(b, shell)))
                .collect(),
            fitting_ranges: (0..fitting.len())
                .map(|i| functions(&aux, fitting.pair(i).0))
                .collect(),
            half_inverse: half_inverse(&aux, &fitting)?,
            chunks: chunks.collect(),
            pairs,
            fitting,
        })
    }

    /// J of a symmetric density. Runs on the threads of the current rayon pool.
    ///
    /// # Panics
    /// If the density does not have one row and column per basis function.
    pub fn coulomb(&self, d: MatRef<f64>) -> Mat<f64> {
        let n = self.functions;
        assert_eq!(
            (d.nrows(), d.ncols()),
            (n, n),
            "the density must match the basis set"
        );
        let repulsion = self.repulsion(d);
        // Multiplying with the whole inverse would amplify rounding errors far more.
        let coefficients = &self.half_inverse * (self.half_inverse.transpose() * &repulsion);

        let largest: Vec<f64> = self
            .fitting_ranges
            .iter()
            .map(|range| {
                range
                    .clone()
                    .fold(0.0_f64, |m, p| m.max(coefficients[(p, 0)].abs()))
            })
            .collect();
        let blocks: Vec<Vec<(usize, Vec<f64>)>> = self
            .chunks
            .par_iter()
            .map(|chunk| {
                let mut blocks: Vec<(usize, Vec<f64>)> = chunk
                    .clone()
                    .map(|ab| {
                        (
                            ab,
                            vec![0.0; self.ranges[ab][0].len() * self.ranges[ab][1].len()],
                        )
                    })
                    .collect();
                self.integrals(
                    chunk,
                    |_, p| largest[p],
                    |ab, p, integrals| {
                        let block = &mut blocks[ab - chunk.start].1;
                        let functions = self.fitting_ranges[p].clone();
                        for (row, p) in integrals.chunks(block.len()).zip(functions) {
                            let coefficient = coefficients[(p, 0)];
                            for (sum, integral) in block.iter_mut().zip(row) {
                                *sum += coefficient * integral;
                            }
                        }
                    },
                );
                blocks
            })
            .collect();
        let mut coulomb = Mat::zeros(n, n);
        for (ab, block) in blocks.into_iter().flatten() {
            for ((i, j), value) in self.elements(ab).zip(block) {
                coulomb[(i, j)] = value;
                coulomb[(j, i)] = value;
            }
        }
        coulomb
    }

    /// Σ (P|μν) D_μν
    fn repulsion(&self, d: MatRef<f64>) -> Mat<f64> {
        let zeros = || Mat::<f64>::zeros(self.fitting_functions, 1);
        self.chunks
            .par_iter()
            .fold(zeros, |mut sum, chunk| {
                let weights: Vec<(Vec<f64>, f64)> = chunk
                    .clone()
                    .map(|ab| {
                        let (a, b) = self.pairs.pair(ab);
                        let twice = if a == b { 1.0 } else { 2.0 };
                        let block: Vec<f64> =
                            self.elements(ab).map(|(i, j)| twice * d[(i, j)]).collect();
                        let largest = block.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                        (block, largest)
                    })
                    .collect();
                self.integrals(
                    chunk,
                    |ab, _| weights[ab - chunk.start].1,
                    |ab, p, integrals| {
                        let block = &weights[ab - chunk.start].0;
                        let functions = self.fitting_ranges[p].clone();
                        for (row, p) in integrals.chunks(block.len()).zip(functions) {
                            let product: f64 = row.iter().zip(block).map(|(x, y)| x * y).sum();
                            sum[(p, 0)] += product;
                        }
                    },
                );
                sum
            })
            .reduce(zeros, |a, b| a + b)
    }

    /// Row and column of each element of a pair's block.
    fn elements(&self, ab: usize) -> impl Iterator<Item = (usize, usize)> + use<> {
        let [a, b] = self.ranges[ab].clone();
        a.flat_map(move |i| b.clone().map(move |j| (i, j)))
    }

    /// Computes (P|μν) for some shell pairs of one class and all shells P, except where the
    /// integrals times `weight` are negligible. `sink` gets the pair, P, and the integrals.
    fn integrals(
        &self,
        chunk: &Range<usize>,
        weight: impl Fn(usize, usize) -> f64,
        mut sink: impl FnMut(usize, usize, &[f64]),
    ) {
        let (bounds, fitting_bounds) = (self.pairs.schwarz(), self.fitting.schwarz());
        let mut engine = EriEngine::new(&BasisSet::from_shells(Vec::new(), AngularKind::Spherical));
        let mut quartets = Vec::new();
        for group in self.fitting.groups() {
            quartets.clear();
            for ab in chunk.clone() {
                for p in group.clone() {
                    if bounds[ab] * fitting_bounds[p] * weight(ab, p) > CUTOFF {
                        quartets.push((p as u32, ab as u32));
                    }
                }
            }
            engine.batch_between(
                &self.fitting,
                &self.pairs,
                &quartets,
                &mut |i, integrals| {
                    let (p, ab) = quartets[i];
                    sink(ab as usize, p as usize, integrals);
                },
            );
        }
    }
}

/// The functions of a shell.
fn functions(basis: &BasisSet, shell: usize) -> Range<usize> {
    let shell = &basis.shells()[shell];
    let size = match basis.kind() {
        AngularKind::Cartesian => n_cart(shell.l),
        AngularKind::Spherical => n_sph(shell.l),
    };
    shell.offset..shell.offset + size
}

/// X with XXᵀ the inverse of (P|Q), for the independent combinations of the fitting functions.
fn half_inverse(aux: &BasisSet, fitting: &ShellPairs) -> Result<Mat<f64>, ScfError> {
    let groups = fitting.groups();
    let rows: Vec<Vec<(usize, usize, Vec<f64>)>> = (0..fitting.len())
        .into_par_iter()
        .map(|p| {
            let mut engine = EriEngine::new(aux);
            let mut blocks = Vec::new();
            for group in &groups {
                let quartets: Vec<_> = group
                    .clone()
                    .filter(|&q| q <= p)
                    .map(|q| (p as u32, q as u32))
                    .collect();
                engine.batch(fitting, &quartets, &mut |i, block| {
                    blocks.push((p, quartets[i].1 as usize, block.to_vec()));
                });
            }
            blocks
        })
        .collect();
    let n = aux.len();
    let mut metric = Mat::<f64>::zeros(n, n);
    for (p, q, block) in rows.into_iter().flatten() {
        let [p, q] = [p, q].map(|shell| functions(aux, fitting.pair(shell).0));
        for (row, i) in block.chunks(q.len()).zip(p) {
            for (value, j) in row.iter().zip(q.clone()) {
                metric[(i, j)] = *value;
                metric[(j, i)] = *value;
            }
        }
    }

    let scale: Vec<f64> = (0..n).map(|i| 1.0 / metric[(i, i)].sqrt()).collect();
    let scaled = Mat::from_fn(n, n, |i, j| scale[i] * metric[(i, j)] * scale[j]);
    let (values, vectors) = eigen(scaled.as_ref(), "repulsion of the fitting functions")?;
    let dropped = values.iter().take_while(|&&v| v < DEPENDENT).count();
    Ok(Mat::from_fn(n, n - dropped, |i, j| {
        scale[i] * vectors[(i, j + dropped)] / values[j + dropped].sqrt()
    }))
}
