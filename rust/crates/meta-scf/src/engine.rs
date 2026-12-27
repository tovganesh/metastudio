//! The engine as an energy model, and the record of what it did.

use std::time::Instant;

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
        let start = Instant::now();
        let o = &self.options;
        if o.density_fitting && need == Need::Gradient {
            return Err(no_fitted_gradient());
        }
        let basis = BasisSet::load(&self.basis, m, self.kind)?;
        let reference = self.reference.unwrap_or(match m.multiplicity() {
            1 => Reference::Restricted,
            _ => Reference::Unrestricted,
        });
        let result = run_scf(m, &basis, &self.theory, reference, o, None)?;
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
        Ok(RunRecord {
            program: "MeTA Studio".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            units: "bohr, hartree, electron charge".to_string(),
            atoms: atoms.collect(),
            charge: m.charge(),
            multiplicity: m.multiplicity(),
            method: self.theory.name().to_string(),
            functional,
            reference: match reference {
                Reference::Restricted => "restricted",
                Reference::Unrestricted => "unrestricted",
            }
            .to_string(),
            basis: basis.name().to_string(),
            kind: match basis.kind() {
                AngularKind::Cartesian => "cartesian",
                AngularKind::Spherical => "spherical",
            }
            .to_string(),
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
        })
    }
}

impl EnergyModel for QmEngine {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        let record = self.run(m, need).map_err(|error| ModelError {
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
