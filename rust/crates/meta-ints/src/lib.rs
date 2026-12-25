//! Gaussian integrals.
//!
//! Matrices are in the order of the basis set's functions, each with self-overlap 1.

mod boys;
mod one_electron;
#[cfg(feature = "oracle")]
pub mod oracle;

pub use boys::{MAX_ORDER, boys, boys_lanes};
pub use one_electron::{dipole, kinetic, nuclear, overlap, potential_at};
