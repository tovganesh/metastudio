//! The self-consistent field procedure.

use faer::{Mat, Scale};
use meta_basis::BasisSet;
use meta_ints::{kinetic, nuclear, overlap};
use meta_mol::Molecule;

use crate::diis::Diis;
use crate::guess::sad_density;
use crate::jk::JkBuilder;
use crate::method::{Reference, ScfError, ScfOptions, ScfResult, SpinState};
use crate::orth::{is_finite, largest, orbital_gradient, orbitals, orthonormal, trace_of_product};

/// The orbital gradient has to halve within this many iterations.
const PATIENCE: usize = 10;
/// Careful steps are taken only while the orbital gradient is above this.
const RECOVERED: f64 = 1e-2;
/// Hartree added to the energies of empty orbitals in careful steps.
const LEVEL_SHIFT: f64 = 0.3;
/// Share of the previous density kept in careful steps.
const DAMPING: f64 = 0.3;

/// Computes the Hartree-Fock energy and orbitals of a molecule.
///
/// `guess` is a density to start from: that of all electrons if restricted, otherwise alpha and
/// beta. Runs on the threads of the current rayon pool.
pub fn run_hf(
    m: &Molecule,
    basis: &BasisSet,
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
        Reference::Unrestricted => {
            return Err(ScfError::Unsupported {
                what: "unrestricted calculations are not available yet".to_string(),
            });
        }
    };
    let overlap = overlap(basis);
    let x = orthonormal(overlap.as_ref(), o.overlap_cutoff)?;
    if alpha > x.ncols() {
        return Err(ScfError::TooFewFunctions {
            functions: x.ncols(),
            electrons: alpha + beta,
        });
    }
    let system = System {
        core: kinetic(basis) + nuclear(basis, m),
        jk: JkBuilder::new(basis, o.thresholds),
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
    Ok(result)
}

fn starting_densities(
    m: &Molecule,
    basis: &BasisSet,
    system: &System,
    guess: Option<&[Mat<f64>]>,
) -> Result<Vec<Mat<f64>>, ScfError> {
    let n = basis.len();
    let Some(guess) = guess else {
        let atoms = sad_density(m, basis)?;
        let electrons = trace_of_product(atoms.as_ref(), system.overlap.as_ref());
        // The atoms are neutral and do not know the spins.
        let share = |&occupied: &usize| system.per_orbital * occupied as f64 / electrons;
        return Ok(system
            .occupied
            .iter()
            .map(|occupied| Scale(share(occupied)) * &atoms)
            .collect());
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
    Ok(guess.to_vec())
}

/// What stays the same during the iterations.
struct System<'a> {
    overlap: Mat<f64>,
    core: Mat<f64>,
    x: Mat<f64>,
    jk: JkBuilder<'a>,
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
    /// Builds since the last one from the full density.
    increments: usize,
}

/// Energy, Fock matrices and orbital gradients of some densities.
struct Point {
    energy: f64,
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
                TwoElectron {
                    densities: densities.to_vec(),
                    fock,
                    increments: last.increments + 1,
                }
            }
            _ => TwoElectron {
                densities: densities.to_vec(),
                fock: self.two_electron(densities),
                increments: 0,
            },
        };
        let mut energy = self.repulsion;
        let (mut focks, mut gradients) = (Vec::new(), Vec::new());
        let mut largest_gradient = 0.0_f64;
        for (density, two_electron) in densities.iter().zip(&new.fock) {
            let fock = &self.core + two_electron;
            energy += 0.5 * trace_of_product(density.as_ref(), (&self.core + &fock).as_ref());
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
            fock: focks,
            gradient: gradients,
            largest_gradient,
        })
    }

    /// Coulomb of all electrons minus exchange with those of the same spin.
    fn two_electron(&self, densities: &[Mat<f64>]) -> Vec<Mat<f64>> {
        let n = self.core.nrows();
        let views: Vec<_> = densities.iter().map(|d| d.as_ref()).collect();
        let parts = self.jk.build(&views, true);
        let mut coulomb = Mat::zeros(n, n);
        for (j, _) in &parts {
            coulomb += j;
        }
        parts
            .into_iter()
            .map(|(_, k)| {
                let exchange = k.expect("exchange was asked for");
                &coulomb - Scale(1.0 / self.per_orbital) * exchange
            })
            .collect()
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
        Ok(ScfResult {
            energy: point.energy,
            spins,
            iterations,
            dropped_functions: 0,
            s_squared: 0.0,
            warnings: Vec::new(),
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
