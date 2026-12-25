//! Extrapolation of Fock matrices: Pulay, J. Comput. Chem. 3, 556 (1982),
//! doi:10.1002/jcc.540030413.

use std::collections::VecDeque;

use faer::Mat;

use crate::orth::trace_of_product;

/// Remembers Fock matrices and their orbital gradients. Each entry can hold several matrices, for
/// two spins say, that are combined with the same weights.
pub(crate) struct Diis {
    size: usize,
    entries: VecDeque<Entry>,
}

struct Entry {
    focks: Vec<Mat<f64>>,
    errors: Vec<Mat<f64>>,
}

impl Diis {
    pub fn new(size: usize) -> Self {
        Self {
            size: size.max(1),
            entries: VecDeque::new(),
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The combination of the matrices so far whose errors cancel best.
    pub fn extrapolate(&mut self, focks: Vec<Mat<f64>>, errors: Vec<Mat<f64>>) -> Vec<Mat<f64>> {
        if self.entries.len() == self.size {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry { focks, errors });
        let weights = loop {
            if let Some(weights) = self.weights() {
                break weights;
            }
            // Errors that depend on each other; the oldest is the least useful.
            self.entries.pop_front();
        };
        let first = &self.entries[0].focks;
        let mut sums: Vec<Mat<f64>> = first
            .iter()
            .map(|f| Mat::zeros(f.nrows(), f.ncols()))
            .collect();
        for (entry, weight) in self.entries.iter().zip(weights) {
            for (sum, fock) in sums.iter_mut().zip(&entry.focks) {
                *sum += faer::Scale(weight) * fock;
            }
        }
        sums
    }

    /// Weights that add up to 1 and make the combined error smallest.
    fn weights(&self) -> Option<Vec<f64>> {
        let n = self.entries.len();
        if n == 1 {
            return Some(vec![1.0]);
        }
        let overlap = |a: &Entry, b: &Entry| -> f64 {
            let pairs = a.errors.iter().zip(&b.errors);
            pairs
                .map(|(a, b)| trace_of_product(a.as_ref(), b.as_ref()))
                .sum()
        };
        let newest = overlap(&self.entries[n - 1], &self.entries[n - 1]);
        if newest == 0.0 {
            // Nothing left to improve.
            return Some((0..n).map(|i| f64::from(u8::from(i == n - 1))).collect());
        }
        // Minimum of wᵀBw under the condition Σw = 1, whose multiplier is the last unknown.
        // Entries are scaled to errors of length 1, so that old, large ones do not hide new ones.
        let scale: Vec<f64> = self
            .entries
            .iter()
            .map(|e| (newest / overlap(e, e)).sqrt())
            .collect();
        let largest = scale.iter().fold(0.0_f64, |m, s| m.max(*s));
        let border: Vec<f64> = scale.iter().map(|s| s / largest).collect();
        let mut rows: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                let row = (0..n).map(|j| {
                    scale[i] * scale[j] * overlap(&self.entries[i], &self.entries[j]) / newest
                });
                row.chain([border[i], 0.0]).collect()
            })
            .collect();
        rows.push(border.iter().copied().chain([0.0, 1.0]).collect());
        let solution = solve(&mut rows)?;
        let weights: Vec<f64> = solution.iter().zip(&border).map(|(x, b)| x * b).collect();
        weights
            .iter()
            .all(|w| w.is_finite() && w.abs() < 1e4)
            .then_some(weights)
    }
}

/// Solves linear equations given as rows with the right-hand side last. `None` if they are
/// nearly dependent.
fn solve(rows: &mut [Vec<f64>]) -> Option<Vec<f64>> {
    let n = rows.len();
    for i in 0..n {
        let pivot = (i..n).max_by(|&a, &b| rows[a][i].abs().total_cmp(&rows[b][i].abs()))?;
        rows.swap(i, pivot);
        // Also refuses NaN.
        if rows[i][i].abs().partial_cmp(&1e-14) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        for k in i + 1..n {
            let factor = rows[k][i] / rows[i][i];
            for j in i..=n {
                rows[k][j] -= factor * rows[i][j];
            }
        }
    }
    let mut solution = vec![0.0; n];
    for i in (0..n).rev() {
        let known: f64 = (i + 1..n).map(|j| rows[i][j] * solution[j]).sum();
        solution[i] = (rows[i][n] - known) / rows[i][i];
    }
    Some(solution)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(values: [f64; 2]) -> Vec<Mat<f64>> {
        vec![Mat::from_fn(2, 1, |i, _| values[i])]
    }

    #[test]
    fn opposite_errors_cancel() {
        let mut diis = Diis::new(8);
        diis.extrapolate(matrix([1.0, 0.0]), matrix([3.0, 0.0]));
        let mixed = diis.extrapolate(matrix([5.0, 0.0]), matrix([-1.0, 0.0]));
        // ¼ of the first and ¾ of the second have no error.
        assert!((mixed[0][(0, 0)] - 4.0).abs() < 1e-12);
    }

    #[test]
    fn repeated_errors_are_harmless() {
        let mut diis = Diis::new(3);
        for _ in 0..10 {
            let mixed = diis.extrapolate(matrix([2.0, 1.0]), matrix([1.0, 1.0]));
            assert!((mixed[0][(0, 0)] - 2.0).abs() < 1e-12);
        }
    }

    #[test]
    fn zero_error_wins() {
        let mut diis = Diis::new(8);
        diis.extrapolate(matrix([1.0, 0.0]), matrix([3.0, 0.0]));
        let mixed = diis.extrapolate(matrix([5.0, 0.0]), matrix([0.0, 0.0]));
        assert_eq!(mixed[0][(0, 0)], 5.0);
    }
}
