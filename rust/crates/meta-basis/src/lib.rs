//! Gaussian basis sets: the built-in library, shells, and spherical functions.
//!
//! Every contracted function has self-overlap 1. Cartesian functions run in the order
//! xx, xy, xz, yy, yz, zz; spherical ones from m = -l to l, except p, which is x, y, z.

mod error;
mod library;
mod shell;
mod spherical;

pub use error::BasisError;
pub use library::available;
pub use shell::{AngularKind, BasisSet, Shell};
pub use spherical::{MAX_L, cart_scale, cart_to_sph, n_cart, n_sph};
