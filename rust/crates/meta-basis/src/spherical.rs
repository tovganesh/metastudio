use std::sync::LazyLock;

/// Highest angular momentum of any built-in basis set (g).
pub const MAX_L: u8 = 4;

/// Number of Cartesian functions in a shell.
pub fn n_cart(l: u8) -> usize {
    let l = usize::from(l);
    (l + 1) * (l + 2) / 2
}

/// Number of spherical functions in a shell.
pub fn n_sph(l: u8) -> usize {
    2 * usize::from(l) + 1
}

/// Factors that give each Cartesian function of a shell unit self-overlap, when the
/// contraction coefficients are normalized for the first one, xˡ.
///
/// # Panics
/// If `l` is above [`MAX_L`].
pub fn cart_scale(l: u8) -> &'static [f64] {
    &TABLES[usize::from(l)].scale
}

/// Matrix from normalized Cartesian to normalized spherical functions,
/// `n_sph` × `n_cart`, row major.
///
/// # Panics
/// If `l` is above [`MAX_L`].
pub fn cart_to_sph(l: u8) -> &'static [f64] {
    &TABLES[usize::from(l)].to_spherical
}

struct Table {
    scale: Vec<f64>,
    to_spherical: Vec<f64>,
}

static TABLES: LazyLock<Vec<Table>> = LazyLock::new(|| (0..=i32::from(MAX_L)).map(table).collect());

fn table(l: i32) -> Table {
    let powers = cartesian_powers(l);
    let scale: Vec<f64> = powers
        .iter()
        .map(|p| (odd_factorial(l) / p.iter().map(|&n| odd_factorial(n)).product::<f64>()).sqrt())
        .collect();
    let orders: Vec<i32> = if l == 1 {
        vec![1, -1, 0] // x, y, z
    } else {
        (-l..=l).collect()
    };
    let to_spherical = orders
        .iter()
        .flat_map(|&m| spherical_row(l, m, &powers, &scale))
        .collect();
    Table {
        scale,
        to_spherical,
    }
}

/// One real solid harmonic in terms of normalized Cartesian functions.
///
/// Expansion: Helgaker, Jørgensen and Olsen, Molecular Electronic-Structure Theory,
/// eq. 6.4.47, with its normalization replaced by a direct one.
fn spherical_row(l: i32, m: i32, powers: &[[i32; 3]], scale: &[f64]) -> Vec<f64> {
    let am = m.abs();
    let mut row = vec![0.0; powers.len()];
    for t in 0..=(l - am) / 2 {
        for u in 0..=t {
            // `y` is the power of y from (x + iy)^|m|: even for cos, odd for sin.
            for y in (i32::from(m < 0)..=am).step_by(2) {
                let sign = if (t + y / 2) % 2 == 0 { 1.0 } else { -1.0 };
                let value = sign
                    * 0.25_f64.powi(t)
                    * binomial(l, t)
                    * binomial(l - t, am + t)
                    * binomial(t, u)
                    * binomial(am, y);
                let power = [2 * t + am - 2 * u - y, 2 * u + y, l - 2 * t - am];
                let index = powers
                    .iter()
                    .position(|&p| p == power)
                    .expect("the powers sum to l");
                row[index] += value / scale[index];
            }
        }
    }

    let mut square = 0.0;
    for (i, a) in powers.iter().enumerate() {
        for (j, b) in powers.iter().enumerate() {
            let sum = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
            if sum.iter().all(|n| n % 2 == 0) {
                let overlap =
                    sum.iter().map(|n| odd_factorial(n / 2)).product::<f64>() / odd_factorial(l);
                square += row[i] * row[j] * scale[i] * scale[j] * overlap;
            }
        }
    }
    row.iter().map(|value| value / square.sqrt()).collect()
}

fn cartesian_powers(l: i32) -> Vec<[i32; 3]> {
    (0..=l)
        .rev()
        .flat_map(|x| (0..=l - x).rev().map(move |y| [x, y, l - x - y]))
        .collect()
}

/// (2n - 1)!! = 1 · 3 · 5 ⋯ (2n - 1).
pub(crate) fn odd_factorial(n: i32) -> f64 {
    (1..=n).map(|k| f64::from(2 * k - 1)).product()
}

fn binomial(n: i32, k: i32) -> f64 {
    (0..k)
        .map(|i| f64::from(n - i) / f64::from(i + 1))
        .product()
}
