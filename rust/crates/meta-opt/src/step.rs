//! How far to go, and in which direction.

use faer::{Mat, Side};

/// Energy changes below this, in hartree, are noise.
pub(crate) const NOISE: f64 = 1e-7;
/// The trust radius does not become smaller after a bad step.
const SMALLEST: f64 = 1e-3;

/// A change of the coordinates.
pub(crate) struct Proposal {
    pub dq: Vec<f64>,
    pub length: f64,
    /// Expected change of the energy; never above zero.
    pub predicted: f64,
}

/// The rational-function step within the trust radius: Banerjee, Adams, Simons and Shepard,
/// J. Phys. Chem. 89, 52 (1985), doi:10.1021/j100247a015. The columns of `possible` are
/// orthonormal and span the changes that can happen.
///
/// `None` if there are numbers that are not finite.
pub(crate) fn propose(
    h: &Mat<f64>,
    possible: &Mat<f64>,
    gradient: &[f64],
    trust: f64,
) -> Option<Proposal> {
    let gradient = Mat::from_fn(gradient.len(), 1, |i, _| gradient[i]);
    let h = possible.transpose() * h * possible;
    if !h.as_ref().is_all_finite() || !gradient.as_ref().is_all_finite() {
        return None;
    }
    let eigen = h.self_adjoint_eigen(Side::Lower).ok()?;
    let directions = possible * eigen.U();
    let n = h.nrows();
    let curvature: Vec<f64> = (0..n).map(|i| eigen.S().column_vector()[i]).collect();
    let slopes = directions.transpose() * gradient;
    let slopes: Vec<f64> = (0..n).map(|i| slopes[(i, 0)]).collect();

    // The matrix [[H, g], [gᵀ, 0]] in the basis where H is diagonal.
    let bordered = Mat::from_fn(n + 1, n + 1, |i, j| match (i == n, j == n) {
        (false, false) if i == j => curvature[i],
        (false, true) => slopes[i],
        (true, false) => slopes[j],
        _ => 0.0,
    });
    let lowest = bordered.self_adjoint_eigenvalues(Side::Lower).ok()?[0];
    // A little lower, because the two are equal if there is no slope in the lowest direction.
    let mut shift = lowest.min(curvature.first().copied().unwrap_or(0.0) - 1e-10);
    let step = |shift: f64| -> Vec<f64> {
        let pairs = slopes.iter().zip(&curvature);
        pairs.map(|(g, w)| -g / (w - shift)).collect()
    };
    if length(&step(shift)) > trust {
        // The step becomes shorter as the shift is lowered. Here it is short enough for sure:
        let mut low = curvature[0] - length(&slopes) / trust;
        for _ in 0..100 {
            let middle = 0.5 * (low + shift);
            if length(&step(middle)) > trust {
                shift = middle;
            } else {
                low = middle;
            }
        }
        shift = low;
    }
    let step = step(shift);
    let energy = |i: usize| step[i] * (slopes[i] + 0.5 * curvature[i] * step[i]);
    let predicted = (0..n).map(energy).sum();
    let dq = &directions * Mat::from_fn(n, 1, |i, _| step[i]);
    Some(Proposal {
        dq: (0..dq.nrows()).map(|i| dq[(i, 0)]).collect(),
        length: length(&step),
        predicted,
    })
}

fn length(v: &[f64]) -> f64 {
    v.iter().map(|v| v * v).sum::<f64>().sqrt()
}

/// The next trust radius, after a step of this length changed the energy by `actual`.
pub(crate) fn next_trust(
    trust: f64,
    length: f64,
    actual: f64,
    predicted: f64,
    largest: f64,
) -> f64 {
    let ratio = actual / predicted;
    if actual.abs() < NOISE {
        trust
    } else if ratio < 0.25 {
        (0.25 * length).max(SMALLEST)
    } else if ratio > 0.75 && length > 0.8 * trust {
        (2.0 * trust).min(largest)
    } else {
        trust
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;

    use super::*;
    use crate::random::Random;

    fn propose_ok(h: &Mat<f64>, possible: &Mat<f64>, g: &[f64], trust: f64) -> Proposal {
        propose(h, possible, g, trust).unwrap()
    }

    fn diagonal(values: &[f64]) -> Mat<f64> {
        let n = values.len();
        Mat::from_fn(n, n, |i, j| if i == j { values[i] } else { 0.0 })
    }

    fn symmetric(random: &mut Random, n: usize) -> Mat<f64> {
        let a = Mat::from_fn(n, n, |_, _| random.next());
        &a + a.transpose()
    }

    #[test]
    fn small_steps_are_newton_steps() {
        let g = [1e-5, -2e-5];
        let p = propose_ok(&diagonal(&[0.5, 0.1]), &Mat::identity(2, 2), &g, 0.3);
        assert_abs_diff_eq!(p.dq[0], -2e-5, epsilon = 1e-10);
        assert_abs_diff_eq!(p.dq[1], 2e-4, epsilon = 1e-10);
        assert_abs_diff_eq!(p.predicted, -1e-10 - 2e-9, epsilon = 1e-14);
    }

    #[test]
    fn steps_respect_the_trust_radius() {
        let mut random = Random(11);
        for trust in [0.001, 0.05, 0.3] {
            for _ in 0..20 {
                let h = symmetric(&mut random, 5);
                let g: Vec<f64> = (0..5).map(|_| 2.0 * random.next()).collect();
                let p = propose_ok(&h, &Mat::identity(5, 5), &g, trust);
                let length = p.dq.iter().map(|d| d * d).sum::<f64>().sqrt();
                assert_abs_diff_eq!(p.length, length, epsilon = 1e-12);
                assert!(length < trust + 1e-6);
                // Such gradients would lead further.
                assert!(trust > 0.1 || length > trust - 1e-6, "{length} {trust}");
            }
        }
    }

    #[test]
    fn steps_go_downhill() {
        let mut random = Random(5);
        for size in [1.0, 1e-3, 1e-7] {
            for _ in 0..20 {
                let h = symmetric(&mut random, 4);
                let g: Vec<f64> = (0..4).map(|_| size * random.next()).collect();
                let p = propose_ok(&h, &Mat::identity(4, 4), &g, 0.3);
                let slope: f64 = p.dq.iter().zip(&g).map(|(d, g)| d * g).sum();
                assert!(p.predicted < 0.0 && slope < 0.0, "{} {slope}", p.predicted);
            }
        }
    }

    #[test]
    fn a_gradient_without_a_share_of_the_lowest_direction_is_fine() {
        // Symmetry does this.
        let p = propose_ok(
            &diagonal(&[-0.2, 0.4]),
            &Mat::identity(2, 2),
            &[0.0, 0.1],
            0.3,
        );
        assert!(p.dq.iter().all(|d| d.is_finite()) && p.predicted < 0.0);
        let p = propose_ok(
            &diagonal(&[0.2, 0.4]),
            &Mat::identity(2, 2),
            &[0.0, 0.0],
            0.3,
        );
        assert_eq!((p.length, p.predicted), (0.0, 0.0));
    }

    #[test]
    fn impossible_changes_are_not_proposed() {
        let r = 0.5_f64.sqrt();
        let possible = Mat::from_fn(2, 1, |_, _| r);
        let p = propose_ok(&diagonal(&[0.5, 0.3]), &possible, &[0.01, 0.0], 0.3);
        assert_abs_diff_eq!(p.dq[0], p.dq[1], epsilon = 1e-15);
        assert!(p.dq[0] < 0.0);
    }

    #[test]
    fn trust_follows_the_ratio() {
        let next = |length, actual, predicted| next_trust(0.4, length, actual, predicted, 0.7);
        assert_eq!(next(0.4, 1e-3, -1e-2), 0.1);
        assert_eq!(next(0.4, -1e-3, -1e-2), 0.1);
        assert_eq!(next(0.001, 1e-3, -1e-2), 1e-3);
        assert_eq!(next(0.4, -5e-3, -1e-2), 0.4);
        assert_eq!(next(0.4, -9e-3, -1e-2), 0.7);
        assert_eq!(next_trust(0.2, 0.2, -9e-3, -1e-2, 0.7), 0.4);
        assert_eq!(next(0.3, -9e-3, -1e-2), 0.4);
        // Noise.
        assert_eq!(next(0.4, 9e-8, -1e-9), 0.4);
        assert_eq!(next(0.4, -9e-8, -1e-9), 0.4);
    }
}
