use meta_mol::ModelError;
use thiserror::Error;

/// Why there is no optimized geometry.
#[derive(Debug, Error)]
pub enum OptError {
    #[error(
        "the geometry did not converge in {steps} steps (largest gradient component \
         {max_gradient:.1e} hartree/bohr); allow more steps, or check the starting geometry"
    )]
    NotConverged { steps: usize, max_gradient: f64 },
    #[error("no energy for step {step}: {source}")]
    Energy { step: usize, source: ModelError },
    #[error("the energy model gives no gradient, which an optimization needs")]
    NoGradient,
    #[error("stopped after step {step}: {reason}")]
    Stopped { step: usize, reason: String },
    #[error("{0}")]
    BadOptions(String),
    #[error("cannot continue the earlier run: {0}")]
    Mismatch(String),
    #[error("cannot use {path}: {message}")]
    File { path: String, message: String },
}
