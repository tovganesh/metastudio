//! Finds geometries of lowest energy with any [`EnergyModel`](meta_mol::EnergyModel).
//!
//! Lengths are in bohr, angles in radian and energies in hartree.

mod coords;
mod error;
mod hessian;
mod optimizer;
mod primitive;
#[cfg(test)]
mod random;
mod step;
mod vector;

pub use error::OptError;
pub use optimizer::{Limits, OptOptions, Optimized, Progress, Step, optimize};
