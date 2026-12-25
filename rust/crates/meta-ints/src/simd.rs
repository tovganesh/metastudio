//! Four numbers at a time, one for each shell quartet of a batch.
//!
//! The integral code is written once against [`Vector`] and compiled for each instruction set.
//! That only works if everything between the compiled entry point and the arithmetic is inlined;
//! otherwise each addition becomes a function call. So those functions are `inline(always)`, and
//! vectors must not be touched inside closures, `map` included, which cannot be marked that way.

use std::ops::{Add, Div, Mul, Sub};
use std::sync::LazyLock;

use crate::hgp::{self, Kernel};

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

/// `[f(0), f(1), f(2)]`, for `xyz!(k => f(k))`.
macro_rules! xyz {
    ($k:ident => $value:expr) => {
        [
            {
                let $k = 0;
                $value
            },
            {
                let $k = 1;
                $value
            },
            {
                let $k = 2;
                $value
            },
        ]
    };
}
pub(crate) use xyz;

/// Arithmetic on numbers side by side.
pub(crate) trait Real:
    Copy + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self> + Div<Output = Self>
{
    fn splat(value: f64) -> Self;
    /// `self * factor + term`
    fn mul_add(self, factor: Self, term: Self) -> Self;
}

/// [`LANES`] numbers.
pub(crate) trait Vector: Real {
    fn load(from: &Lanes) -> Self;
    fn store(self, to: &mut Lanes);
    fn sqrt(self) -> Self;
    /// The generated kernel for these angular momenta, if there is one.
    fn kernel(l: [usize; 4]) -> Option<Kernel>;
}

/// The numbers in one register.
///
/// A generated kernel has thousands of variables. Compilers cope when each fits a register, but
/// take minutes when each is spread over several. So a kernel handles one register's lanes, and
/// runs again for the others.
pub(crate) trait Register: Real {
    const WIDTH: usize;
    /// The lanes from `first` on.
    fn load_from(from: &Lanes, first: usize) -> Self;
    fn store_from(self, to: &mut Lanes, first: usize);
}

impl Real for f64 {
    #[inline(always)]
    fn splat(value: f64) -> Self {
        value
    }
    #[inline(always)]
    fn mul_add(self, factor: Self, term: Self) -> Self {
        // f64::mul_add is a slow library call where the processor has no such instruction.
        self * factor + term
    }
}

impl Register for f64 {
    const WIDTH: usize = 1;
    #[inline(always)]
    fn load_from(from: &Lanes, first: usize) -> Self {
        from.0[first]
    }
    #[inline(always)]
    fn store_from(self, to: &mut Lanes, first: usize) {
        to.0[first] = self;
    }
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

impl Real for Portable {
    #[inline(always)]
    fn splat(value: f64) -> Self {
        Self([value; LANES])
    }
    #[inline(always)]
    fn mul_add(self, factor: Self, term: Self) -> Self {
        self * factor + term
    }
}

impl Vector for Portable {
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
    fn kernel(l: [usize; 4]) -> Option<Kernel> {
        hgp::portable(l)
    }
}

/// Implements an operator by calling an intrinsic.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
macro_rules! operator {
    ($trait:ident, $method:ident, $type:ident, $intrinsic:ident) => {
        impl $trait for $type {
            type Output = Self;
            #[inline(always)]
            fn $method(self, other: Self) -> Self {
                // SAFETY: values of this type exist only where the instruction set does.
                unsafe { Self($intrinsic(self.0, other.0)) }
            }
        }
    };
}

/// AVX2 and FMA. Only code reached through `target_feature` functions may use [`Avx2`].
#[cfg(target_arch = "x86_64")]
pub(crate) mod x86 {
    use std::arch::x86_64::*;

    use super::*;

    #[derive(Clone, Copy)]
    pub(crate) struct Avx2(__m256d);

    operator!(Add, add, Avx2, _mm256_add_pd);
    operator!(Sub, sub, Avx2, _mm256_sub_pd);
    operator!(Mul, mul, Avx2, _mm256_mul_pd);
    operator!(Div, div, Avx2, _mm256_div_pd);

    // SAFETY, for all blocks below: as for the operators, and `Lanes` is 32 bytes aligned to 32.
    impl Real for Avx2 {
        #[inline(always)]
        fn splat(value: f64) -> Self {
            unsafe { Self(_mm256_set1_pd(value)) }
        }
        #[inline(always)]
        fn mul_add(self, factor: Self, term: Self) -> Self {
            unsafe { Self(_mm256_fmadd_pd(self.0, factor.0, term.0)) }
        }
    }

    impl Vector for Avx2 {
        #[inline(always)]
        fn load(from: &Lanes) -> Self {
            unsafe { Self(_mm256_load_pd(from.0.as_ptr())) }
        }
        #[inline(always)]
        fn store(self, to: &mut Lanes) {
            unsafe { _mm256_store_pd(to.0.as_mut_ptr(), self.0) }
        }
        #[inline(always)]
        fn sqrt(self) -> Self {
            unsafe { Self(_mm256_sqrt_pd(self.0)) }
        }
        fn kernel(l: [usize; 4]) -> Option<Kernel> {
            hgp::avx2(l)
        }
    }

    impl Register for Avx2 {
        const WIDTH: usize = LANES;
        #[inline(always)]
        fn load_from(from: &Lanes, _first: usize) -> Self {
            Self::load(from)
        }
        #[inline(always)]
        fn store_from(self, to: &mut Lanes, _first: usize) {
            self.store(to);
        }
    }
}

/// NEON. Only code reached through `target_feature` functions may use these types.
#[cfg(target_arch = "aarch64")]
pub(crate) mod arm {
    use std::arch::aarch64::*;

    use super::*;

    /// One register.
    #[derive(Clone, Copy)]
    pub(crate) struct Pair(float64x2_t);

    operator!(Add, add, Pair, vaddq_f64);
    operator!(Sub, sub, Pair, vsubq_f64);
    operator!(Mul, mul, Pair, vmulq_f64);
    operator!(Div, div, Pair, vdivq_f64);

    // SAFETY, for all blocks below: as for the operators. The slices are checked to hold two
    // numbers.
    impl Real for Pair {
        #[inline(always)]
        fn splat(value: f64) -> Self {
            unsafe { Self(vdupq_n_f64(value)) }
        }
        #[inline(always)]
        fn mul_add(self, factor: Self, term: Self) -> Self {
            unsafe { Self(vfmaq_f64(term.0, self.0, factor.0)) }
        }
    }

    impl Register for Pair {
        const WIDTH: usize = 2;
        #[inline(always)]
        fn load_from(from: &Lanes, first: usize) -> Self {
            unsafe { Self(vld1q_f64(from.0[first..first + 2].as_ptr())) }
        }
        #[inline(always)]
        fn store_from(self, to: &mut Lanes, first: usize) {
            unsafe { vst1q_f64(to.0[first..first + 2].as_mut_ptr(), self.0) }
        }
    }

    /// Two registers.
    #[derive(Clone, Copy)]
    pub(crate) struct Neon(Pair, Pair);

    macro_rules! both {
        ($trait:ident, $method:ident) => {
            impl $trait for Neon {
                type Output = Self;
                #[inline(always)]
                fn $method(self, other: Self) -> Self {
                    Self(self.0.$method(other.0), self.1.$method(other.1))
                }
            }
        };
    }
    both!(Add, add);
    both!(Sub, sub);
    both!(Mul, mul);
    both!(Div, div);

    impl Real for Neon {
        #[inline(always)]
        fn splat(value: f64) -> Self {
            Self(Pair::splat(value), Pair::splat(value))
        }
        #[inline(always)]
        fn mul_add(self, factor: Self, term: Self) -> Self {
            Self(
                self.0.mul_add(factor.0, term.0),
                self.1.mul_add(factor.1, term.1),
            )
        }
    }

    impl Vector for Neon {
        #[inline(always)]
        fn load(from: &Lanes) -> Self {
            Self(Pair::load_from(from, 0), Pair::load_from(from, 2))
        }
        #[inline(always)]
        fn store(self, to: &mut Lanes) {
            self.0.store_from(to, 0);
            self.1.store_from(to, 2);
        }
        #[inline(always)]
        fn sqrt(self) -> Self {
            unsafe { Self(Pair(vsqrtq_f64(self.0.0)), Pair(vsqrtq_f64(self.1.0))) }
        }
        fn kernel(l: [usize; 4]) -> Option<Kernel> {
            hgp::neon(l)
        }
    }
}
