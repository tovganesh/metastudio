//! Finds geometries of lowest energy with any [`EnergyModel`](meta_mol::EnergyModel).
//!
//! Lengths are in bohr, angles in radian and energies in hartree.

mod coords;
mod hessian;
mod primitive;
#[cfg(test)]
mod random;
mod step;
mod vector;
