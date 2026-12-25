use thiserror::Error;

use crate::Molecule;

/// What a caller wants computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Energy,
    /// The energy and its gradient.
    Gradient,
}

/// Energy in hartree and, when asked for, its gradient in hartree per bohr.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    pub energy: f64,
    pub gradient: Option<Vec<[f64; 3]>>,
    pub warnings: Vec<String>,
}

/// Anything that gives a molecule an energy: Hartree-Fock, DFT, or a fragment expansion.
pub trait EnergyModel: Send + Sync {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError>;
}

#[derive(Debug, Error)]
#[error("{message}")]
pub struct ModelError {
    pub message: String,
    pub source: Option<Box<dyn std::error::Error + Send + Sync>>,
}
