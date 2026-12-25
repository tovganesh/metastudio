//! Gaussian integrals.
//!
//! Matrices are in the order of the basis set's functions, each with self-overlap 1.

mod boys;
mod deriv;
mod engine;
mod hgp;
mod one_electron;
#[cfg(feature = "oracle")]
pub mod oracle;
mod pair;
mod rys;
mod simd;

pub use boys::{MAX_ORDER, boys, boys_lanes};
pub use deriv::{PairDensity, eri_gradient, kinetic_gradient, nuclear_gradient, overlap_gradient};
pub use engine::EriEngine;
pub use one_electron::{dipole, kinetic, nuclear, overlap, potential_at};
pub use pair::ShellPairs;
pub use simd::{SimdLevel, simd_level};
