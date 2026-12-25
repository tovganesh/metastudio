//! Four numbers at a time, one for each shell quartet of a batch.
//!
//! The integral code is written once against [`Vector`] and compiled for each instruction set.
//! That only works if everything between the compiled entry point and the arithmetic is inlined,
//! which is why those functions are marked `inline(always)`.

use std::ops::{Add, Div, Mul, Sub};
use std::sync::LazyLock;

/// Number of quartets computed together.
pub(crate) const LANES: usize = 4;

/// Instruction sets the two-electron integrals can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimdLevel {
    /// Plain Rust, which runs anywhere.
    Portable,
    /// AVX2 with fused multiply-add, on x86-64.
    Avx2,
    /// NEON, on 64-bit ARM.
    Neon,
}

impl SimdLevel {
    /// Whether this computer can run it.
    pub fn is_available(self) -> bool {
        match self {
            Self::Portable => true,
            #[cfg(target_arch = "x86_64")]
            Self::Avx2 => is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma"),
            #[cfg(target_arch = "aarch64")]
            Self::Neon => std::arch::is_aarch64_feature_detected!("neon"),
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }
}

/// The instruction set in use: the best one available, detected once. Setting the environment
/// variable `METASTUDIO_SIMD` to `portable` turns the special instructions off.
pub fn simd_level() -> SimdLevel {
    static LEVEL: LazyLock<SimdLevel> = LazyLock::new(|| {
        if std::env::var("METASTUDIO_SIMD").is_ok_and(|v| v.eq_ignore_ascii_case("portable")) {
            return SimdLevel::Portable;
        }
        [SimdLevel::Avx2, SimdLevel::Neon]
            .into_iter()
            .find(|level| level.is_available())
            .unwrap_or(SimdLevel::Portable)
    });
    *LEVEL
}

/// Memory for one vector.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(32))]
pub(crate) struct Lanes(pub [f64; LANES]);

/// Arithmetic on [`LANES`] numbers.
pub(crate) trait Vector:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    fn splat(value: f64) -> Self;
    fn load(from: &Lanes) -> Self;
    fn store(self, to: &mut Lanes);
    fn sqrt(self) -> Self;
    /// `self * factor + term`
    fn mul_add(self, factor: Self, term: Self) -> Self;
}

#[derive(Clone, Copy)]
pub(crate) struct Portable([f64; LANES]);

macro_rules! portable_operator {
    ($trait:ident, $method:ident, $operator:tt) => {
        impl $trait for Portable {
            type Output = Self;
            #[inline(always)]
            fn $method(self, other: Self) -> Self {
                let (a, b) = (self.0, other.0);
                Self([a[0] $operator b[0], a[1] $operator b[1], a[2] $operator b[2], a[3] $operator b[3]])
            }
        }
    };
}
portable_operator!(Add, add, +);
portable_operator!(Sub, sub, -);
portable_operator!(Mul, mul, *);
portable_operator!(Div, div, /);

impl Vector for Portable {
    #[inline(always)]
    fn splat(value: f64) -> Self {
        Self([value; LANES])
    }
    #[inline(always)]
    fn load(from: &Lanes) -> Self {
        Self(from.0)
    }
    #[inline(always)]
    fn store(self, to: &mut Lanes) {
        to.0 = self.0;
    }
    #[inline(always)]
    fn sqrt(self) -> Self {
        Self(self.0.map(f64::sqrt))
    }
    #[inline(always)]
    fn mul_add(self, factor: Self, term: Self) -> Self {
        // f64::mul_add is a slow library call where the processor has no such instruction.
        self * factor + term
    }
}
