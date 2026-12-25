//! Kernels for s, p and d shells and at most one f shell, written by the build script. See `codegen`.

use crate::engine::Primitive;
use crate::simd::{LANES, Lanes, Register, xyz};

/// Adds one primitive quartet's (e0|f0) integrals to the last argument, given (00|00)ᵐ.
///
/// # Safety
/// The computer must have the instruction set that the kernel was looked up for.
pub(crate) type Kernel = unsafe fn(&Primitive<Lanes>, &[Lanes], &mut [Lanes]);

#[allow(clippy::all, unused_variables)]
mod generated {
    use super::*;
    #[cfg(target_arch = "aarch64")]
    use crate::simd::arm::Pair;
    #[cfg(target_arch = "x86_64")]
    use crate::simd::x86::Avx2;
    include!(concat!(env!("OUT_DIR"), "/kernels.rs"));
}

pub(crate) use generated::*;
