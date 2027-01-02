//! Molecules, their file formats, and the interface every energy model implements.
//!
//! Coordinates are in bohr and energies in hartree. Files are in ångström.

mod bonds;
mod element;
mod error;
mod io;
mod model;
mod molecule;
mod near;

pub use element::Element;
pub use error::MolError;
pub use io::{read_file, read_sdf, read_xyz, write_file, write_xyz};
pub use model::{EnergyModel, Evaluation, ModelError, Need};
pub use molecule::{Atom, Bond, BondOrder, Molecule};

/// One bohr in ångström (CODATA 2018).
pub const BOHR_IN_ANGSTROM: f64 = 0.529177210903;
