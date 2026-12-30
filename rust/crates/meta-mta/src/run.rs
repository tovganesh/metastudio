//! Computing many terms, and the record of what was computed.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};

use crate::MtaError;

/// Everything needed to repeat a calculation, and what came out. In atomic units, except for
/// R-goodness. Atoms count from 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MtaRecord {
    pub program: String,
    pub version: String,
    /// Says so to readers of the file.
    pub units: String,
    pub approximation: String,
    /// The settings of the calculations of the terms.
    pub model: String,
    pub atoms: Vec<AtomRecord>,
    pub charge: i32,
    pub multiplicity: u32,
    pub radical_atoms: Vec<usize>,
    /// `None` if the fragments were given.
    pub requested_goodness_angstrom: Option<f64>,
    pub requested_most_atoms: Option<usize>,
    pub published_gradient: bool,
    pub workers: usize,
    pub threads: usize,
    /// `None` if one fragment holds the whole molecule.
    pub goodness_angstrom: Option<f64>,
    pub goodness_without_pendant_angstrom: Option<f64>,
    /// Estimated, over that of the whole molecule.
    pub relative_cost: f64,
    /// Share of all pairs of atoms that are in no term together.
    pub pairs_apart: f64,
    /// Pairs of charged groups with a correction.
    pub charge_corrections: usize,
    pub fragments: Vec<Vec<usize>>,
    pub terms: Vec<TermRecord>,
    pub energy: f64,
    /// If it was asked for.
    pub gradient: Option<Vec<[f64; 3]>>,
    pub warnings: Vec<String>,
    pub wall_seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AtomRecord {
    pub symbol: String,
    pub position: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TermKind {
    Fragment,
    Overlap,
    /// Only for the correction of charged groups far from each other.
    Charges,
}

/// One calculation. Its atoms are followed by its caps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TermRecord {
    pub kind: TermKind,
    pub coefficient: i32,
    pub atoms: Vec<usize>,
    /// For each cap the atom it is on and the one it replaces.
    pub caps: Vec<[usize; 2]>,
    pub charge: i32,
    pub multiplicity: u32,
    pub energy: f64,
    pub gradient: Option<Vec<[f64; 3]>>,
    /// Whether it failed at first and was computed again with careful settings.
    pub repeated: bool,
    pub warnings: Vec<String>,
    pub seconds: f64,
}

/// News for whoever watches a run.
#[derive(Clone, Copy, Debug)]
pub struct TermDone<'a> {
    /// Of this term, counted from 1.
    pub number: usize,
    /// Terms done, with this one.
    pub done: usize,
    pub of: usize,
    pub term: &'a TermRecord,
}

/// Does the jobs in the given order, several at a time if there are several workers, which then
/// divide the threads of the current rayon pool. `seen` is called on the present thread after each
/// job and can end the run. After a failure no further job is started.
pub(crate) fn run_jobs<T: Send>(
    order: &[usize],
    workers: usize,
    work: &(dyn Fn(usize) -> Result<T, MtaError> + Sync),
    seen: &mut dyn FnMut(usize, &T) -> ControlFlow<String>,
) -> Result<Vec<(usize, T)>, MtaError> {
    let mut results = Vec::with_capacity(order.len());
    let mut take = |job: usize, result: Result<T, MtaError>| {
        let result = result?;
        if let ControlFlow::Break(reason) = seen(job, &result) {
            return Err(MtaError::Stopped { reason });
        }
        results.push((job, result));
        Ok(())
    };
    if workers == 1 {
        for &job in order {
            take(job, work(job))?;
        }
        return Ok(results);
    }

    let pools = pools(workers)?;
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (sender, receiver) = mpsc::channel();
    let mut outcome = Ok(());
    std::thread::scope(|scope| {
        for pool in &pools {
            let (sender, next, stop) = (sender.clone(), &next, &stop);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Some(&job) = order.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    let result = pool.install(|| work(job));
                    if result.is_err() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    // The receiver lives until all senders are gone.
                    let _ = sender.send((job, result));
                }
            });
        }
        drop(sender);
        for (job, result) in receiver {
            // The first problem is reported; what still finishes after it is of no use.
            if outcome.is_ok() {
                outcome = take(job, result);
                if outcome.is_err() {
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
    });
    outcome.map(|()| results)
}

/// The threads of the current pool, divided as evenly as possible.
fn pools(workers: usize) -> Result<Vec<ThreadPool>, MtaError> {
    let threads = rayon::current_num_threads();
    if workers == 0 || workers > threads {
        return Err(MtaError::Workers { workers, threads });
    }
    (0..workers)
        .map(|k| {
            let size = threads / workers + usize::from(k < threads % workers);
            let pool = ThreadPoolBuilder::new().num_threads(size).build();
            pool.map_err(|e| MtaError::Threads(e.to_string()))
        })
        .collect()
}

/// A sum that keeps what rounding would lose: the terms are far larger than their total.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Sum {
    sum: f64,
    lost: f64,
}

impl Sum {
    pub fn add(&mut self, x: f64) {
        let sum = self.sum + x;
        self.lost += if self.sum.abs() >= x.abs() {
            (self.sum - sum) + x
        } else {
            (x - sum) + self.sum
        };
        self.sum = sum;
    }

    pub fn value(self) -> f64 {
        self.sum + self.lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_keep_small_parts() {
        let mut sum = Sum::default();
        for x in [1.0, 1e100, 1.0, -1e100] {
            sum.add(x);
        }
        assert_eq!(sum.value(), 2.0);
    }

    #[test]
    fn threads_are_divided_evenly() {
        let sizes = |threads: usize, workers: usize| {
            let pool = ThreadPoolBuilder::new().num_threads(threads).build();
            let pools = pool.unwrap().install(|| pools(workers));
            pools.map(|p| {
                p.iter()
                    .map(|p| p.current_num_threads())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(sizes(7, 3), Ok(vec![3, 2, 2]));
        assert_eq!(sizes(2, 2), Ok(vec![1, 1]));
        for workers in [0, 3] {
            let refused = MtaError::Workers {
                workers,
                threads: 2,
            };
            assert_eq!(sizes(2, workers), Err(refused));
        }
    }
}
