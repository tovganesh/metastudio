//! Gaussian integrals.

mod boys;
#[cfg(feature = "oracle")]
pub mod oracle;

pub use boys::{MAX_ORDER, boys, boys_lanes};
