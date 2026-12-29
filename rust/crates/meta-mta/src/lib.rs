//! The molecular tailoring approach: a large molecule as a signed sum of overlapping fragments.
//!
//! The method follows V. Ganesh, R. K. Dongare, P. Balanarayan and S. R. Gadre, J. Chem. Phys.
//! 125, 104109 (2006), doi:10.1063/1.2339019. Atoms count from 0 and lengths are in bohr.

mod atoms;
mod error;
#[cfg(test)]
mod samples;
mod signs;
mod units;

pub use atoms::AtomSet;
pub use error::MtaError;
pub use signs::{Term, check_counts, signed_terms};
pub use units::Units;
