//! The Boys function, F_m(T) = ∫₀¹ u^{2m} exp(-T u²) du, which every Coulomb integral needs.
//!
//! Below [`SWITCH`] the highest order comes from a Taylor series around the nearest point of a
//! table, and the lower ones from downward recursion. Above it F₀ has a closed form and upward
//! recursion is stable. Relative errors are of the order of 1e-14.

use std::f64::consts::PI;
use std::sync::LazyLock;

/// Highest order available: (gg|gg) needs 16, and its first derivative 17.
pub const MAX_ORDER: usize = 17;

const SWITCH: f64 = 36.0;
const POINTS_PER_UNIT: f64 = 10.0;
/// Both ends of 0 ≤ T ≤ 36 are table points.
const POINTS: usize = 361;
const TAYLOR_TERMS: usize = 8;
/// The k-th Taylor term of F_m uses F_{m+k}.
const TABLE_ORDERS: usize = MAX_ORDER + TAYLOR_TERMS;

type Row = [f64; TABLE_ORDERS];

static TABLE: LazyLock<Box<[Row]>> = LazyLock::new(|| {
    (0..POINTS)
        .map(|i| {
            let t = i as f64 / POINTS_PER_UNIT;
            std::array::from_fn(|m| series(m, t))
        })
        .collect()
});

/// Fills `out[0..=m_max]` with F_0(t) to F_{m_max}(t), for `t` ≥ 0.
///
/// # Panics
/// If `m_max` is above [`MAX_ORDER`] or `out` is too short.
#[inline]
pub fn boys(m_max: usize, t: f64, out: &mut [f64]) {
    boys_lanes(m_max, &[t], out.as_chunks_mut::<1>().0);
}

/// [`boys`] for `N` arguments at once: `out[m][lane]` is F_m(`t[lane]`).
///
/// Always inlined, so that it is compiled for the instruction set of its caller.
///
/// # Panics
/// If `m_max` is above [`MAX_ORDER`] or `out` is too short.
#[inline(always)]
pub fn boys_lanes<const N: usize>(m_max: usize, t: &[f64; N], out: &mut [[f64; N]]) {
    assert!(
        m_max <= MAX_ORDER,
        "Boys function of order {m_max}; the highest is {MAX_ORDER}"
    );
    debug_assert!(t.iter().all(|&t| t >= 0.0), "negative argument in {t:?}");
    let out = &mut out[..=m_max];
    let exp = exp_negative(t);

    if t.iter().all(|&t| t < SWITCH) {
        downward(t, &exp, out);
    } else if t.iter().all(|&t| t >= SWITCH) {
        upward(t, &exp, out);
    } else {
        // Do both, with a harmless argument in the lanes that belong to the other.
        let mut large = [[0.0; N]; MAX_ORDER + 1];
        let large = &mut large[..=m_max];
        downward(&t.map(|t| if t < SWITCH { t } else { 0.0 }), &exp, out);
        upward(&t.map(|t| t.max(SWITCH)), &exp, large);
        for (out, large) in out.iter_mut().zip(large) {
            for lane in 0..N {
                if t[lane] >= SWITCH {
                    out[lane] = large[lane];
                }
            }
        }
    }
}

/// Table and downward recursion, F_m = (2T F_{m+1} + e^{-T}) / (2m+1), for T below the switch.
#[inline(always)]
fn downward<const N: usize>(t: &[f64; N], exp: &[f64; N], out: &mut [[f64; N]]) {
    let m_max = out.len() - 1;
    let table = &**TABLE;
    for lane in 0..N {
        let point = (t[lane] * POINTS_PER_UNIT + 0.5) as usize;
        let step = point as f64 / POINTS_PER_UNIT - t[lane];
        let row = &table[point];
        // Σ F_{m+k} stepᵏ / k!, innermost term first.
        let mut value = row[m_max + TAYLOR_TERMS - 1];
        for k in (1..TAYLOR_TERMS).rev() {
            value = row[m_max + k - 1] + value * step / k as f64;
        }
        out[m_max][lane] = value;
    }
    for m in (0..m_max).rev() {
        let factor = 1.0 / (2 * m + 1) as f64;
        for lane in 0..N {
            out[m][lane] = (2.0 * t[lane] * out[m + 1][lane] + exp[lane]) * factor;
        }
    }
}

/// Upward recursion, F_{m+1} = ((2m+1) F_m - e^{-T}) / 2T, for T above the switch.
#[inline(always)]
fn upward<const N: usize>(t: &[f64; N], exp: &[f64; N], out: &mut [[f64; N]]) {
    let mut half_inverse = [0.0; N];
    for lane in 0..N {
        half_inverse[lane] = 0.5 / t[lane];
        out[0][lane] = (0.5 * PI * half_inverse[lane]).sqrt();
    }
    for m in 0..out.len() - 1 {
        let factor = (2 * m + 1) as f64;
        for lane in 0..N {
            out[m + 1][lane] = (factor * out[m][lane] - exp[lane]) * half_inverse[lane];
        }
    }
}

/// e^{-t} for t ≥ 0, without a library call, so that the lanes are computed together.
///
/// e^{-t} = 2ᵏ eʳ with |r| ≤ ½ ln 2, and eʳ from its Taylor series. From t = 700 on the result
/// stays at e^{-700}, about 1e-304.
#[inline(always)]
fn exp_negative<const N: usize>(t: &[f64; N]) -> [f64; N] {
    // Adding this leaves the nearest whole number in the lowest bits.
    const ROUND: f64 = 6_755_399_441_055_744.0; // 1.5 · 2⁵²
    // ln 2 in two parts; the first has zeros at the end, so that k times it is exact.
    const LN_2_HIGH: f64 = 0.693_147_180_369_123_8;
    const LN_2_LOW: f64 = 1.908_214_929_270_587_7e-10;
    let mut out = [0.0; N];
    for lane in 0..N {
        let x = if t[lane] < 700.0 { -t[lane] } else { -700.0 };
        let shifted = x * std::f64::consts::LOG2_E + ROUND;
        let k = shifted - ROUND;
        let r = (x - k * LN_2_HIGH) - k * LN_2_LOW;
        let mut sum = 1.0;
        for n in (1..=13).rev() {
            sum = 1.0 + sum * r * INVERSE[n];
        }
        let power = f64::from_bits(shifted.to_bits().wrapping_add(1023) << 52);
        out[lane] = sum * power;
    }
    out
}

/// 1/n
const INVERSE: [f64; 14] = {
    let mut inverse = [0.0; 14];
    let mut n = 1;
    while n < 14 {
        inverse[n] = 1.0 / n as f64;
        n += 1;
    }
    inverse
};

/// e^{-T} Σ (2T)^k / ((2m+1)(2m+3)⋯(2m+2k+1)), used only to build the table.
fn series(m: usize, t: f64) -> f64 {
    let mut term = 1.0 / (2 * m + 1) as f64;
    let mut sum = term;
    let mut k = 1;
    while term > sum * 1e-17 {
        term *= 2.0 * t / (2 * (m + k) + 1) as f64;
        sum += term;
        k += 1;
    }
    sum * (-t).exp()
}

#[cfg(test)]
mod tests {
    use approx::{assert_abs_diff_eq, assert_relative_eq};
    use proptest::prelude::*;

    use super::*;

    fn values(m_max: usize, t: f64) -> Vec<f64> {
        let mut out = vec![f64::NAN; m_max + 1];
        boys(m_max, t, &mut out);
        out
    }

    /// e^{-T} Σ (2T)^k / ((2m+1)(2m+3)⋯(2m+2k+1)), summed until it stops changing.
    fn summed(m: usize, t: f64) -> f64 {
        let mut denominator = 2.0 * m as f64 + 1.0;
        let mut term = 1.0 / denominator;
        let mut sum = 0.0;
        while sum + term != sum {
            sum += term;
            denominator += 2.0;
            term *= 2.0 * t / denominator;
        }
        sum * (-t).exp()
    }

    #[test]
    fn at_zero() {
        for (m, value) in values(MAX_ORDER, 0.0).into_iter().enumerate() {
            assert_abs_diff_eq!(value, 1.0 / (2.0 * m as f64 + 1.0), epsilon = 1e-15);
        }
    }

    #[test]
    fn matches_reference_values() {
        // The series in 60-digit arithmetic, rounded to double precision.
        #[allow(clippy::excessive_precision)]
        let references = [
            (0, 1e-12, 0.9999999999996667),
            (0, 0.05, 0.9835803858429589),
            (3, 0.25, 0.11773034293069641),
            (8, 12.34, 3.3358834049561546e-06),
            (17, 0.75, 0.014065171579673184),
            (17, 35.95, 2.551453620987453e-14),
            (0, 35.95, 0.1478071671065088),
            (16, 36.0, 5.4337813446470036e-14),
            (17, 36.05, 2.4304223297456313e-14),
            (5, 60.0, 4.345051154274077e-09),
            (17, 200.0, 2.309916349720917e-27),
        ];
        for (m, t, expected) in references {
            assert_relative_eq!(values(m, t)[m], expected, max_relative = 5e-14);
        }
    }

    #[test]
    fn matches_series() {
        for step in 0..=6000 {
            let t = f64::from(step) * 0.01;
            for m_max in [0, 5, MAX_ORDER] {
                for (m, value) in values(m_max, t).into_iter().enumerate() {
                    assert_relative_eq!(value, summed(m, t), max_relative = 1e-13);
                }
            }
        }
    }

    #[test]
    fn continuous_at_switch() {
        // Neighbouring numbers: over a step of 1e-12 the function itself changes by up to 1e-12.
        let below = values(MAX_ORDER, SWITCH.next_down());
        let above = values(MAX_ORDER, SWITCH);
        for (a, b) in below.into_iter().zip(above) {
            assert_relative_eq!(a, b, max_relative = 1e-13);
        }
    }

    #[test]
    fn exponential() {
        for step in 0..70_000 {
            let t = f64::from(step) * 0.01;
            assert_relative_eq!(exp_negative(&[t])[0], (-t).exp(), max_relative = 4e-16);
        }
        assert!(exp_negative(&[f64::MAX])[0] < 1e-300);
    }

    #[test]
    fn huge_argument() {
        for t in [1e8, 1e30, f64::MAX] {
            let out = values(MAX_ORDER, t);
            assert!(out[0] > 0.0, "{t}");
            assert!(out.iter().all(|f| f.is_finite() && *f >= 0.0), "{t}");
        }
    }

    #[test]
    #[should_panic(expected = "order 18")]
    fn too_high_an_order_is_refused() {
        values(MAX_ORDER + 1, 1.0);
    }

    proptest! {
        /// Both sides of the switch at 36 often meet in one batch.
        #[test]
        fn lanes_match_scalar(m_max in 0..=MAX_ORDER, t in prop::array::uniform4(0.0..80.0_f64)) {
            let mut out = [[f64::NAN; 4]; MAX_ORDER + 1];
            boys_lanes(m_max, &t, &mut out);
            for lane in 0..4 {
                for (m, expected) in values(m_max, t[lane]).into_iter().enumerate() {
                    prop_assert!((out[m][lane] - expected).abs() <= 1e-15 * expected);
                }
            }
        }
    }
}
