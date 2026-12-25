//! What a calculation is told, and what it returns.

use faer::Mat;
use meta_basis::BasisError;
use thiserror::Error;

use crate::dft::{Functional, GridSpec};
use crate::jk::JkThresholds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    /// Every orbital holds two electrons.
    Restricted,
    /// Separate orbitals for the two spins.
    Unrestricted,
}

/// How the energy of the electrons is computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theory {
    HartreeFock,
    Dft {
        functional: Functional,
        grid: GridSpec,
    },
}

impl Theory {
    /// Looks up `hf` or a functional by name, ignoring case. `grid` is for the functional.
    pub fn parse(name: &str, grid: GridSpec) -> Result<Self, ScfError> {
        if name.eq_ignore_ascii_case("hf") {
            return Ok(Self::HartreeFock);
        }
        let functional = Functional::parse(name)?;
        Ok(Self::Dft { functional, grid })
    }

    /// The name that [`parse`](Self::parse) accepts.
    pub fn name(self) -> &'static str {
        match self {
            Self::HartreeFock => "hf",
            Self::Dft { functional, .. } => functional.name(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ScfOptions {
    /// Converged when the energy changes by less than this, in hartree, and ...
    pub energy_tol: f64,
    /// ... no element of the orbital gradient is larger than this. Screening disturbs the
    /// gradient, so values below about 1e-7 also need smaller `thresholds`.
    pub gradient_tol: f64,
    pub max_iter: usize,
    /// Fock matrices that DIIS remembers.
    pub diis_size: usize,
    /// Combinations of basis functions with overlap eigenvalues below this are dropped.
    pub overlap_cutoff: f64,
    /// Other iterations only add the change of the density to the Fock matrix.
    pub full_rebuild_every: usize,
    pub thresholds: JkThresholds,
    /// Approximates the Coulomb energy by density fitting with def2-universal-jfit, which changes
    /// energies by less than 1e-4 hartree per atom with double-zeta basis sets, and by more with
    /// STO-3G. It saves the most time without exact exchange. There are no gradients with it.
    pub density_fitting: bool,
}

impl Default for ScfOptions {
    fn default() -> Self {
        Self {
            energy_tol: 1e-8,
            gradient_tol: 1e-6,
            max_iter: 100,
            diis_size: 8,
            overlap_cutoff: 1e-7,
            full_rebuild_every: 10,
            thresholds: JkThresholds::default(),
            density_fitting: false,
        }
    }
}

/// Orbitals of one spin, or of both in a restricted calculation.
#[derive(Clone, Debug)]
pub struct SpinState {
    /// One column for each orbital, lowest energy first.
    pub coefficients: Mat<f64>,
    /// Orbital energies in hartree.
    pub energies: Vec<f64>,
    /// Number of occupied orbitals.
    pub occupied: usize,
    /// Density of this spin's electrons; in a restricted calculation of all electrons.
    pub density: Mat<f64>,
}

#[derive(Clone, Debug)]
pub struct ScfResult {
    /// Total energy in hartree, with the repulsion of the nuclei.
    pub energy: f64,
    /// One entry if restricted, otherwise alpha and beta.
    pub spins: Vec<SpinState>,
    pub iterations: usize,
    /// Combinations of basis functions left out as nearly dependent.
    pub dropped_functions: usize,
    /// Expectation value of S².
    pub s_squared: f64,
    /// Whether the Coulomb energy is approximate.
    pub density_fitted: bool,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Error)]
pub enum ScfError {
    #[error(
        "the SCF did not converge in {iterations} iterations (last energy change \
         {energy_change:.1e} hartree, orbital gradient {gradient:.1e}); allow more iterations, \
         or check the geometry, charge and multiplicity"
    )]
    NotConverged {
        iterations: usize,
        energy_change: f64,
        gradient: f64,
    },
    #[error(
        "a restricted calculation needs multiplicity 1, not {multiplicity}; \
         use an unrestricted one"
    )]
    RestrictedNeedsSinglet { multiplicity: u32 },
    #[error(
        "{functions} independent basis functions cannot hold {electrons} electrons; \
         use a larger basis set"
    )]
    TooFewFunctions { functions: usize, electrons: usize },
    #[error("the {quantity} is not a finite number; check the geometry and the starting guess")]
    NotFinite { quantity: &'static str },
    #[error("there is no angular grid of {angular} points; choose one of {available:?}")]
    UnsupportedGrid {
        angular: usize,
        available: &'static [usize],
    },
    #[error("there is no functional named '{name}'; {hint}")]
    UnknownFunctional { name: String, hint: &'static str },
    #[error(
        "there is no orbital {index} of spin {spin}, counted from 0; the calculation has \
         {available} of that spin"
    )]
    NoSuchOrbital {
        spin: usize,
        index: usize,
        available: usize,
    },
    #[error("{what}")]
    Unsupported { what: String },
    #[error(transparent)]
    Basis(#[from] BasisError),
}
