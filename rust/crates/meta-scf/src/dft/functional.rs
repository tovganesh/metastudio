//! Exchange-correlation functionals.

use crate::ScfError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Functional {
    /// Slater exchange with correlation V of Vosko, Wilk and Nusair.
    Svwn5,
    /// Perdew, Burke and Ernzerhof.
    Pbe,
    /// B3LYP with VWN5, as in GAMESS.
    B3lypVwn5,
    /// B3LYP with the RPA fit of Vosko, Wilk and Nusair, as in Gaussian.
    B3lypVwnRpa,
    /// PBE with a quarter of exact exchange.
    Pbe0,
}

impl Functional {
    /// Share of Hartree-Fock exchange.
    pub fn exact_exchange(self) -> f64 {
        match self {
            Self::Svwn5 | Self::Pbe => 0.0,
            Self::B3lypVwn5 | Self::B3lypVwnRpa => 0.20,
            Self::Pbe0 => 0.25,
        }
    }

    /// Whether the energy depends on the gradient of the density.
    pub fn needs_gradient(self) -> bool {
        self != Self::Svwn5
    }

    /// The name that [`parse`](Self::parse) accepts.
    pub fn name(self) -> &'static str {
        match self {
            Self::Svwn5 => "svwn5",
            Self::Pbe => "pbe",
            Self::B3lypVwn5 => "b3lyp5",
            Self::B3lypVwnRpa => "b3lyp-rpa",
            Self::Pbe0 => "pbe0",
        }
    }

    /// What exactly it consists of, where programs differ.
    pub fn description(self) -> &'static str {
        match self {
            Self::Svwn5 => "Slater exchange, VWN5 correlation",
            Self::Pbe => "PBE exchange and correlation",
            Self::B3lypVwn5 => "B3LYP with VWN5 local correlation, as in GAMESS",
            Self::B3lypVwnRpa => "B3LYP with VWN-RPA local correlation, as in Gaussian",
            Self::Pbe0 => "PBE with 25% exact exchange",
        }
    }

    /// Looks up `svwn5`, `pbe`, `pbe0`, `b3lyp5` or `b3lyp-rpa`, ignoring case.
    pub fn parse(name: &str) -> Result<Self, ScfError> {
        let hint = match name.to_ascii_lowercase().as_str() {
            "svwn5" => return Ok(Self::Svwn5),
            "pbe" => return Ok(Self::Pbe),
            "pbe0" => return Ok(Self::Pbe0),
            "b3lyp5" => return Ok(Self::B3lypVwn5),
            "b3lyp-rpa" => return Ok(Self::B3lypVwnRpa),
            "b3lyp" => {
                "programs disagree on what that is: choose b3lyp5 (with VWN5, as in GAMESS) or \
                 b3lyp-rpa (as in Gaussian)"
            }
            _ => "choose one of svwn5, pbe, pbe0, b3lyp5, b3lyp-rpa, or hf for Hartree-Fock",
        };
        Err(ScfError::UnknownFunctional {
            name: name.to_string(),
            hint,
        })
    }
}

/// Densities at some points.
pub struct XcInput<'a> {
    /// Of spin up and spin down.
    pub rho: [&'a [f64]; 2],
    /// Products of the density gradients: up with up, up with down, down with down. Not read for
    /// functionals that need no gradient.
    pub sigma: [&'a [f64]; 3],
}

/// Without exact exchange.
pub struct XcOutput {
    /// Energy per volume.
    pub energy: Vec<f64>,
    /// Derivative of `energy` with respect to each density.
    pub v_rho: [Vec<f64>; 2],
    /// Derivative of `energy` with respect to each of `sigma`; zero without a gradient.
    pub v_sigma: [Vec<f64>; 3],
}

/// Evaluates a functional at every point.
///
/// # Panics
/// If the lists differ in length.
pub fn evaluate(f: Functional, x: &XcInput) -> XcOutput {
    let n = x.rho[0].len();
    assert_eq!(n, x.rho[1].len(), "both spins need a density at each point");
    let gradient = f.needs_gradient();
    if gradient {
        let complete = x.sigma.iter().all(|list| list.len() == n);
        assert!(complete, "the functional needs gradients at each point");
    }
    let zeros = || vec![0.0; n];
    let mut out = XcOutput {
        energy: zeros(),
        v_rho: [zeros(), zeros()],
        v_sigma: [zeros(), zeros(), zeros()],
    };
    for i in 0..n {
        if x.rho[0][i] + x.rho[1][i] < SMALLEST_DENSITY {
            continue;
        }
        let point = Point {
            // Not `max`, which would hide a NaN.
            rho: x.rho.map(|list| if list[i] < 0.0 { 0.0 } else { list[i] }),
            sigma: if gradient {
                x.sigma.map(|list| list[i])
            } else {
                [0.0; 3]
            },
        };
        let y = point.evaluate(f);
        out.energy[i] = y.energy;
        for (list, value) in out.v_rho.iter_mut().zip(y.rho) {
            list[i] = value;
        }
        for (list, value) in out.v_sigma.iter_mut().zip(y.sigma) {
            list[i] = value;
        }
    }
    out
}

/// Smaller densities contribute nothing.
const SMALLEST_DENSITY: f64 = 1e-12;

struct Point {
    rho: [f64; 2],
    sigma: [f64; 3],
}

/// Energy per volume at a point, and its derivatives.
#[derive(Default)]
struct Value {
    energy: f64,
    rho: [f64; 2],
    sigma: [f64; 3],
}

impl Value {
    fn add(&mut self, factor: f64, other: &Value) {
        self.energy += factor * other.energy;
        for (sum, value) in self.rho.iter_mut().zip(other.rho) {
            *sum += factor * value;
        }
        for (sum, value) in self.sigma.iter_mut().zip(other.sigma) {
            *sum += factor * value;
        }
    }
}

impl Point {
    fn evaluate(&self, f: Functional) -> Value {
        let mut sum = Value::default();
        match f {
            Functional::Svwn5 => {
                sum.add(1.0, &self.exchange(slater));
                sum.add(1.0, &self.vwn5());
            }
            Functional::Pbe | Functional::Pbe0 => {
                sum.add(1.0 - f.exact_exchange(), &self.exchange(pbe_exchange));
                sum.add(1.0, &self.pbe_correlation());
            }
            Functional::B3lypVwn5 | Functional::B3lypVwnRpa => {
                sum.add(0.08, &self.exchange(slater));
                sum.add(0.72, &self.exchange(becke88));
                sum.add(0.81, &self.lyp());
                let local = if f == Functional::B3lypVwn5 {
                    self.vwn5()
                } else {
                    self.vwn_rpa()
                };
                sum.add(0.19, &local);
            }
        }
        sum
    }

    /// Adds up the exchange of the two spins, from a function that takes the density of one and
    /// the square of its gradient, and returns the energy and the two derivatives.
    fn exchange(&self, one_spin: fn(f64, f64) -> [f64; 3]) -> Value {
        let mut sum = Value::default();
        for (spin, square) in [(0, 0), (1, 2)] {
            if self.rho[spin] < SMALLEST_DENSITY {
                continue;
            }
            let [energy, rho, sigma] = one_spin(self.rho[spin], self.sigma[square]);
            sum.energy += energy;
            sum.rho[spin] = rho;
            sum.sigma[square] = sigma;
        }
        sum
    }
}

// ---------------------------------------------------------------- exchange

/// ¾ (3/π)^⅓, for the energy of a density without spin.
const SLATER: f64 = 0.738_558_766_382_022_4;

fn slater(rho: f64, _sigma: f64) -> [f64; 3] {
    let scale = SLATER * (2.0 * rho).cbrt();
    [-scale * rho, -4.0 / 3.0 * scale, 0.0]
}

/// A. D. Becke, Phys. Rev. A 38, 3098 (1988), with Slater exchange included.
fn becke88(rho: f64, sigma: f64) -> [f64; 3] {
    const BETA: f64 = 0.0042;
    let third = rho.cbrt();
    let x = sigma.max(0.0).sqrt() / (rho * third);
    let below = 1.0 + 6.0 * BETA * x * x.asinh();
    let slope = 6.0 * BETA * (x.asinh() + x / (1.0 + x * x).sqrt());
    let value = x * x / below;
    // Derivative of `value`, divided by 2 x.
    let half_slope = (2.0 * below - x * slope) / (2.0 * below * below);
    let [energy, v_rho, _] = slater(rho, 0.0);
    [
        energy - BETA * rho * third * value,
        v_rho - 4.0 / 3.0 * BETA * third * (value - 2.0 * x * x * half_slope),
        -BETA * half_slope / (rho * third),
    ]
}

/// (3 π²)^⅓
const FERMI: f64 = 3.093_667_726_280_135_6;
/// μ of the PBE functional.
const PBE_MU: f64 = 0.219_514_972_764_517_1;

/// J. P. Perdew, K. Burke and M. Ernzerhof, Phys. Rev. Lett. 77, 3865 (1996).
fn pbe_exchange(rho: f64, sigma: f64) -> [f64; 3] {
    const KAPPA: f64 = 0.804;
    // Half of the energy that twice the density, with paired spins, would have.
    let n = 2.0 * rho;
    let third = n.cbrt();
    let per_sigma = 1.0 / (4.0 * FERMI * FERMI * n * n * third * third);
    let s2 = 4.0 * sigma * per_sigma;
    let below = 1.0 + PBE_MU * s2 / KAPPA;
    let value = 1.0 + KAPPA - KAPPA / below;
    let slope = PBE_MU / (below * below);
    [
        -0.5 * SLATER * n * third * value,
        -4.0 / 3.0 * SLATER * third * (value - 2.0 * s2 * slope),
        -2.0 * SLATER * n * third * slope * per_sigma,
    ]
}

// ---------------------------------------------------------------- local correlation

/// Correlation energy per electron of a uniform gas, and its derivatives.
struct Uniform {
    energy: f64,
    /// With respect to the logarithm of the density.
    log_density: f64,
    /// With respect to the polarization.
    zeta: f64,
}

impl Point {
    fn total(&self) -> f64 {
        self.rho[0] + self.rho[1]
    }

    /// 1 + ζ and 1 - ζ, without rounding errors when one of them is small.
    fn sides(&self) -> [f64; 2] {
        self.rho.map(|rho| 2.0 * rho / self.total())
    }

    /// The square root of the radius of a sphere that holds one electron.
    fn root_radius(&self) -> f64 {
        (3.0 / (4.0 * std::f64::consts::PI * self.total()))
            .cbrt()
            .sqrt()
    }

    /// von Barth and Hedin's f(ζ), 0 for paired spins and 1 for parallel ones, and its slope.
    fn polarization(&self) -> (f64, f64) {
        let scale = 1.0 / (2.0 * 2.0_f64.cbrt() - 2.0);
        let [up, down] = self.sides();
        let (up_third, down_third) = (up.cbrt(), down.cbrt());
        (
            scale * (up * up_third + down * down_third - 2.0),
            scale * 4.0 / 3.0 * (up_third - down_third),
        )
    }

    /// Joins fits for paired spins, parallel spins and the spin stiffness as Vosko, Wilk and
    /// Nusair do. Each fit is a value and its derivative with respect to the logarithm of the
    /// density. `curvature` is f''(0).
    fn join(&self, [paired, parallel, stiffness]: [(f64, f64); 3], curvature: f64) -> Uniform {
        let (f, slope) = self.polarization();
        let zeta = (self.rho[0] - self.rho[1]) / self.total();
        let (cube, fourth) = (zeta.powi(3), zeta.powi(4));
        let mix = |paired: f64, parallel: f64, stiffness: f64, a: f64, b: f64| {
            paired + stiffness / curvature * a + (parallel - paired) * b
        };
        let (a, b) = (f * (1.0 - fourth), f * fourth);
        Uniform {
            energy: mix(paired.0, parallel.0, stiffness.0, a, b),
            log_density: mix(paired.1, parallel.1, stiffness.1, a, b),
            zeta: stiffness.0 / curvature * (slope * (1.0 - fourth) - 4.0 * f * cube)
                + (parallel.0 - paired.0) * (slope * fourth + 4.0 * f * cube),
        }
    }

    /// Energy per volume from the energy per electron.
    fn local(&self, uniform: &Uniform) -> Value {
        let [up, down] = self.sides();
        let common = uniform.energy + uniform.log_density;
        Value {
            energy: self.total() * uniform.energy,
            rho: [common + uniform.zeta * down, common - uniform.zeta * up],
            sigma: [0.0; 3],
        }
    }

    fn vwn5(&self) -> Value {
        let x = self.root_radius();
        let stiffness = -1.0 / (6.0 * std::f64::consts::PI.powi(2));
        let fits = [
            vwn(x, 0.0310907, -0.10498, 3.72744, 12.9352),
            vwn(x, 0.01554535, -0.32500, 7.06042, 18.0578),
            vwn(x, stiffness, -0.0047584, 1.13107, 13.0045),
        ];
        let curvature = 4.0 / (9.0 * (2.0_f64.cbrt() - 1.0));
        self.local(&self.join(fits, curvature))
    }

    fn vwn_rpa(&self) -> Value {
        let x = self.root_radius();
        let paired = vwn(x, 0.0310907, -0.409286, 13.0720, 42.7198);
        let parallel = vwn(x, 0.01554535, -0.743294, 20.1231, 101.578);
        let (f, slope) = self.polarization();
        self.local(&Uniform {
            energy: paired.0 + f * (parallel.0 - paired.0),
            log_density: paired.1 + f * (parallel.1 - paired.1),
            zeta: slope * (parallel.0 - paired.0),
        })
    }
}

/// The fit of S. H. Vosko, L. Wilk and M. Nusair, Can. J. Phys. 58, 1200 (1980), eq. 4.4, at the
/// root of the radius; its value and derivative with respect to the logarithm of the density.
fn vwn(x: f64, a: f64, x0: f64, b: f64, c: f64) -> (f64, f64) {
    let poly = |x: f64| x * x + b * x + c;
    let q = (4.0 * c - b * b).sqrt();
    let (here, line) = (poly(x), 2.0 * x + b);
    let angle = (q / line).atan();
    let round = q * q + line * line;
    let factor = b * x0 / poly(x0);
    let value = (x * x / here).ln() + 2.0 * b / q * angle
        - factor * (((x - x0).powi(2) / here).ln() + 2.0 * (b + 2.0 * x0) / q * angle);
    let slope = 2.0 / x
        - line / here
        - 4.0 * b / round
        - factor * (2.0 / (x - x0) - line / here - 4.0 * (b + 2.0 * x0) / round);
    (a * value, -a * slope * x / 6.0)
}

/// The fit of J. P. Perdew and Y. Wang, Phys. Rev. B 45, 13244 (1992), eq. 10, as [`vwn`].
fn perdew_wang(x: f64, a: f64, alpha: f64, beta: [f64; 4]) -> (f64, f64) {
    let radius = x * x;
    let series = x * (beta[0] + x * (beta[1] + x * (beta[2] + x * beta[3])));
    let slope = beta[0] + x * (2.0 * beta[1] + x * (3.0 * beta[2] + x * 4.0 * beta[3]));
    let q = 2.0 * a * series;
    let log = (1.0 / q).ln_1p();
    let front = -2.0 * a * (1.0 + alpha * radius);
    let by_x = -4.0 * a * alpha * x * log - front * 2.0 * a * slope / (q * (q + 1.0));
    (front * log, -by_x * x / 6.0)
}

// ---------------------------------------------------------------- gradient-corrected correlation

impl Point {
    /// Square of the gradient of the total density.
    fn total_sigma(&self) -> f64 {
        self.sigma[0] + 2.0 * self.sigma[1] + self.sigma[2]
    }

    /// J. P. Perdew, K. Burke and M. Ernzerhof, Phys. Rev. Lett. 77, 3865 (1996).
    fn pbe_correlation(&self) -> Value {
        const BETA: f64 = 0.066_724_550_603_149_22;
        let gamma = (1.0 - std::f64::consts::LN_2) / std::f64::consts::PI.powi(2);
        let ratio = BETA / gamma;

        let x = self.root_radius();
        let stiffness = perdew_wang(x, 0.0168869, 0.11125, [10.357, 3.6231, 0.88026, 0.49671]);
        let fits = [
            perdew_wang(x, 0.0310907, 0.21370, [7.5957, 3.5876, 1.6382, 0.49294]),
            perdew_wang(x, 0.01554535, 0.20548, [14.1189, 6.1977, 3.3662, 0.62517]),
            (-stiffness.0, -stiffness.1),
        ];
        let uniform = self.join(fits, 1.709_920_934_161_365_6);

        // φ and its slope, which has no limit when a spin is empty.
        let thirds = self.sides().map(|side| side.max(f64::EPSILON).cbrt());
        let phi = 0.5 * (thirds[0].powi(2) + thirds[1].powi(2));
        let phi_slope = (1.0 / thirds[0] - 1.0 / thirds[1]) / 3.0;

        let n = self.total();
        let scale = gamma * phi.powi(3);
        // Square of the reduced gradient t.
        let per_sigma = std::f64::consts::PI / (16.0 * FERMI * phi * phi * n * n * n.cbrt());
        let t2 = self.total_sigma() * per_sigma;
        let exponent = -uniform.energy / scale;
        let growth = exponent.exp_m1();
        let a = ratio / growth;
        let a_by_energy = ratio * (growth + 1.0) / (scale * growth * growth);
        let a_by_phi = -3.0 * uniform.energy / phi * a_by_energy;

        let u = a * t2;
        let below = 1.0 + u + u * u;
        let fraction = t2 * (1.0 + u) / below;
        let inside = 1.0 + ratio * fraction;
        let extra = scale * inside.ln();
        let by_fraction = scale * ratio / inside;
        let by_t2 = by_fraction * (1.0 + 2.0 * u) / (below * below);
        let by_a = -by_fraction * t2 * t2 * u * (2.0 + u) / (below * below);
        let by_phi = 3.0 * extra / phi + by_a * a_by_phi - 2.0 * by_t2 * t2 / phi;

        let mut value = self.local(&Uniform {
            energy: uniform.energy + extra,
            log_density: uniform.log_density * (1.0 + by_a * a_by_energy) - 7.0 / 3.0 * by_t2 * t2,
            zeta: uniform.zeta * (1.0 + by_a * a_by_energy) + by_phi * phi_slope,
        });
        let by_sigma = n * by_t2 * per_sigma;
        value.sigma = [by_sigma, 2.0 * by_sigma, by_sigma];
        value
    }

    /// C. Lee, W. Yang and R. G. Parr, Phys. Rev. B 37, 785 (1988), in the form without second
    /// derivatives of B. Miehlich et al., Chem. Phys. Lett. 157, 200 (1989).
    fn lyp(&self) -> Value {
        const A: f64 = 0.04918;
        const B: f64 = 0.132;
        const C: f64 = 0.2533;
        const D: f64 = 0.349;
        // 2^(11/3) times 3/10 (3 π²)^⅔.
        let kinetic = 2.0_f64.powf(11.0 / 3.0) * 0.3 * FERMI * FERMI;

        let n = self.total();
        let q = 1.0 / n.cbrt();
        let screen = 1.0 / (1.0 + D * q);
        let omega = (-C * q).exp() * screen * q.powi(11);
        let delta = C * q + D * q * screen;
        let omega_slope = omega * (delta - 11.0) / (3.0 * n);
        let delta_slope = -q / (3.0 * n) * (C + D * screen * screen);
        let screen_slope = screen * screen * D * q / (3.0 * n);

        let product = self.rho[0] * self.rho[1];
        let powers = self.rho.map(|rho| rho.powi(2) * rho.cbrt().powi(2));
        let sum = kinetic * (powers[0] + powers[1]);
        // Coefficients of the gradient products.
        let own =
            |spin: usize| (1.0 - 3.0 * delta) / 9.0 - (delta - 11.0) * self.rho[spin] / (9.0 * n);
        let mixed = (47.0 - 7.0 * delta) / 9.0;
        let factors = [
            product * own(0) - self.rho[1].powi(2),
            product * mixed - 4.0 / 3.0 * n * n,
            product * own(1) - self.rho[0].powi(2),
        ];
        let bracket = product * sum + (0..3).map(|k| factors[k] * self.sigma[k]).sum::<f64>();

        let mut value = Value {
            energy: -4.0 * A * screen * product / n - A * B * omega * bracket,
            rho: [0.0; 2],
            sigma: factors.map(|factor| -A * B * omega * factor),
        };
        for spin in 0..2 {
            let other = 1 - spin;
            let (here, there) = (self.rho[spin], self.rho[other]);
            let change = -delta_slope / 3.0;
            let same = there * own(spin)
                + product
                    * (change
                        - delta_slope * here / (9.0 * n)
                        - (delta - 11.0) * there / (9.0 * n * n));
            let opposite = there * own(other)
                + product
                    * (change - delta_slope * there / (9.0 * n)
                        + (delta - 11.0) * there / (9.0 * n * n))
                - 2.0 * here;
            let cross = there * mixed - product * 7.0 * delta_slope / 9.0 - 8.0 / 3.0 * n;
            let bracket_slope = there * sum
                + product * kinetic * 8.0 / 3.0 * here * here.cbrt().powi(2)
                + same * self.sigma[2 * spin]
                + cross * self.sigma[1]
                + opposite * self.sigma[2 * other];
            value.rho[spin] =
                -4.0 * A * (screen_slope * product + screen * there - screen * product / n) / n
                    - A * B * (omega_slope * bracket + omega * bracket_slope);
        }
        value
    }
}
