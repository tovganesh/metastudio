//! Coulomb and exchange matrices, from integrals that are computed when needed and never stored.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use faer::{Mat, MatRef};
use meta_basis::{AngularKind, BasisSet, MAX_L, n_cart, n_sph};
use meta_ints::{EriEngine, ShellPairs};

pub(crate) const PRIMITIVE_CUTOFF: f64 = 1e-14;
/// Quartets handed to the integral code at once.
const BATCH: usize = 128;
/// The work is cut into about this many tasks for each thread.
const TASKS_PER_THREAD: f64 = 40.0;

/// Shell quartets whose largest contribution to the matrix is estimated to be below these are
/// left out. Zero leaves out nothing but exact zeros.
#[derive(Clone, Copy, Debug)]
pub struct JkThresholds {
    pub coulomb: f64,
    pub exchange: f64,
}

impl Default for JkThresholds {
    fn default() -> Self {
        Self {
            coulomb: 1e-11,
            exchange: 1e-10,
        }
    }
}

/// Builds J and K for one molecule and basis set.
pub struct JkBuilder<'a> {
    basis: &'a BasisSet,
    pairs: ShellPairs,
    thresholds: JkThresholds,
    groups: Vec<Group>,
    computed: AtomicU64,
}

/// Shell pairs that make good batches, those with the largest integrals first.
struct Group {
    pairs: Vec<u32>,
    /// Schwarz bound of each.
    bounds: Vec<f64>,
    /// Estimated share of a pair in the cost of a quartet.
    cost: f64,
}

/// Quartets of some pairs from one group with all matching pairs of another.
struct Task {
    bra: usize,
    ket: usize,
    range: Range<usize>,
    cost: f64,
}

/// Symmetric matrices by rows, with the largest element of each shell block.
struct Densities {
    matrices: Vec<Vec<f64>>,
    /// Over all matrices.
    largest: Vec<f64>,
    shells: usize,
}

impl Densities {
    fn of_block(&self, a: usize, b: usize) -> f64 {
        self.largest[a * self.shells + b]
    }
}

/// One thread's matrices.
struct Accumulator {
    coulomb: Vec<Vec<f64>>,
    exchange: Vec<Vec<f64>>,
}

#[derive(Clone, Copy)]
struct Wanted {
    coulomb: bool,
    exchange: bool,
}

impl<'a> JkBuilder<'a> {
    pub fn new(basis: &'a BasisSet, thresholds: JkThresholds) -> Self {
        let pairs = ShellPairs::new(basis, PRIMITIVE_CUTOFF);
        let schwarz = pairs.schwarz();
        let groups = pairs
            .groups()
            .into_iter()
            .map(|range| {
                let (a, b) = pairs.pair(range.start);
                let functions = n_cart(basis.shells()[a].l) * n_cart(basis.shells()[b].l);
                let cost = (functions * (1 + pairs.primitive_count(range.start))) as f64;
                let mut order: Vec<u32> = range.map(|i| i as u32).collect();
                order.sort_by(|&i, &j| schwarz[j as usize].total_cmp(&schwarz[i as usize]));
                Group {
                    bounds: order.iter().map(|&i| schwarz[i as usize]).collect(),
                    pairs: order,
                    cost,
                }
            })
            .collect();
        Self {
            basis,
            groups,
            thresholds,
            computed: AtomicU64::new(0),
            pairs,
        }
    }

    /// J and K of each density, which must be symmetric: J_μν = Σ D_λσ (μν|λσ) and
    /// K_μν = Σ D_λσ (μλ|νσ). K is `None` when `exchange` is false.
    ///
    /// Runs on the threads of the current rayon pool.
    ///
    /// # Panics
    /// If a density does not have one row and column per basis function.
    pub fn build(
        &self,
        densities: &[MatRef<f64>],
        exchange: bool,
    ) -> Vec<(Mat<f64>, Option<Mat<f64>>)> {
        self.computed.store(0, Ordering::Relaxed);
        if densities.is_empty() {
            return Vec::new();
        }
        let densities = self.densities(densities);
        let tasks = self.tasks(&densities, exchange);
        let next = AtomicUsize::new(0);
        let results = rayon::broadcast(|_| {
            let mut worker = Worker::new(self, &densities, exchange);
            while let Some(task) = tasks.get(next.fetch_add(1, Ordering::Relaxed)) {
                worker.run(task);
            }
            self.computed.fetch_add(worker.computed, Ordering::Relaxed);
            worker.sums
        });
        self.collect(results, densities.matrices.len(), exchange)
    }

    /// Shell quartets computed by the last call of [`build`](Self::build).
    pub fn computed_quartets(&self) -> u64 {
        self.computed.load(Ordering::Relaxed)
    }

    /// Distinct shell quartets of the basis set.
    pub fn all_quartets(&self) -> u64 {
        let shells = self.basis.shells().len() as u64;
        let pairs = shells * (shells + 1) / 2;
        pairs * (pairs + 1) / 2
    }

    fn densities(&self, densities: &[MatRef<f64>]) -> Densities {
        let n = self.basis.len();
        let matrices: Vec<Vec<f64>> = densities
            .iter()
            .map(|d| {
                assert_eq!(
                    (d.nrows(), d.ncols()),
                    (n, n),
                    "the density must match the basis set"
                );
                (0..n * n).map(|i| d[(i / n, i % n)]).collect()
            })
            .collect();
        let shells = self.basis.shells().len();
        let ranges: Vec<Range<usize>> = (0..shells).map(|i| self.functions(i)).collect();
        let mut largest = vec![0.0_f64; shells * shells];
        for matrix in &matrices {
            for (a, rows) in ranges.iter().enumerate() {
                for row in rows.clone() {
                    for (b, columns) in ranges.iter().enumerate() {
                        let slot = &mut largest[a * shells + b];
                        for value in &matrix[row * n + columns.start..row * n + columns.end] {
                            *slot = slot.max(value.abs());
                        }
                    }
                }
            }
        }
        Densities {
            matrices,
            largest,
            shells,
        }
    }

    /// The functions of a shell.
    fn functions(&self, shell: usize) -> Range<usize> {
        let shell = &self.basis.shells()[shell];
        let size = match self.basis.kind() {
            AngularKind::Cartesian => n_cart(shell.l),
            AngularKind::Spherical => n_sph(shell.l),
        };
        shell.offset..shell.offset + size
    }

    /// Below this, a product of two Schwarz bounds cannot matter whatever the density block.
    fn smallest_product(&self, densities: &Densities, exchange: bool) -> f64 {
        let threshold = if exchange {
            self.thresholds.coulomb.min(self.thresholds.exchange)
        } else {
            self.thresholds.coulomb
        };
        let largest = densities.largest.iter().fold(0.0_f64, |m, d| m.max(*d));
        // Infinite or NaN for a zero density; then nothing is larger, as it should be.
        threshold / largest
    }

    /// Cuts the work into pieces of similar cost, the most expensive first.
    fn tasks(&self, densities: &Densities, exchange: bool) -> Vec<Task> {
        let smallest = self.smallest_product(densities, exchange);
        let mut lines = Vec::new();
        for (g, bra) in self.groups.iter().enumerate() {
            for (h, ket) in self.groups[..=g].iter().enumerate() {
                let costs: Vec<f64> = (0..bra.pairs.len())
                    .map(|i| matching(bra, ket, g == h, i, smallest) as f64 * bra.cost * ket.cost)
                    .collect();
                lines.push((g, h, costs));
            }
        }
        let total: f64 = lines.iter().flat_map(|(_, _, costs)| costs).sum();
        let target = total / (TASKS_PER_THREAD * rayon::current_num_threads() as f64);

        let mut tasks = Vec::new();
        for (bra, ket, costs) in lines {
            let (mut start, mut cost) = (0, 0.0);
            for (i, c) in costs.iter().enumerate() {
                cost += c;
                if cost > target || i + 1 == costs.len() {
                    if cost > 0.0 {
                        let range = start..i + 1;
                        tasks.push(Task {
                            bra,
                            ket,
                            range,
                            cost,
                        });
                    }
                    (start, cost) = (i + 1, 0.0);
                }
            }
        }
        tasks.sort_by(|x, y| y.cost.total_cmp(&x.cost));
        tasks
    }

    /// Adds up the threads' matrices and restores the symmetry.
    fn collect(
        &self,
        results: Vec<Accumulator>,
        count: usize,
        exchange: bool,
    ) -> Vec<(Mat<f64>, Option<Mat<f64>>)> {
        let n = self.basis.len();
        // Each matrix element was found from one of up to eight equivalent integrals.
        let symmetric = |parts: Vec<&Vec<f64>>, share: f64| {
            let mut sum = vec![0.0; n * n];
            for part in parts {
                for (total, value) in sum.iter_mut().zip(part) {
                    *total += value;
                }
            }
            Mat::from_fn(n, n, |i, j| share * (sum[i * n + j] + sum[j * n + i]))
        };
        (0..count)
            .map(|d| {
                let coulomb = results.iter().map(|r| &r.coulomb[d]).collect();
                let coulomb = symmetric(coulomb, 0.25);
                let exchange = exchange.then(|| {
                    let exchange = results.iter().map(|r| &r.exchange[d]).collect();
                    symmetric(exchange, 0.125)
                });
                (coulomb, exchange)
            })
            .collect()
    }
}

/// How many pairs of `ket`, from the first, pair `i` of `bra` has to be combined with.
fn matching(bra: &Group, ket: &Group, same: bool, i: usize, smallest: f64) -> usize {
    let bound = bra.bounds[i];
    let count = ket.bounds.partition_point(|b| bound * b > smallest);
    // Each quartet once.
    if same { count.min(i + 1) } else { count }
}

struct Worker<'a> {
    builder: &'a JkBuilder<'a>,
    densities: &'a Densities,
    exchange: bool,
    smallest: f64,
    engine: EriEngine,
    quartets: Vec<(u32, u32)>,
    wanted: Vec<Wanted>,
    sums: Accumulator,
    computed: u64,
}

impl<'a> Worker<'a> {
    fn new(builder: &'a JkBuilder<'a>, densities: &'a Densities, exchange: bool) -> Self {
        let zeros = || vec![vec![0.0; builder.basis.len().pow(2)]; densities.matrices.len()];
        Self {
            builder,
            densities,
            exchange,
            smallest: builder.smallest_product(densities, exchange),
            engine: EriEngine::new(builder.basis),
            quartets: Vec::with_capacity(BATCH),
            wanted: Vec::with_capacity(BATCH),
            sums: Accumulator {
                coulomb: zeros(),
                exchange: if exchange { zeros() } else { Vec::new() },
            },
            computed: 0,
        }
    }

    fn run(&mut self, task: &Task) {
        let builder = self.builder;
        let (bra, ket) = (&builder.groups[task.bra], &builder.groups[task.ket]);
        let density = |a, b| self.densities.of_block(a, b);
        for i in task.range.clone() {
            let ab = bra.pairs[i];
            let (a, b) = builder.pairs.pair(ab as usize);
            let count = matching(bra, ket, task.bra == task.ket, i, self.smallest);
            for (&cd, bound) in ket.pairs[..count].iter().zip(&ket.bounds) {
                let bound = bound * bra.bounds[i];
                let (c, d) = builder.pairs.pair(cd as usize);
                let coulomb = density(a, b).max(density(c, d));
                let wanted = Wanted {
                    coulomb: bound * coulomb > builder.thresholds.coulomb,
                    exchange: self.exchange && {
                        let bra = density(a, c).max(density(a, d));
                        let ket = density(b, c).max(density(b, d));
                        bound * bra.max(ket) > builder.thresholds.exchange
                    },
                };
                if wanted.coulomb || wanted.exchange {
                    self.quartets.push((ab, cd));
                    self.wanted.push(wanted);
                    if self.quartets.len() == BATCH {
                        self.flush();
                    }
                }
            }
        }
        self.flush();
    }

    /// Computes the waiting quartets and adds their contributions.
    fn flush(&mut self) {
        let (builder, densities) = (self.builder, self.densities);
        let n = builder.basis.len();
        let Self {
            engine,
            quartets,
            wanted,
            sums,
            ..
        } = self;
        engine.batch(&builder.pairs, quartets, &mut |index, block| {
            let (ab, cd) = quartets[index];
            let (a, b) = builder.pairs.pair(ab as usize);
            let (c, d) = builder.pairs.pair(cd as usize);
            // How many equivalent quartets this one stands for.
            let twice = |different: bool| if different { 2.0 } else { 1.0 };
            let weight = twice(a != b) * twice(c != d) * twice(ab != cd);
            let shells = [a, b, c, d].map(|i| builder.functions(i));
            for (i, density) in densities.matrices.iter().enumerate() {
                if wanted[index].coulomb {
                    add_coulomb(n, &shells, weight, block, density, &mut sums.coulomb[i]);
                }
                if wanted[index].exchange {
                    add_exchange(n, &shells, weight, block, density, &mut sums.exchange[i]);
                }
            }
        });
        self.computed += self.quartets.len() as u64;
        self.quartets.clear();
        self.wanted.clear();
    }
}

fn add_coulomb(
    n: usize,
    [a, b, c, d]: &[Range<usize>; 4],
    weight: f64,
    block: &[f64],
    density: &[f64],
    sum: &mut [f64],
) {
    let size = c.len() * d.len();
    let mut rows = block.chunks_exact(size);
    for i in a.clone() {
        for (j, row) in b.clone().zip(&mut rows) {
            let from_bra = weight * density[i * n + j];
            let mut to_bra = 0.0;
            for (k, values) in c.clone().zip(row.chunks_exact(d.len())) {
                let place = k * n + d.start..k * n + d.end;
                for (value, density) in values.iter().zip(&density[place.clone()]) {
                    to_bra += value * density;
                }
                for (value, slot) in values.iter().zip(&mut sum[place]) {
                    *slot += value * from_bra;
                }
            }
            sum[i * n + j] += weight * to_bra;
        }
    }
}

fn add_exchange(
    n: usize,
    [a, b, c, d]: &[Range<usize>; 4],
    weight: f64,
    block: &[f64],
    density: &[f64],
    sum: &mut [f64],
) {
    /// Functions of the largest shell.
    const MOST: usize = (MAX_L as usize + 1) * (MAX_L as usize + 2) / 2;
    let mut lines = block.chunks_exact(d.len());
    for i in a.clone() {
        let density_ad = &density[i * n + d.start..i * n + d.end];
        // Kept aside, since rows i and j can be the same.
        let mut sum_ad = [0.0; MOST];
        let sum_ad = &mut sum_ad[..d.len()];
        for j in b.clone() {
            let density_bd = &density[j * n + d.start..j * n + d.end];
            let mut sum_bd = [0.0; MOST];
            let sum_bd = &mut sum_bd[..d.len()];
            for (k, line) in c.clone().zip(&mut lines) {
                let (density_ac, density_bc) = (density[i * n + k], density[j * n + k]);
                let (mut sum_ac, mut sum_bc) = (0.0, 0.0);
                for l in 0..line.len() {
                    let value = line[l];
                    sum_ac += value * density_bd[l];
                    sum_bc += value * density_ad[l];
                    sum_ad[l] += value * density_bc;
                    sum_bd[l] += value * density_ac;
                }
                sum[i * n + k] += weight * sum_ac;
                sum[j * n + k] += weight * sum_bc;
            }
            for (slot, value) in sum[j * n + d.start..].iter_mut().zip(&*sum_bd) {
                *slot += weight * value;
            }
        }
        for (slot, value) in sum[i * n + d.start..].iter_mut().zip(&*sum_ad) {
            *slot += weight * value;
        }
    }
}
