//! Integrals of a functional over the density.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use faer::linalg::matmul::matmul;
use faer::{Accum, Mat, MatRef, Par};
use meta_basis::BasisSet;

use super::functional::{XcInput, XcOutput, evaluate};
use super::orbitals::{Orbitals, Order, Values};
use super::{Functional, Grid};

/// Most points in a block.
const BLOCK: usize = 128;

/// Exchange-correlation energy of some densities, without exact exchange.
#[derive(Clone, Debug)]
pub struct XcMatrix {
    /// In hartree.
    pub energy: f64,
    /// Integral of the density, which should be the number of electrons.
    pub electrons: f64,
    /// Derivative of the energy with respect to each density matrix.
    pub potentials: Vec<Mat<f64>>,
}

/// Integrates a functional over a grid. `densities` is that of all electrons if they are paired,
/// otherwise alpha and beta. Runs on the threads of the current rayon pool.
///
/// # Panics
/// If there are not one or two densities, or their size is not that of the basis set.
pub fn xc_matrix(b: &BasisSet, g: &Grid, f: Functional, densities: &[MatRef<f64>]) -> XcMatrix {
    XcBuilder::new(b, g, f).build(densities)
}

/// A functional and a grid, prepared for many densities.
pub(crate) struct XcBuilder<'a> {
    orbitals: Orbitals<'a>,
    functions: usize,
    functional: Functional,
    blocks: Vec<Block>,
}

/// Points that are close together.
struct Block {
    points: Vec<[f64; 3]>,
    weights: Vec<f64>,
    /// The shells that are not negligible at all points.
    shells: Vec<usize>,
}

impl<'a> XcBuilder<'a> {
    pub(crate) fn new(basis: &'a BasisSet, grid: &Grid, functional: Functional) -> Self {
        let orbitals = Orbitals::new(basis);
        let mut order: Vec<usize> = (0..grid.points.len()).collect();
        let mut ranges = Vec::new();
        divide(&grid.points, &mut order, 0, &mut ranges);
        let blocks = ranges.into_iter().map(|range| {
            let chosen = &order[range];
            let points: Vec<[f64; 3]> = chosen.iter().map(|i| grid.points[*i]).collect();
            let (low, high) = corners(points.iter());
            Block {
                weights: chosen.iter().map(|i| grid.weights[*i]).collect(),
                shells: orbitals.near(low, high),
                points,
            }
        });
        let blocks = blocks.filter(|block| !block.shells.is_empty()).collect();
        Self {
            functions: basis.len(),
            functional,
            blocks,
            orbitals,
        }
    }

    pub(crate) fn build(&self, densities: &[MatRef<f64>]) -> XcMatrix {
        let n = self.functions;
        assert!(
            matches!(densities.len(), 1 | 2)
                && densities.iter().all(|d| (d.nrows(), d.ncols()) == (n, n)),
            "one or two densities of the size of the basis set are needed"
        );
        let next = AtomicUsize::new(0);
        let parts = rayon::broadcast(|_| {
            let mut worker = Worker::new(self, densities);
            while let Some(block) = self.blocks.get(next.fetch_add(1, Ordering::Relaxed)) {
                worker.run(block);
            }
            worker.sum
        });
        let mut parts = parts.into_iter();
        let mut sum = parts.next().expect("a pool has at least one thread");
        for part in parts {
            sum.energy += part.energy;
            sum.electrons += part.electrons;
            for (sum, part) in sum.potentials.iter_mut().zip(&part.potentials) {
                *sum += part;
            }
        }
        // The workers leave out the transpose.
        for potential in &mut sum.potentials {
            *potential = &*potential + potential.transpose();
        }
        sum
    }
}

/// Halves a set of points across its longest side until the parts are small.
fn divide(points: &[[f64; 3]], order: &mut [usize], start: usize, ranges: &mut Vec<Range<usize>>) {
    if order.is_empty() {
        return;
    }
    if order.len() <= BLOCK {
        ranges.push(start..start + order.len());
        return;
    }
    let (low, high) = corners(order.iter().map(|i| &points[*i]));
    let side = |k: usize| high[k] - low[k];
    let axis = (1..3).fold(0, |best, k| if side(k) > side(best) { k } else { best });
    // Full blocks, except the last one.
    let middle = (order.len().div_ceil(BLOCK) / 2) * BLOCK;
    order.select_nth_unstable_by(middle, |a, b| points[*a][axis].total_cmp(&points[*b][axis]));
    let (left, right) = order.split_at_mut(middle);
    divide(points, left, start, ranges);
    divide(points, right, start + middle, ranges);
}

fn corners<'p>(points: impl Iterator<Item = &'p [f64; 3]>) -> ([f64; 3], [f64; 3]) {
    let start = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    points.fold(start, |(low, high), p| {
        (
            [0, 1, 2].map(|k| low[k].min(p[k])),
            [0, 1, 2].map(|k| high[k].max(p[k])),
        )
    })
}

/// The density of one spin at the points of a block, and its gradient.
#[derive(Default)]
struct SpinDensity {
    rho: Vec<f64>,
    gradient: [Vec<f64>; 3],
}

/// Densities of both spins, and the functional of them.
struct Local {
    spins: [SpinDensity; 2],
    xc: XcOutput,
}

struct Worker<'a> {
    builder: &'a XcBuilder<'a>,
    densities: &'a [MatRef<'a, f64>],
    order: Order,
    values: Values,
    sum: XcMatrix,
}

impl<'a> Worker<'a> {
    fn new(builder: &'a XcBuilder<'a>, densities: &'a [MatRef<'a, f64>]) -> Self {
        let n = builder.functions;
        Self {
            builder,
            densities,
            order: if builder.functional.needs_gradient() {
                Order::First
            } else {
                Order::Value
            },
            values: Values::default(),
            sum: XcMatrix {
                energy: 0.0,
                electrons: 0.0,
                potentials: vec![Mat::zeros(n, n); densities.len()],
            },
        }
    }

    fn run(&mut self, block: &Block) {
        let orbitals = &self.builder.orbitals;
        orbitals.evaluate(&block.points, &block.shells, self.order, &mut self.values);
        // Places of the block's functions in the whole basis set.
        let shells = block.shells.iter();
        let functions: Vec<usize> = shells
            .flat_map(|&i| {
                let first = orbitals.shells()[i].offset;
                first..first + orbitals.size(i)
            })
            .collect();
        let local = self.local(block.points.len(), &functions);

        let [up, down] = &local.spins;
        for (i, weight) in block.weights.iter().enumerate() {
            self.sum.energy += weight * local.xc.energy[i];
            self.sum.electrons += weight * (up.rho[i] + down.rho[i]);
        }
        for spin in 0..self.densities.len() {
            self.add_potential(spin, block, &functions, &local);
        }
    }

    /// One component of the functions, a row for each point.
    fn component(&self, component: usize, points: usize) -> MatRef<'_, f64> {
        let values = &self.values;
        MatRef::from_column_major_slice(&values.components[component], points, values.functions)
    }

    fn local(&self, points: usize, functions: &[usize]) -> Local {
        // A density of paired electrons is shared equally by the spins.
        let share = 1.0 / (3 - self.densities.len()) as f64;
        let mut spins = self.densities.iter().map(|density| {
            let n = functions.len();
            let chosen = Mat::from_fn(n, n, |i, j| density[(functions[i], functions[j])]);
            let mut half = Mat::zeros(points, n);
            let values = self.component(0, points);
            matmul(&mut half, Accum::Replace, values, &chosen, share, Par::Seq);
            let mut out = SpinDensity {
                rho: row_products(values, half.as_ref(), 1.0),
                gradient: Default::default(),
            };
            if self.order >= Order::First {
                out.gradient =
                    [1, 2, 3].map(|k| row_products(self.component(k, points), half.as_ref(), 2.0));
            }
            out
        });
        let up = spins.next().unwrap_or_default();
        let down = spins.next().unwrap_or_else(|| SpinDensity {
            rho: up.rho.clone(),
            gradient: up.gradient.clone(),
        });
        let product = |a: &SpinDensity, b: &SpinDensity| -> Vec<f64> {
            let at = |i: usize| (0..3).map(|k| a.gradient[k][i] * b.gradient[k][i]).sum();
            (0..a.gradient[0].len()).map(at).collect()
        };
        let sigma = [
            product(&up, &up),
            product(&up, &down),
            product(&down, &down),
        ];
        let input = XcInput {
            rho: [&up.rho, &down.rho],
            sigma: [&sigma[0], &sigma[1], &sigma[2]],
        };
        let xc = evaluate(self.builder.functional, &input);
        Local {
            spins: [up, down],
            xc,
        }
    }

    fn add_potential(&mut self, spin: usize, block: &Block, functions: &[usize], local: &Local) {
        let points = block.points.len();
        let n = functions.len();
        // Half of the part with the values; the transpose has the other half.
        let from_rho: Vec<f64> = (0..points)
            .map(|i| 0.5 * block.weights[i] * local.xc.v_rho[spin][i])
            .collect();
        let mut weighted = Mat::<f64>::zeros(points, n);
        let mut add = |values: MatRef<f64>, factors: &[f64]| {
            for (j, mut column) in weighted.as_mut().col_iter_mut().enumerate() {
                for (i, factor) in factors.iter().enumerate() {
                    column[i] += factor * values[(i, j)];
                }
            }
        };
        add(self.component(0, points), &from_rho);
        if self.order >= Order::First {
            for k in 0..3 {
                let along = local.gradient_potential(spin, k);
                let pairs = along.iter().zip(&block.weights);
                let factors: Vec<f64> = pairs.map(|(v, w)| v * w).collect();
                add(self.component(1 + k, points), &factors);
            }
        }
        let mut part = Mat::zeros(n, n);
        let values = self.component(0, points).transpose();
        matmul(&mut part, Accum::Replace, values, &weighted, 1.0, Par::Seq);
        let potential = &mut self.sum.potentials[spin];
        for (j, &column) in functions.iter().enumerate() {
            for (i, &row) in functions.iter().enumerate() {
                potential[(row, column)] += part[(i, j)];
            }
        }
    }
}

impl Local {
    /// Derivative of the energy density with respect to one direction of a spin's gradient.
    fn gradient_potential(&self, spin: usize, axis: usize) -> Vec<f64> {
        let same = &self.xc.v_sigma[2 * spin];
        let mixed = &self.xc.v_sigma[1];
        let own = &self.spins[spin].gradient[axis];
        let other = &self.spins[1 - spin].gradient[axis];
        (0..own.len())
            .map(|i| 2.0 * same[i] * own[i] + mixed[i] * other[i])
            .collect()
    }
}

/// For each row, the scalar product of the two matrices' rows.
fn row_products(a: MatRef<f64>, b: MatRef<f64>, factor: f64) -> Vec<f64> {
    let mut sums = vec![0.0; a.nrows()];
    for (a, b) in a.col_iter().zip(b.col_iter()) {
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum += factor * a[i] * b[i];
        }
    }
    sums
}
