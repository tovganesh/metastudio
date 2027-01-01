//! The molecular tailoring approach: a large molecule as a signed sum of overlapping fragments.
//!
//! The method follows V. Ganesh, R. K. Dongare, P. Balanarayan and S. R. Gadre, J. Chem. Phys.
//! 125, 104109 (2006), doi:10.1063/1.2339019. Atoms count from 0 and lengths are in bohr.

mod atoms;
mod caps;
mod error;
mod fragmenter;
mod frequencies;
mod goodness;
mod hessian;
mod model;
mod parts;
mod run;
#[cfg(test)]
mod samples;
mod set;
mod signs;
mod units;

pub use atoms::AtomSet;
pub use caps::Cap;
pub use error::MtaError;
pub use fragmenter::{FragmentLimits, Fragmenter, SphereFragmenter, relative_cost};
pub use frequencies::{VibrationRecord, Vibrations, frequencies, not_optimized, vibration_record};
pub use goodness::Goodness;
pub use hessian::{SecondDerivatives, hessian};
pub use model::{MakeModel, MtaModel, MtaOptions, Watch};
pub use run::{AtomRecord, MtaRecord, TermDone, TermKind, TermRecord};
pub use set::FragmentSet;
pub use signs::{Term, check_counts, signed_terms};
pub use units::Units;
