//! The self-consistent field procedure.

use faer::{Mat, Scale};
use meta_basis::BasisSet;
use meta_ints::{kinetic, nuclear, overlap};
use meta_mol::Molecule;

use crate::dft::{Functional, Grid, XcBuilder};
use crate::diis::Diis;
use crate::guess::{axial_density, check_centers, sad_density};
use crate::jk::{JkBuilder, JkThresholds};
use crate::method::{Reference, ScfError, ScfOptions, ScfResult, SpinState, Theory};
use crate::orth::{is_finite, largest, orbital_gradient, orbitals, orthonormal, trace_of_product};
use crate::ri::{FITTING_SET, RiJ};

/// The orbital gradient has to halve within this many iterations.
const PATIENCE: usize = 10;
/// Careful steps are taken only while the orbital gradient is above this.
const RECOVERED: f64 = 1e-2;
/// Hartree added to the energies of empty orbitals in careful steps.
const LEVEL_SHIFT: f64 = 0.3;
/// Largest excess of S² that is not worth a warning.
const SPIN_CONTAMINATION: f64 = 0.1;
/// Largest error of the number of electrons on the grid, for each electron, without a warning.
const LOST_ELECTRONS: f64 = 1e-3;
/// Share of the previous density kept in careful steps.
const DAMPING: f64 = 0.3;

/// Computes the Hartree-Fock energy and orbitals of a molecule: [`run_scf`] without a functional.
pub fn run_hf(
    m: &Molecule,
    basis: &BasisSet,
    r: Reference,
    o: &ScfOptions,
    guess: Option<&[Mat<f64>]>,
) -> Result<ScfResult, ScfError> {
    run_scf(m, basis, &Theory::HartreeFock, r, o, guess)
}

/// Computes the energy and orbitals of a molecule.
///
/// `guess` is a density to start from: that of all electrons if restricted, otherwise alpha and
/// beta. The basis set must be the one for the present positions of the atoms. Runs on the threads of the current rayon pool.
pub fn run_scf(
    m: &Molecule,
    basis: &BasisSet,
    t: &Theory,
    r: Reference,
    o: &ScfOptions,
    guess: Option<&[Mat<f64>]>,
) -> Result<ScfResult, ScfError> {
    match *t {
        Theory::HartreeFock => solve(m, basis, None, r, o, guess),
        Theory::Dft { functional, grid } => {
            let grid = Grid::new(m, grid)?;
            solve(m, basis, Some((functional, &grid)), r, o, guess)
        }
    }
}

/// As [`run_scf`] with a functional, integrated over the given points.
pub fn run_ks_on_grid(
    m: &Molecule,
    basis: &BasisSet,
    f: Functional,
    g: &Grid,
    r: Reference,
    o: &ScfOptions,
) -> Result<ScfResult, ScfError> {
    solve(m, basis, Some((f, g)), r, o, None)
}

fn solve(
    m: &Molecule,
    basis: &BasisSet,
    functional: Option<(Functional, &Grid)>,
    r: Reference,
    o: &ScfOptions,
    guess: Option<&[Mat<f64>]>,
) -> Result<ScfResult, ScfError> {
    let (alpha, beta) = m.electrons();
    let occupied = match r {
        Reference::Restricted if m.multiplicity() != 1 => {
            return Err(ScfError::RestrictedNeedsSinglet {
                multiplicity: m.multiplicity(),
            });
        }
        Reference::Restricted => vec![alpha],
        Reference::Unrestricted => vec![alpha, beta],
    };
    check_centers(m, basis)?;
    let overlap = overlap(basis);
    let x = orthonormal(overlap.as_ref(), o.overlap_cutoff)?;
    if alpha > x.ncols() {
        return Err(ScfError::TooFewFunctions {
            functions: x.ncols(),
            electrons: alpha + beta,
        });
    }
    let (thresholds, fitted) = if o.density_fitting {
        let fitted = RiJ::new(basis, &BasisSet::load(FITTING_SET, m, None)?)?;
        // The exact integrals are then needed for exchange only.
        let coulomb = f64::INFINITY;
        (
            JkThresholds {
                coulomb,
                ..o.thresholds
            },
            Some(fitted),
        )
    } else {
        (o.thresholds, None)
    };
    let system = System {
        core: kinetic(basis) + nuclear(basis, m),
        jk: JkBuilder::new(basis, thresholds),
        fitted,
        xc: functional.map(|(f, grid)| XcBuilder::new(basis, grid, f)),
        exact_exchange: functional.map_or(1.0, |(f, _)| f.exact_exchange()),
        repulsion: m.nuclear_repulsion(),
        per_orbital: if occupied.len() == 1 { 2.0 } else { 1.0 },
        overlap,
        x,
        occupied,
    };
    let densities = starting_densities(m, basis, &system, guess)?;
    let mut result = system.iterate(densities, o)?;
    result.dropped_functions = basis.len() - system.x.ncols();
    if result.dropped_functions > 0 {
        result.warnings.push(format!(
            "{} of {} basis functions were left out because the basis set is nearly dependent \
             for this geometry",
            result.dropped_functions,
            basis.len()
        ));
    }
    if o.density_fitting {
        result.density_fitted = true;
        result.warnings.push(format!(
            "the Coulomb energy is approximate, by density fitting with {FITTING_SET}"
        ));
    }
    let exact = exact_s_squared(alpha - beta);
    if result.s_squared > exact + SPIN_CONTAMINATION {
        result.warnings.push(format!(
            "S² is {:.3} instead of {exact:.3}: other spin states are mixed in, so the energy \
             may be unreliable",
            result.s_squared
        ));
    }
    Ok(result)
}

/// S² of a state with this many unpaired electrons, all with the same spin.
fn exact_s_squared(unpaired: usize) -> f64 {
    let spin = 0.5 * unpaired as f64;
    spin * (spin + 1.0)
}

fn starting_densities(
    m: &Molecule,
    basis: &BasisSet,
    system: &System,
    guess: Option<&[Mat<f64>]>,
) -> Result<Vec<Mat<f64>>, ScfError> {
    let n = basis.len();
    let Some(guess) = guess else {
        let mut guess = vec![sad_density(m, basis)?];
        if system.occupied.len() == 2 {
            let free_atom = m.atoms().len() == 1;
            guess.push(if free_atom {
                axial_density(m, basis)?
            } else {
                guess[0].clone()
            });
        }
        // The atoms are neutral and do not know the spins.
        for (density, &occupied) in guess.iter_mut().zip(&system.occupied) {
            let electrons = trace_of_product(density.as_ref(), system.overlap.as_ref());
            *density = Scale(system.per_orbital * occupied as f64 / electrons) * &*density;
        }
        return Ok(guess);
    };
    let fits = guess.iter().all(|d| (d.nrows(), d.ncols()) == (n, n));
    if guess.len() != system.occupied.len() || !fits {
        return Err(ScfError::Unsupported {
            what: format!(
                "the starting guess must be {} matrices of {n} rows and columns",
                system.occupied.len()
            ),
        });
    }
    if !guess.iter().all(|d| is_finite(d.as_ref())) {
        return Err(ScfError::NotFinite {
            quantity: "starting guess",
        });
    }
    // J and K rely on the symmetry.
    let symmetric = |d: &Mat<f64>| Scale(0.5) * (d + d.transpose());
    Ok(guess.iter().map(symmetric).collect())
}

/// What stays the same during the iterations.
struct System<'a> {
    overlap: Mat<f64>,
    core: Mat<f64>,
    x: Mat<f64>,
    jk: JkBuilder<'a>,
    /// Computes the Coulomb matrix instead of `jk`, if there is one.
    fitted: Option<RiJ>,
    /// The functional, if there is one.
    xc: Option<XcBuilder<'a>>,
    /// Share of Hartree-Fock exchange.
    exact_exchange: f64,
    repulsion: f64,
    /// Occupied orbitals of each spin.
    occupied: Vec<usize>,
    /// Electrons in an occupied orbital.
    per_orbital: f64,
}

/// How to get to the next densities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// By DIIS.
    Extrapolate,
    /// By DIIS that forgets what came before.
    Restart,
    /// With a level shift and damping, without DIIS.
    Careful,
}

/// Notices when the iterations get nowhere.
struct Progress {
    /// Orbital gradient when it last halved, and iterations since.
    mark: f64,
    since: usize,
    recovering: bool,
}

impl Progress {
    fn new() -> Self {
        Self {
            mark: f64::INFINITY,
            since: 0,
            recovering: false,
        }
    }

    /// Chooses the next step, given the present orbital gradient.
    fn step(&mut self, gradient: f64) -> Step {
        if self.recovering {
            if gradient >= RECOVERED {
                return Step::Careful;
            }
            *self = Self::new();
        }
        if gradient <= 0.5 * self.mark {
            (self.mark, self.since) = (gradient, 0);
            return Step::Extrapolate;
        }
        self.since += 1;
        if self.since < PATIENCE {
            return Step::Extrapolate;
        }
        // DIIS may be held at a point that is not the lowest by what it remembers of it.
        *self = Self::new();
        self.recovering = gradient >= RECOVERED;
        if self.recovering {
            Step::Careful
        } else {
            Step::Restart
        }
    }
}

/// Two-electron part of the Fock matrices, and the densities it was built from.
struct TwoElectron {
    densities: Vec<Mat<f64>>,
    fock: Vec<Mat<f64>>,
    energy: f64,
    /// Builds since the last one from the full density.
    increments: usize,
}

/// Half the trace of each density with its matrix.
fn two_electron_energy(densities: &[Mat<f64>], focks: &[Mat<f64>]) -> f64 {
    let pairs = densities.iter().zip(focks);
    let traces = pairs.map(|(d, f)| trace_of_product(d.as_ref(), f.as_ref()));
    0.5 * traces.sum::<f64>()
}

/// Energy, Fock matrices and orbital gradients of some densities.
struct Point {
    energy: f64,
    /// Electrons found on the grid, if there is one.
    electrons: Option<f64>,
    fock: Vec<Mat<f64>>,
    gradient: Vec<Mat<f64>>,
    largest_gradient: f64,
}

impl System<'_> {
    fn iterate(&self, mut densities: Vec<Mat<f64>>, o: &ScfOptions) -> Result<ScfResult, ScfError> {
        let mut diis = Diis::new(o.diis_size);
        let mut progress = Progress::new();
        let mut built = None;
        let (mut energy, mut energy_change, mut gradient) = (f64::NAN, f64::NAN, f64::NAN);
        for iteration in 1..=o.max_iter {
            let mut point = self.point(&densities, &mut built, o.full_rebuild_every)?;
            let converged = |point: &Point| {
                (point.energy - energy).abs() < o.energy_tol
                    && point.largest_gradient < o.gradient_tol
            };
            if converged(&point) && built.as_ref().is_some_and(|b| b.increments > 0) {
                // Small errors add up over the increments, so decide without them.
                built = None;
                point = self.point(&densities, &mut built, o.full_rebuild_every)?;
            }
            if converged(&point) {
                return self.finish(densities, point, iteration);
            }
            energy_change = point.energy - energy;
            energy = point.energy;
            gradient = point.largest_gradient;
            let step = progress.step(gradient);
            if step != Step::Extrapolate {
                diis.clear();
            }
            if step == Step::Careful {
                let mut fock = point.fock;
                self.shift_empty_orbitals(&mut fock, &densities);
                let new = self.densities(&fock)?;
                for (density, new) in densities.iter_mut().zip(new) {
                    *density = Scale(DAMPING) * &*density + Scale(1.0 - DAMPING) * new;
                }
            } else {
                let fock = diis.extrapolate(point.fock, point.gradient);
                densities = self.densities(&fock)?;
            }
        }
        Err(ScfError::NotConverged {
            iterations: o.max_iter,
            energy_change,
            gradient,
        })
    }

    /// Raises the energy of the empty orbitals, so that they mix less with the occupied ones.
    fn shift_empty_orbitals(&self, focks: &mut [Mat<f64>], densities: &[Mat<f64>]) {
        for (fock, density) in focks.iter_mut().zip(densities) {
            let occupied = &self.overlap * density * &self.overlap;
            *fock +=
                Scale(LEVEL_SHIFT) * (&self.overlap - Scale(1.0 / self.per_orbital) * occupied);
        }
    }

    /// Densities of the lowest orbitals.
    fn densities(&self, focks: &[Mat<f64>]) -> Result<Vec<Mat<f64>>, ScfError> {
        let pairs = focks.iter().zip(&self.occupied);
        pairs
            .map(|(fock, &occupied)| {
                let (_, coefficients) = orbitals(fock.as_ref(), self.x.as_ref())?;
                let occupied = coefficients.subcols(0, occupied);
                Ok(Scale(self.per_orbital) * (occupied * occupied.transpose()))
            })
            .collect()
    }

    fn point(
        &self,
        densities: &[Mat<f64>],
        built: &mut Option<TwoElectron>,
        rebuild_every: usize,
    ) -> Result<Point, ScfError> {
        let new = match built.take() {
            Some(last) if last.increments + 1 < rebuild_every => {
                let pairs = densities.iter().zip(&last.densities);
                let change: Vec<Mat<f64>> = pairs.map(|(new, old)| new - old).collect();
                let mut fock = self.two_electron(&change);
                for (fock, last) in fock.iter_mut().zip(&last.fock) {
                    *fock += last;
                }
                // The same as from the new matrices alone if these were exact. But the integrals
                // left out from them are here multiplied by the small change of the density, not
                // by all of it, which would keep the energy moving after the orbitals have
                // converged.
                let energy = last.energy
                    + two_electron_energy(&change, &last.fock)
                    + two_electron_energy(&change, &fock);
                TwoElectron {
                    densities: densities.to_vec(),
                    fock,
                    energy,
                    increments: last.increments + 1,
                }
            }
            _ => {
                let fock = self.two_electron(densities);
                TwoElectron {
                    densities: densities.to_vec(),
                    energy: two_electron_energy(densities, &fock),
                    fock,
                    increments: 0,
                }
            }
        };
        let views: Vec<_> = densities.iter().map(|d| d.as_ref()).collect();
        let xc = self.xc.as_ref().map(|xc| xc.build(&views));
        let mut energy = self.repulsion + new.energy + xc.as_ref().map_or(0.0, |xc| xc.energy);
        let (mut focks, mut gradients) = (Vec::new(), Vec::new());
        let mut largest_gradient = 0.0_f64;
        for (spin, (density, two_electron)) in densities.iter().zip(&new.fock).enumerate() {
            let mut fock = &self.core + two_electron;
            energy += trace_of_product(density.as_ref(), self.core.as_ref());
            if let Some(xc) = &xc {
                fock += &xc.potentials[spin];
            }
            let gradient = orbital_gradient(
                fock.as_ref(),
                density.as_ref(),
                self.overlap.as_ref(),
                self.x.as_ref(),
            );
            let largest = largest(gradient.as_ref());
            if largest.is_nan() {
                return Err(ScfError::NotFinite {
                    quantity: "orbital gradient",
                });
            }
            largest_gradient = largest_gradient.max(largest);
            focks.push(fock);
            gradients.push(gradient);
        }
        if !energy.is_finite() {
            return Err(ScfError::NotFinite { quantity: "energy" });
        }
        *built = Some(new);
        Ok(Point {
            energy,
            electrons: xc.map(|xc| xc.electrons),
            fock: focks,
            gradient: gradients,
            largest_gradient,
        })
    }

    /// Coulomb of all electrons, minus the share of exchange with those of the same spin.
    fn two_electron(&self, densities: &[Mat<f64>]) -> Vec<Mat<f64>> {
        let n = self.core.nrows();
        let views: Vec<_> = densities.iter().map(|d| d.as_ref()).collect();
        let exchange = self.exact_exchange != 0.0;
        let parts = if exchange || self.fitted.is_none() {
            self.jk.build(&views, exchange)
        } else {
            densities.iter().map(|_| (Mat::zeros(n, n), None)).collect()
        };
        let mut coulomb = Mat::zeros(n, n);
        if let Some(fitted) = &self.fitted {
            let mut total = Mat::zeros(n, n);
            for density in densities {
                total += density;
            }
            coulomb = fitted.coulomb(total.as_ref());
        } else {
            for (j, _) in &parts {
                coulomb += j;
            }
        }
        parts
            .into_iter()
            .map(|(_, exchange)| match exchange {
                Some(k) => &coulomb - Scale(self.exact_exchange / self.per_orbital) * k,
                None => coulomb.clone(),
            })
            .collect()
    }

    /// Expectation value of S², from the overlap of the two spins' orbitals: Szabo and Ostlund,
    /// Modern Quantum Chemistry, eq. 2.271.
    fn s_squared(&self, spins: &[SpinState]) -> f64 {
        let [alpha, beta] = spins else {
            return 0.0;
        };
        let common = &self.overlap * &beta.density * &self.overlap;
        let common = trace_of_product(alpha.density.as_ref(), common.as_ref());
        exact_s_squared(alpha.occupied - beta.occupied) + beta.occupied as f64 - common
    }

    fn finish(
        &self,
        densities: Vec<Mat<f64>>,
        point: Point,
        iterations: usize,
    ) -> Result<ScfResult, ScfError> {
        let mut spins = Vec::new();
        for ((density, fock), &occupied) in
            densities.into_iter().zip(&point.fock).zip(&self.occupied)
        {
            let (energies, coefficients) = orbitals(fock.as_ref(), self.x.as_ref())?;
            spins.push(SpinState {
                coefficients,
                energies,
                occupied,
                density,
            });
        }
        let electrons = self.per_orbital * self.occupied.iter().sum::<usize>() as f64;
        let mut warnings = Vec::new();
        if let Some(found) = point.electrons
            && (found - electrons).abs() > LOST_ELECTRONS * electrons
        {
            warnings.push(format!(
                "the grid finds {found:.4} electrons instead of {electrons}, so the energy may \
                 be inaccurate; use a finer grid"
            ));
        }
        Ok(ScfResult {
            energy: point.energy,
            s_squared: self.s_squared(&spins),
            spins,
            iterations,
            dropped_functions: 0,
            density_fitted: false,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_progress_is_left_alone() {
        let mut progress = Progress::new();
        let mut gradient = 1.0;
        for _ in 0..100 {
            assert_eq!(progress.step(gradient), Step::Extrapolate);
            // Halves about every 7 iterations.
            gradient *= 0.9;
        }
    }

    #[test]
    fn a_stall_starts_recovery_and_a_small_gradient_ends_it() {
        let mut progress = Progress::new();
        assert!((0..PATIENCE).all(|_| progress.step(0.5) == Step::Extrapolate));
        assert_eq!(progress.step(0.5), Step::Careful);
        assert_eq!(progress.step(0.1), Step::Careful);
        assert_eq!(progress.step(0.009), Step::Extrapolate);
    }

    #[test]
    fn a_stall_near_the_end_only_restarts_diis() {
        let mut progress = Progress::new();
        assert!((0..PATIENCE).all(|_| progress.step(0.009) == Step::Extrapolate));
        assert_eq!(progress.step(0.009), Step::Restart);
        assert_eq!(progress.step(0.009), Step::Extrapolate);
    }
}
