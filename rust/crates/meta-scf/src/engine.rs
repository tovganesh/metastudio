//! The engine as an energy model, and the record of what it did.

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use faer::Mat;
use meta_basis::{AngularKind, BasisSet};
use meta_mol::{EnergyModel, Evaluation, ModelError, Molecule, Need};
use serde::{Deserialize, Serialize};

use crate::gradient::no_fitted_gradient;
use crate::ri::FITTING_SET;
use crate::{Reference, ScfError, ScfOptions, Theory, dipole, gradient, mulliken_charges, run_scf};

/// Hartree-Fock or a density functional with a basis set, for any molecule.
#[derive(Clone, Debug)]
pub struct QmEngine {
    pub theory: Theory,
    /// Name of a built-in basis set.
    pub basis: String,
    /// `None` uses the basis set's own convention.
    pub kind: Option<AngularKind>,
    /// `None` is restricted for singlets, otherwise unrestricted.
    pub reference: Option<Reference>,
    pub options: ScfOptions,
}

impl QmEngine {
    /// An engine with default settings.
    pub fn new(theory: Theory, basis: &str) -> Self {
        Self {
            theory,
            basis: basis.to_string(),
            kind: None,
            reference: None,
            options: ScfOptions::default(),
        }
    }

    /// Runs a calculation on the threads of the current rayon pool.
    pub fn run(&self, m: &Molecule, need: Need) -> Result<RunRecord, ScfError> {
        self.run_from(m, need, None).map(|(record, _)| record)
    }

    /// Everything that changes the energy of a molecule, separated by "; ".
    pub fn label(&self, m: &Molecule) -> Result<String, ScfError> {
        let basis = BasisSet::load(&self.basis, m, self.kind)?;
        let o = &self.options;
        let grid = match self.theory {
            Theory::HartreeFock => "no grid".to_string(),
            Theory::Dft { grid, .. } => format!(
                "grid of {} by {} points{}",
                grid.radial,
                grid.angular,
                if grid.prune { ", pruned" } else { "" }
            ),
        };
        Ok([
            format!("method {}", self.theory.name()),
            format!("basis {}", basis.name()),
            format!("{} functions", kind_name(basis.kind())),
            format!("{} orbitals", reference_name(self.reference_for(m))),
            grid,
            if o.density_fitting {
                format!("density fitting with {FITTING_SET}")
            } else {
                "no density fitting".to_string()
            },
            format!(
                "thresholds {:e} {:e} {:e} {:e} {:e}",
                o.energy_tol,
                o.gradient_tol,
                o.thresholds.coulomb,
                o.thresholds.exchange,
                o.overlap_cutoff
            ),
        ]
        .join("; "))
    }

    /// An energy model for many similar geometries of a molecule.
    pub fn reusing_density(self) -> ReusingEngine {
        ReusingEngine {
            engine: self,
            last: Mutex::new(None),
        }
    }

    /// The same, converged well enough for differences of gradients. They magnify errors of the
    /// gradient a hundred times.
    #[must_use]
    pub fn for_second_derivatives(mut self) -> Self {
        let o = &mut self.options;
        o.energy_tol = o.energy_tol.min(1e-9);
        o.gradient_tol = o.gradient_tol.min(1e-7);
        self
    }

    /// The same with more iterations, for a calculation that failed.
    #[must_use]
    pub fn careful(mut self) -> Self {
        self.options.max_iter = self.options.max_iter.saturating_mul(3);
        self
    }

    fn reference_for(&self, m: &Molecule) -> Reference {
        self.reference.unwrap_or(match m.multiplicity() {
            1 => Reference::Restricted,
            _ => Reference::Unrestricted,
        })
    }

    /// Also returns the densities. If the SCF fails with those given, it starts as usual.
    fn run_from(
        &self,
        m: &Molecule,
        need: Need,
        guess: Option<&[Mat<f64>]>,
    ) -> Result<(RunRecord, Vec<Mat<f64>>), ScfError> {
        let start = Instant::now();
        let o = &self.options;
        if o.density_fitting && need == Need::Gradient {
            return Err(no_fitted_gradient());
        }
        let basis = BasisSet::load(&self.basis, m, self.kind)?;
        let reference = self.reference_for(m);
        let scf = |guess| run_scf(m, &basis, &self.theory, reference, o, guess);
        let result = match guess {
            Some(_) => scf(guess).or_else(|_| scf(None))?,
            None => scf(None)?,
        };
        let gradient = match need {
            Need::Energy => None,
            Need::Gradient => Some(gradient(m, &basis, &self.theory, &result)?),
        };
        let atoms = m.atoms().iter().map(|atom| AtomRecord {
            symbol: atom.element.symbol().to_string(),
            position: atom.position,
        });
        let (functional, grid) = match self.theory {
            Theory::HartreeFock => (None, None),
            Theory::Dft { functional, grid } => (
                Some(functional.description().to_string()),
                Some(GridRecord {
                    radial: grid.radial,
                    angular: grid.angular,
                    pruned: grid.prune,
                }),
            ),
        };
        let mut approximations = Vec::new();
        if result.density_fitted {
            approximations.push(format!("Coulomb by density fitting with {FITTING_SET}"));
        }
        let record = RunRecord {
            program: "MeTA Studio".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            units: "bohr, hartree, electron charge".to_string(),
            atoms: atoms.collect(),
            charge: m.charge(),
            multiplicity: m.multiplicity(),
            method: self.theory.name().to_string(),
            functional,
            reference: reference_name(reference).to_string(),
            basis: basis.name().to_string(),
            kind: kind_name(basis.kind()).to_string(),
            functions: basis.len(),
            grid,
            thresholds: ThresholdRecord {
                energy: o.energy_tol,
                orbital_gradient: o.gradient_tol,
                coulomb: o.thresholds.coulomb,
                exchange: o.thresholds.exchange,
                overlap: o.overlap_cutoff,
            },
            approximations,
            threads: rayon::current_num_threads(),
            energy: result.energy,
            gradient,
            iterations: result.iterations,
            dropped_functions: result.dropped_functions,
            s_squared: result.s_squared,
            dipole: dipole(m, &basis, &result),
            charges: mulliken_charges(m, &basis, &result),
            warnings: result.warnings,
            wall_seconds: start.elapsed().as_secs_f64(),
        };
        let densities = result.spins.into_iter().map(|spin| spin.density);
        Ok((record, densities.collect()))
    }
}

fn reference_name(reference: Reference) -> &'static str {
    match reference {
        Reference::Restricted => "restricted",
        Reference::Unrestricted => "unrestricted",
    }
}

fn kind_name(kind: AngularKind) -> &'static str {
    match kind {
        AngularKind::Cartesian => "cartesian",
        AngularKind::Spherical => "spherical",
    }
}

impl EnergyModel for QmEngine {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        evaluation(self.run(m, need))
    }
}

fn evaluation(result: Result<RunRecord, ScfError>) -> Result<Evaluation, ModelError> {
    let record = result.map_err(|error| ModelError {
        message: error.to_string(),
        source: Some(Box::new(error)),
    })?;
    Ok(Evaluation {
        energy: record.energy,
        gradient: record.gradient,
        warnings: record.warnings,
        surface: 0,
    })
}

/// A [`QmEngine`] that starts from the densities of its last calculation, which saves iterations
/// when the atoms have moved little.
#[derive(Debug)]
pub struct ReusingEngine {
    engine: QmEngine,
    last: Mutex<Option<Last>>,
}

/// The last calculation that converged.
#[derive(Debug)]
struct Last {
    molecule: Molecule,
    densities: Vec<Mat<f64>>,
    record: RunRecord,
}

impl ReusingEngine {
    /// As [`QmEngine::run`], from the last densities if they are for the same atoms, charge and
    /// multiplicity.
    pub fn run(&self, m: &Molecule, need: Need) -> Result<RunRecord, ScfError> {
        let guess = self.with_last(|last| {
            let last = last.as_ref().filter(|last| same_kind(&last.molecule, m));
            last.map(|last| last.densities.clone())
        });
        let (record, densities) = self.engine.run_from(m, need, guess.as_deref())?;
        self.with_last(|last| {
            *last = Some(Last {
                molecule: m.clone(),
                densities,
                record: record.clone(),
            });
        });
        Ok(record)
    }

    /// The energy and gradient of a geometry, without a calculation if it was the last one.
    pub fn record_at(&self, m: &Molecule) -> Result<RunRecord, ScfError> {
        let known = self.with_last(|last| {
            let last = last.as_ref().filter(|last| last.molecule == *m);
            last.map(|last| last.record.clone())
        });
        match known.filter(|record| record.gradient.is_some()) {
            Some(record) => Ok(record),
            None => self.run(m, Need::Gradient),
        }
    }

    fn with_last<T>(&self, f: impl FnOnce(&mut Option<Last>) -> T) -> T {
        // It is only ever replaced as a whole, so a panic elsewhere cannot have damaged it.
        f(&mut self.last.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Whether the molecules differ in nothing but the positions of the atoms.
fn same_kind(a: &Molecule, b: &Molecule) -> bool {
    let elements = |m: &Molecule| m.atoms().iter().map(|a| a.element).collect::<Vec<_>>();
    (a.charge(), a.multiplicity()) == (b.charge(), b.multiplicity()) && elements(a) == elements(b)
}

impl EnergyModel for ReusingEngine {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        evaluation(self.run(m, need))
    }
}

/// Everything needed to repeat a calculation, and what came out. In atomic units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub program: String,
    pub version: String,
    /// Says so to readers of the file.
    pub units: String,
    pub atoms: Vec<AtomRecord>,
    pub charge: i32,
    pub multiplicity: u32,
    /// As given to [`Theory::parse`].
    pub method: String,
    /// What the functional consists of; `None` for Hartree-Fock.
    pub functional: Option<String>,
    /// `restricted` or `unrestricted`
    pub reference: String,
    pub basis: String,
    /// `cartesian` or `spherical`
    pub kind: String,
    /// Number of basis functions.
    pub functions: usize,
    pub grid: Option<GridRecord>,
    pub thresholds: ThresholdRecord,
    pub approximations: Vec<String>,
    pub threads: usize,
    pub energy: f64,
    /// If it was asked for.
    pub gradient: Option<Vec<[f64; 3]>>,
    pub iterations: usize,
    pub dropped_functions: usize,
    pub s_squared: f64,
    pub dipole: [f64; 3],
    /// Mulliken's.
    pub charges: Vec<f64>,
    pub warnings: Vec<String>,
    pub wall_seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AtomRecord {
    pub symbol: String,
    pub position: [f64; 3],
}

/// Points around each atom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridRecord {
    pub radial: usize,
    pub angular: usize,
    pub pruned: bool,
}

/// See [`ScfOptions`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThresholdRecord {
    pub energy: f64,
    pub orbital_gradient: f64,
    pub coulomb: f64,
    pub exchange: f64,
    pub overlap: f64,
}

#[cfg(test)]
mod tests {
    use meta_mol::read_xyz;

    use super::*;

    #[test]
    fn useless_densities_are_replaced_by_the_usual_start() {
        let m = read_xyz("2\n\nH 0 0 0\nH 0 0 0.74\n", 0, 1).unwrap();
        let engine = QmEngine::new(Theory::HartreeFock, "STO-3G").reusing_density();
        let good = engine.run(&m, Need::Energy).unwrap();
        for density in [Mat::full(2, 2, f64::NAN), Mat::zeros(5, 5)] {
            engine.with_last(|last| last.as_mut().unwrap().densities = vec![density]);
            let again = engine.run(&m, Need::Energy).unwrap();
            assert!((again.energy - good.energy).abs() < 1e-12);
            assert_eq!(again.iterations, good.iterations);
        }
    }
}
