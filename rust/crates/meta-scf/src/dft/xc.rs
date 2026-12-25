//! Integrals of a functional over the density.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use faer::linalg::matmul::matmul;
use faer::{Accum, Mat, MatRef, Par};
use meta_basis::BasisSet;
use meta_mol::Molecule;

use super::functional::{XcInput, XcOutput, evaluate};
use super::grid::{Partition, Scratch};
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
    owner: Vec<usize>,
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
                owner: chosen.iter().map(|i| grid.owner[*i] as usize).collect(),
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

    /// Gives all blocks to the threads. Returns what `finish` makes of each thread's worker.
    fn share_out<T: Send>(
        &self,
        densities: &[MatRef<f64>],
        order: Order,
        run: impl Fn(&mut Worker, &Block) + Sync,
        finish: impl Fn(Worker) -> T + Sync,
    ) -> Vec<T> {
        let n = self.functions;
        assert!(
            matches!(densities.len(), 1 | 2)
                && densities.iter().all(|d| (d.nrows(), d.ncols()) == (n, n)),
            "one or two densities of the size of the basis set are needed"
        );
        let next = AtomicUsize::new(0);
        rayon::broadcast(|_| {
            let mut worker = Worker::new(self, densities, order);
            while let Some(block) = self.blocks.get(next.fetch_add(1, Ordering::Relaxed)) {
                run(&mut worker, block);
            }
            finish(worker)
        })
    }

    /// Derivative of the energy with respect to the position of each atom of `m`, with the
    /// coefficients of the orbitals fixed. The points move with their atoms.
    pub(crate) fn gradient(&self, m: &Molecule, densities: &[MatRef<f64>]) -> Vec<[f64; 3]> {
        let order = if self.functional.needs_gradient() {
            Order::Second
        } else {
            Order::First
        };
        let partition = Partition::new(m);
        let parts = self.share_out(
            densities,
            order,
            |worker, block| worker.add_gradient(block, &partition),
            |worker| worker.gradient,
        );
        let mut sum = vec![[0.0; 3]; m.atoms().len()];
        for part in &parts {
            for (sum, value) in sum.iter_mut().flatten().zip(part.iter().flatten()) {
                *sum += value;
            }
        }
        sum
    }

    pub(crate) fn build(&self, densities: &[MatRef<f64>]) -> XcMatrix {
        let order = if self.functional.needs_gradient() {
            Order::First
        } else {
            Order::Value
        };
        let run = |worker: &mut Worker, block: &Block| worker.add_matrix(block);
        let parts = self.share_out(densities, order, run, |worker| worker.sum);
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
struct SpinDensity {
    rho: Vec<f64>,
    gradient: [Vec<f64>; 3],
    /// Functions times density matrix, a row for each point.
    contracted: Mat<f64>,
}

/// Densities of both spins, and the functional of them.
struct Local {
    /// Places of the block's functions in the whole basis set.
    functions: Vec<usize>,
    spins: [SpinDensity; 2],
    xc: XcOutput,
}

struct Worker<'a> {
    builder: &'a XcBuilder<'a>,
    densities: &'a [MatRef<'a, f64>],
    order: Order,
    values: Values,
    sum: XcMatrix,
    /// For each atom.
    gradient: Vec<[f64; 3]>,
    /// For each atom, the derivative of the logarithm of one weight.
    of_weight: Vec<[f64; 3]>,
    scratch: Scratch,
}

impl<'a> Worker<'a> {
    fn new(builder: &'a XcBuilder<'a>, densities: &'a [MatRef<'a, f64>], order: Order) -> Self {
        let n = builder.functions;
        Self {
            builder,
            densities,
            order,
            values: Values::default(),
            sum: XcMatrix {
                energy: 0.0,
                electrons: 0.0,
                potentials: vec![Mat::zeros(n, n); densities.len()],
            },
            gradient: Vec::new(),
            of_weight: Vec::new(),
            scratch: Scratch::default(),
        }
    }

    fn add_matrix(&mut self, block: &Block) {
        let local = self.local(block);
        let [up, down] = &local.spins;
        for (i, weight) in block.weights.iter().enumerate() {
            self.sum.energy += weight * local.xc.energy[i];
            self.sum.electrons += weight * (up.rho[i] + down.rho[i]);
        }
        for spin in 0..self.densities.len() {
            self.add_potential(spin, block, &local);
        }
    }

    /// One component of the functions, a row for each point.
    fn component(&self, component: usize, points: usize) -> MatRef<'_, f64> {
        let values = &self.values;
        MatRef::from_column_major_slice(&values.components[component], points, values.functions)
    }

    /// Evaluates the functions, the densities and the functional at the points of a block.
    fn local(&mut self, block: &Block) -> Local {
        let orbitals = &self.builder.orbitals;
        orbitals.evaluate(&block.points, &block.shells, self.order, &mut self.values);
        let shells = block.shells.iter();
        let functions: Vec<usize> = shells
            .flat_map(|&i| {
                let first = orbitals.shells()[i].offset;
                first..first + orbitals.size(i)
            })
            .collect();
        let points = block.points.len();
        // A density of paired electrons is shared equally by the spins.
        let share = 1.0 / (3 - self.densities.len()) as f64;
        let mut spins = self.densities.iter().map(|density| {
            let n = functions.len();
            let chosen = chosen(*density, &functions);
            let mut half = Mat::zeros(points, n);
            let values = self.component(0, points);
            matmul(&mut half, Accum::Replace, values, &chosen, share, Par::Seq);
            let mut out = SpinDensity {
                rho: row_products(values, half.as_ref(), 1.0),
                gradient: Default::default(),
                contracted: Mat::new(),
            };
            if self.builder.functional.needs_gradient() {
                out.gradient =
                    [1, 2, 3].map(|k| row_products(self.component(k, points), half.as_ref(), 2.0));
            }
            out.contracted = half;
            out
        });
        let up = spins.next().expect("there is at least one density");
        let down = spins.next().unwrap_or_else(|| SpinDensity {
            rho: up.rho.clone(),
            gradient: up.gradient.clone(),
            contracted: Mat::new(),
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
        let spins = [up, down];
        Local {
            functions,
            spins,
            xc,
        }
    }

    /// Functions and their derivatives, multiplied at each point with the weight and with the
    /// derivative of the energy with respect to the density and its gradient. The part of the
    /// density is multiplied with `share`.
    fn weighted(&self, spin: usize, block: &Block, local: &Local, share: f64) -> Mat<f64> {
        let points = block.points.len();
        let mut weighted = Mat::<f64>::zeros(points, local.functions.len());
        let mut add = |values: MatRef<f64>, potential: &[f64], share: f64| {
            for (j, mut column) in weighted.as_mut().col_iter_mut().enumerate() {
                for (i, (v, w)) in potential.iter().zip(&block.weights).enumerate() {
                    column[i] += share * v * w * values[(i, j)];
                }
            }
        };
        add(self.component(0, points), &local.xc.v_rho[spin], share);
        if self.builder.functional.needs_gradient() {
            for k in 0..3 {
                let along = local.gradient_potential(spin, k);
                add(self.component(1 + k, points), &along, 1.0);
            }
        }
        weighted
    }

    fn add_potential(&mut self, spin: usize, block: &Block, local: &Local) {
        let functions = &local.functions;
        let n = functions.len();
        // The transpose has the other half of the part with the values.
        let weighted = self.weighted(spin, block, local, 0.5);
        let mut part = Mat::zeros(n, n);
        let values = self.component(0, block.points.len()).transpose();
        matmul(&mut part, Accum::Replace, values, &weighted, 1.0, Par::Seq);
        let potential = &mut self.sum.potentials[spin];
        for (j, &column) in functions.iter().enumerate() {
            for (i, &row) in functions.iter().enumerate() {
                potential[(row, column)] += part[(i, j)];
            }
        }
    }

    fn add_gradient(&mut self, block: &Block, partition: &Partition) {
        let atoms = partition.atoms();
        self.gradient.resize(atoms, [0.0; 3]);
        self.of_weight.resize(atoms, [0.0; 3]);
        let local = self.local(block);
        for spin in 0..self.densities.len() {
            self.add_moving_functions(spin, block, &local);
        }
        for (i, weight) in block.weights.iter().enumerate() {
            let energy = weight * local.xc.energy[i];
            if energy == 0.0 {
                continue;
            }
            partition.share_gradient(
                block.points[i],
                block.owner[i],
                &mut self.scratch,
                &mut self.of_weight,
            );
            let pairs = self.gradient.iter_mut().zip(&self.of_weight);
            for (sum, value) in pairs.flat_map(|(a, b)| a.iter_mut().zip(b)) {
                *sum += energy * value;
            }
        }
    }

    /// Adds the change of the energy when functions move over the points: with their own atom,
    /// and the other way with the atom of the point.
    fn add_moving_functions(&mut self, spin: usize, block: &Block, local: &Local) {
        let points = block.points.len();
        let n = local.functions.len();
        // Two for the functions on either side of the density matrix, and two again if this is
        // one of two equal spins.
        let electrons = (3 - self.densities.len()) as f64;
        let factor = -2.0 * electrons;
        let chosen = chosen(self.densities[spin], &local.functions);
        let weighted = self.weighted(spin, block, local, 1.0);
        let mut turned = Mat::<f64>::zeros(points, n);
        let share = 1.0 / electrons;
        matmul(
            &mut turned,
            Accum::Replace,
            &weighted,
            &chosen,
            share,
            Par::Seq,
        );
        let along = if self.builder.functional.needs_gradient() {
            Some([0, 1, 2].map(|k| {
                let pairs = local.gradient_potential(spin, k).into_iter();
                let weighted = pairs.zip(&block.weights).map(|(v, w)| v * w);
                weighted.collect::<Vec<f64>>()
            }))
        } else {
            None
        };

        let contracted = &local.spins[spin].contracted;
        let mut of_point = vec![[0.0; 3]; points];
        let mut place = 0;
        for &shell in &block.shells {
            let atom = self.builder.orbitals.shells()[shell].atom;
            let size = self.builder.orbitals.size(shell);
            for j in place..place + size {
                for k in 0..3 {
                    let slope = self.component(1 + k, points);
                    let mut sum = 0.0;
                    for (i, of_point) in of_point.iter_mut().enumerate() {
                        let mut value = slope[(i, j)] * turned[(i, j)];
                        if let Some(along) = &along {
                            let curved: f64 = (0..3)
                                .map(|m| {
                                    along[m][i] * self.component(SECOND_OF[k][m], points)[(i, j)]
                                })
                                .sum();
                            value += curved * contracted[(i, j)];
                        }
                        let value = factor * value;
                        sum += value;
                        of_point[k] -= value;
                    }
                    self.gradient[atom][k] += sum;
                }
            }
            place += size;
        }
        for (owner, value) in block.owner.iter().zip(of_point) {
            for k in 0..3 {
                self.gradient[*owner][k] += value[k];
            }
        }
    }
}

/// Where [`Values`] has the second derivative for two directions.
const SECOND_OF: [[usize; 3]; 3] = [[4, 5, 6], [5, 7, 8], [6, 8, 9]];

/// The rows and columns of some functions.
fn chosen(density: MatRef<f64>, functions: &[usize]) -> Mat<f64> {
    let n = functions.len();
    Mat::from_fn(n, n, |i, j| density[(functions[i], functions[j])])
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
