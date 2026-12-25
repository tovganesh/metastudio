//! Two-electron integrals over whole shell quartets, several quartets at a time.

use std::sync::LazyLock;

use meta_basis::{AngularKind, BasisSet, MAX_L, cart_scale, cart_to_sph, n_cart, n_sph};

use crate::boys::{MAX_ORDER, boys_lanes};
use crate::hgp::{Kernel, MAX_TOTAL};
use crate::pair::{PrimitivePair, ShellPairs};
use crate::rys::{self, MAX_ROOTS};
use crate::simd::{LANES, Lanes, Portable, SimdLevel, Vector, simd_level, xyz};

const L: usize = MAX_L as usize;

/// Computes two-electron integrals (ab|cd). It holds scratch space, so each thread needs its own.
pub struct EriEngine {
    level: SimdLevel,
    rys_only: bool,
    scratch: Scratch,
    /// The integrals of each quartet in a batch.
    values: [Vec<f64>; LANES],
}

/// Memory reused from batch to batch.
#[derive(Default)]
pub(crate) struct Scratch {
    /// Integrals, at first bra by ket.
    pub block: Vec<Lanes>,
    /// Where the next step of the transformation goes.
    spare: Vec<Lanes>,
    bra: Vec<PrimitiveLanes>,
    ket: Vec<PrimitiveLanes>,
    /// Rys quadrature: the integrals over x, y and z.
    pub lines: [Vec<Lanes>; 3],
}

/// Angular momenta of A, B, C and D.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Class {
    pub l: [usize; 4],
}

impl Class {
    pub fn total(&self) -> usize {
        self.l.iter().sum()
    }

    fn cartesian(&self, i: usize) -> usize {
        n_cart(self.l[i] as u8)
    }
}

/// One primitive pair from each lane's shell pair.
#[derive(Clone, Copy, Default)]
struct PrimitiveLanes {
    factor: Lanes,
    p: Lanes,
    center: [Lanes; 3],
    pa: [Lanes; 3],
    pb: [Lanes; 3],
}

/// What the recurrences need to know about two products of primitives, with exponents p and q and
/// centers P and Q. W is the center of all four.
pub(crate) struct Primitive<V> {
    pub pa: [V; 3],
    pub pb: [V; 3],
    pub qc: [V; 3],
    pub qd: [V; 3],
    pub wp: [V; 3],
    pub wq: [V; 3],
    /// 1/2p, 1/2q and 1/2(p+q)
    pub half_p: V,
    pub half_q: V,
    pub half_pq: V,
    /// q/(p+q) and p/(p+q)
    pub rho_p: V,
    pub rho_q: V,
}

impl<V: Vector> Primitive<V> {
    #[inline(always)]
    fn stored(&self) -> Primitive<Lanes> {
        #[inline(always)]
        fn store<V: Vector>(value: V) -> Lanes {
            let mut lanes = Lanes::default();
            value.store(&mut lanes);
            lanes
        }
        Primitive {
            pa: xyz!(k => store(self.pa[k])),
            pb: xyz!(k => store(self.pb[k])),
            qc: xyz!(k => store(self.qc[k])),
            qd: xyz!(k => store(self.qd[k])),
            wp: xyz!(k => store(self.wp[k])),
            wq: xyz!(k => store(self.wq[k])),
            half_p: store(self.half_p),
            half_q: store(self.half_q),
            half_pq: store(self.half_pq),
            rho_p: store(self.rho_p),
            rho_q: store(self.rho_q),
        }
    }
}

struct Job<'a> {
    bra_pairs: &'a ShellPairs,
    ket_pairs: &'a ShellPairs,
    form: Form,
    bra: [u32; LANES],
    ket: [u32; LANES],
    class: Class,
    rys_only: bool,
}

/// Which functions integrals are over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// Cartesian ones without the factors that normalize them.
    Plain,
    /// Those of the basis set.
    Normalized(AngularKind),
}

impl EriEngine {
    pub fn new(_basis: &BasisSet) -> Self {
        Self {
            level: simd_level(),
            rys_only: false,
            scratch: Scratch::default(),
            values: Default::default(),
        }
    }

    /// Uses another instruction set than the best one.
    ///
    /// # Panics
    /// If this computer does not have it.
    pub fn with_simd_level(mut self, level: SimdLevel) -> Self {
        assert!(level.is_available(), "this computer cannot run {level:?}");
        self.level = level;
        self
    }

    /// Uses Rys quadrature for every class, to check the other method.
    #[cfg(feature = "oracle")]
    pub fn rys_only(mut self) -> Self {
        self.rys_only = true;
        self
    }

    /// Computes the integrals (ab|cd) of each quartet, given as two places in `pairs`. All
    /// quartets must have the same angular momenta. It is fastest when neighbours have the same
    /// number of primitives, as they do in the order of `pairs`.
    ///
    /// `sink` gets each quartet's place in `quartets` and its integrals, d changing fastest.
    ///
    /// # Panics
    /// If the quartets are of more than one class.
    pub fn batch(
        &mut self,
        pairs: &ShellPairs,
        quartets: &[(u32, u32)],
        sink: &mut dyn FnMut(usize, &[f64]),
    ) {
        self.batch_between(pairs, pairs, quartets, sink);
    }

    /// Like [`batch`](Self::batch), with ab and cd from different lists.
    ///
    /// # Panics
    /// If the quartets are of more than one class, or only one list is of Cartesian functions.
    pub fn batch_between(
        &mut self,
        ab_pairs: &ShellPairs,
        cd_pairs: &ShellPairs,
        quartets: &[(u32, u32)],
        sink: &mut dyn FnMut(usize, &[f64]),
    ) {
        assert_eq!(
            ab_pairs.kind(),
            cd_pairs.kind(),
            "both lists must be Cartesian, or both spherical"
        );
        let form = Form::Normalized(ab_pairs.kind());
        self.batch_in_form(ab_pairs, cd_pairs, form, quartets, sink);
    }

    pub(crate) fn batch_in_form(
        &mut self,
        ab_pairs: &ShellPairs,
        cd_pairs: &ShellPairs,
        form: Form,
        quartets: &[(u32, u32)],
        sink: &mut dyn FnMut(usize, &[f64]),
    ) {
        let Some(&(ab, cd)) = quartets.first() else {
            return;
        };
        let (bra, ket) = (ab_pairs.get(ab).l, cd_pairs.get(cd).l);
        assert!(
            quartets
                .iter()
                .all(|&(ab, cd)| (ab_pairs.get(ab).l, cd_pairs.get(cd).l) == (bra, ket)),
            "the quartets of a batch must be of one class"
        );
        // (ab|cd) = (cd|ab), so the higher class can always come first.
        let swap = bra < ket;
        let (first, second) = if swap { (ket, bra) } else { (bra, ket) };
        let (bra_pairs, ket_pairs) = if swap {
            (cd_pairs, ab_pairs)
        } else {
            (ab_pairs, cd_pairs)
        };
        let class = Class {
            l: [first.0, first.1, second.0, second.1].map(usize::from),
        };
        let size = |l: (u8, u8)| n_functions(l.0, form) * n_functions(l.1, form);
        let (first_size, second_size) = (size(first), size(second));
        for values in &mut self.values {
            values.resize(first_size * second_size, 0.0);
        }

        for (n, chunk) in quartets.chunks(LANES).enumerate() {
            // A last batch that is not full repeats its last quartet.
            let lanes: [(u32, u32); LANES] =
                std::array::from_fn(|lane| chunk[lane.min(chunk.len() - 1)]);
            let (ab, cd) = (lanes.map(|q| q.0), lanes.map(|q| q.1));
            let (bra, ket) = if swap { (cd, ab) } else { (ab, cd) };
            let job = Job {
                bra_pairs,
                ket_pairs,
                form,
                bra,
                ket,
                class,
                rys_only: self.rys_only,
            };
            self.run(&job);
            // They come out with the ket first, and with the four quartets side by side.
            let [first, second, third, fourth] = &mut self.values;
            for (j, row) in self.scratch.block.chunks(first_size).enumerate() {
                for (i, lanes) in row.iter().enumerate() {
                    let place = if swap {
                        j * first_size + i
                    } else {
                        i * second_size + j
                    };
                    first[place] = lanes.0[0];
                    second[place] = lanes.0[1];
                    third[place] = lanes.0[2];
                    fourth[place] = lanes.0[3];
                }
            }
            for (lane, values) in self.values[..chunk.len()].iter().enumerate() {
                sink(n * LANES + lane, values);
            }
        }
    }

    /// Computes four quartets. The result is in `scratch.block`, ket by bra.
    fn run(&mut self, job: &Job) {
        let scratch = &mut self.scratch;
        gather(job.bra_pairs, &job.bra, &mut scratch.bra);
        gather(job.ket_pairs, &job.ket, &mut scratch.ket);
        match self.level {
            SimdLevel::Portable => portable::compute(job, scratch),
            // SAFETY: both ways to set the level check that the computer has it.
            #[cfg(target_arch = "x86_64")]
            SimdLevel::Avx2 => unsafe { avx2::compute(job, scratch) },
            #[cfg(target_arch = "aarch64")]
            SimdLevel::Neon => unsafe { neon::compute(job, scratch) },
            #[allow(unreachable_patterns)]
            level => unreachable!("{level:?} is not available here"),
        }
    }
}

/// Compiles both methods for one instruction set, as separate functions: Rys quadrature needs
/// much more stack, which would slow down the light classes.
macro_rules! instruction_set {
    ($name:ident, $vector:ty, $(#[$attribute:meta])* $($safety:ident)?) => {
        mod $name {
            use super::*;

            $(#[$attribute])*
            pub(super) $($safety)? fn compute(job: &Job, scratch: &mut Scratch) {
                match <$vector>::kernel(job.class.l) {
                    Some(kernel) if !job.rys_only => hgp::<$vector>(job, kernel, scratch),
                    _ => quadrature(job, scratch),
                }
            }

            #[inline(never)]
            $(#[$attribute])*
            fn quadrature(job: &Job, scratch: &mut Scratch) {
                super::rys::<$vector>(job, scratch);
            }
        }
    };
}
instruction_set!(portable, Portable,);
#[cfg(target_arch = "x86_64")]
instruction_set!(avx2, crate::simd::x86::Avx2, #[target_feature(enable = "avx2,fma")] unsafe);
#[cfg(target_arch = "aarch64")]
instruction_set!(neon, crate::simd::arm::Neon, #[target_feature(enable = "neon")] unsafe);

/// Generated kernels: (e0|f0) summed over primitives, then powers moved to B and D.
#[inline(always)]
fn hgp<V: Vector>(job: &Job, kernel: Kernel, scratch: &mut Scratch) {
    let Scratch {
        block,
        spare,
        bra,
        ket,
        ..
    } = scratch;
    let [la, lb, lc, ld] = job.class.l;
    let total = job.class.total();
    let size = |low, high| (low..=high).map(|l| n_cart(l as u8)).sum::<usize>();
    let ket_size = size(lc, lc + ld);
    clear(block, size(la, la + lb) * ket_size);
    for bra in bra.iter() {
        for ket in ket.iter() {
            let (primitive, t, prefactor) = combine::<V>(bra, ket);
            let mut argument = Lanes::default();
            t.store(&mut argument);
            let mut f = [[0.0; LANES]; MAX_TOTAL + 1];
            boys_lanes(total, &argument.0, &mut f);
            let mut start = [Lanes::default(); MAX_TOTAL + 1];
            for m in 0..=total {
                (V::load(&Lanes(f[m])) * prefactor).store(&mut start[m]);
            }
            // SAFETY: this code runs for `V`, so the computer has its instruction set.
            unsafe { kernel(&primitive.stored(), &start, block) };
        }
    }

    let ab = separation::<V>(job.bra_pairs, &job.bra);
    let cd = separation::<V>(job.ket_pairs, &job.ket);
    transfer::<V>(la, lb, ket_size, &ab, block, spare);
    let bra_size = in_kind::<V>(la, lb, job.form, ket_size, block, spare);
    transpose::<V>(bra_size, ket_size, block, spare);
    transfer::<V>(lc, ld, bra_size, &cd, block, spare);
    in_kind::<V>(lc, ld, job.form, bra_size, block, spare);
}

#[inline(always)]
fn rys<V: Vector>(job: &Job, scratch: &mut Scratch) {
    let class = &job.class;
    let [na, nb, nc, nd] = [0, 1, 2, 3].map(|i| class.cartesian(i));
    prepare_rys(class, scratch);
    clear(&mut scratch.block, na * nb * nc * nd);
    let (bra, ket) = (
        std::mem::take(&mut scratch.bra),
        std::mem::take(&mut scratch.ket),
    );
    for bra in &bra {
        for ket in &ket {
            let (primitive, t, prefactor) = combine::<V>(bra, ket);
            rys::add_primitive(class, &primitive, t, prefactor, scratch);
        }
    }
    (scratch.bra, scratch.ket) = (bra, ket);

    let Scratch { block, spare, .. } = scratch;
    let [la, lb, lc, ld] = class.l;
    let bra_size = in_kind::<V>(la, lb, job.form, nc * nd, block, spare);
    transpose::<V>(bra_size, nc * nd, block, spare);
    in_kind::<V>(lc, ld, job.form, bra_size, block, spare);
}

/// Lines up the primitives of four pairs. Shorter lists are filled up with zeros.
fn gather(pairs: &ShellPairs, lanes: &[u32; LANES], into: &mut Vec<PrimitiveLanes>) {
    let lists = lanes.map(|i| pairs.primitives(pairs.get(i)));
    let longest = lists.iter().map(|list| list.len()).max().unwrap_or(0);
    into.clear();
    into.resize(longest, PrimitiveLanes::default());
    for (lane, list) in lists.iter().enumerate() {
        for (n, slot) in into.iter_mut().enumerate() {
            let padding = PrimitivePair {
                factor: 0.0,
                ..list[0]
            };
            let primitive = list.get(n).unwrap_or(&padding);
            slot.factor.0[lane] = primitive.factor;
            slot.p.0[lane] = primitive.p;
            for k in 0..3 {
                slot.center[k].0[lane] = primitive.center[k];
                slot.pa[k].0[lane] = primitive.pa[k];
                slot.pb[k].0[lane] = primitive.pb[k];
            }
        }
    }
}

#[inline(always)]
fn separation<V: Vector>(pairs: &ShellPairs, lanes: &[u32; LANES]) -> [V; 3] {
    let distances = lanes.map(|i| pairs.get(i).ab);
    let by_axis = [0, 1, 2].map(|k| Lanes(distances.map(|ab| ab[k])));
    xyz!(k => V::load(&by_axis[k]))
}

/// Turns rows (e0| with e from la to la + lb into (ab|, by (a,b+1| = (a+1,b| + (A-B) (a,b|.
#[inline(always)]
fn transfer<V: Vector>(
    la: usize,
    lb: usize,
    width: usize,
    ab: &[V; 3],
    block: &mut Vec<Lanes>,
    spare: &mut Vec<Lanes>,
) {
    for rows in &TRANSFERS[la * (L + 1) + lb] {
        spare.resize(rows.len() * width, Lanes::default());
        for (row, output) in rows.iter().zip(spare.chunks_mut(width)) {
            let raised = &block[row.raised * width..(row.raised + 1) * width];
            let same = &block[row.same * width..(row.same + 1) * width];
            for ((slot, raised), same) in output.iter_mut().zip(raised).zip(same) {
                V::load(same)
                    .mul_add(ab[row.axis], V::load(raised))
                    .store(slot);
            }
        }
        std::mem::swap(block, spare);
    }
}

/// Rows from which [`transfer`] makes one row.
struct TransferRow {
    raised: usize,
    same: usize,
    axis: usize,
}

/// For each la and lb, the rows after each power that moves to B.
static TRANSFERS: LazyLock<Vec<Vec<Vec<TransferRow>>>> = LazyLock::new(|| {
    let place = |list: &[[usize; 3]], powers: [usize; 3]| {
        list.iter()
            .position(|&p| p == powers)
            .expect("every power is in the list")
    };
    let step = |la: usize, lb: usize, moved: usize| {
        // Before the step b has `moved - 1` powers, and e runs up to la + lb - moved + 1.
        let (before, after) = (cartesian_powers(moved - 1), cartesian_powers(moved));
        let mut rows = Vec::new();
        let mut start = 0;
        for e in la..=la + lb - moved {
            let (here, above) = (cartesian_powers(e), cartesian_powers(e + 1));
            let next = start + here.len() * before.len();
            for (i, &power) in here.iter().enumerate() {
                for &b in &after {
                    let axis = (0..3).find(|&k| b[k] > 0).expect("b has a power");
                    let (mut raised, mut lower) = (power, b);
                    raised[axis] += 1;
                    lower[axis] -= 1;
                    let lower = place(&before, lower);
                    rows.push(TransferRow {
                        raised: next + place(&above, raised) * before.len() + lower,
                        same: start + i * before.len() + lower,
                        axis,
                    });
                }
            }
            start = next;
        }
        rows
    };
    (0..(L + 1) * (L + 1))
        .map(|n| (n / (L + 1), n % (L + 1)))
        .map(|(la, lb)| (1..=lb).map(|moved| step(la, lb, moved)).collect())
        .collect()
});

/// The recurrence factors of a primitive quartet, its argument for the Boys function, and the
/// factor in front of the integrals.
#[inline(always)]
fn combine<V: Vector>(bra: &PrimitiveLanes, ket: &PrimitiveLanes) -> (Primitive<V>, V, V) {
    let (p, q) = (V::load(&bra.p), V::load(&ket.p));
    let (one, half, zero) = (V::splat(1.0), V::splat(0.5), V::splat(0.0));
    let inverse = one / (p + q);
    let (rho_p, rho_q) = (q * inverse, p * inverse);
    let pq = xyz!(k => V::load(&bra.center[k]) - V::load(&ket.center[k]));
    let distance_squared = pq[0].mul_add(pq[0], pq[1].mul_add(pq[1], pq[2] * pq[2]));
    let t = p * rho_p * distance_squared;
    let prefactor = V::load(&bra.factor) * V::load(&ket.factor) * inverse.sqrt();
    let primitive = Primitive {
        pa: xyz!(k => V::load(&bra.pa[k])),
        pb: xyz!(k => V::load(&bra.pb[k])),
        qc: xyz!(k => V::load(&ket.pa[k])),
        qd: xyz!(k => V::load(&ket.pb[k])),
        wp: xyz!(k => zero - rho_p * pq[k]),
        wq: xyz!(k => rho_q * pq[k]),
        half_p: half / p,
        half_q: half / q,
        half_pq: half * inverse,
        rho_p,
        rho_q,
    };
    (primitive, t, prefactor)
}

fn prepare_rys(class: &Class, scratch: &mut Scratch) {
    let size: usize = class.l.iter().map(|l| l + 1).product();
    for line in &mut scratch.lines {
        line.resize(size * MAX_ROOTS, Lanes::default());
    }
}

fn clear(block: &mut Vec<Lanes>, size: usize) {
    block.clear();
    block.resize(size, Lanes::default());
}

fn n_functions(l: u8, form: Form) -> usize {
    match form {
        Form::Plain | Form::Normalized(AngularKind::Cartesian) => n_cart(l),
        Form::Normalized(AngularKind::Spherical) => n_sph(l),
    }
}

/// Turns the rows of `block`, one for each pair of Cartesian functions of `l1` and `l2`, into
/// functions of the form asked for. Returns the new number of rows.
#[inline(always)]
fn in_kind<V: Vector>(
    l1: usize,
    l2: usize,
    form: Form,
    width: usize,
    block: &mut Vec<Lanes>,
    spare: &mut Vec<Lanes>,
) -> usize {
    let n1 = n_cart(l1 as u8);
    let m2 = n_functions(l2 as u8, form);
    let Form::Normalized(kind) = form else {
        return n1 * m2;
    };
    if l2 > 1 {
        transform::<V>(l2, kind, n1, width, block, spare);
    }
    if l1 > 1 {
        transform::<V>(l1, kind, 1, m2 * width, block, spare);
    }
    n_functions(l1 as u8, form) * m2
}

/// Transforms the middle index of `block`, which has `before` values ahead of it and `after`
/// behind.
#[inline(always)]
fn transform<V: Vector>(
    l: usize,
    kind: AngularKind,
    before: usize,
    after: usize,
    block: &mut Vec<Lanes>,
    spare: &mut Vec<Lanes>,
) {
    let functions = &TRANSFORMS[l][usize::from(kind == AngularKind::Spherical)];
    let size = n_cart(l as u8);
    spare.resize(before * functions.len() * after, Lanes::default());
    let outputs = spare.chunks_mut(functions.len() * after);
    for (input, output) in block.chunks(size * after).zip(outputs) {
        for (function, output) in functions.iter().zip(output.chunks_mut(after)) {
            for (n, &(from, weight)) in function.iter().enumerate() {
                let weight = V::splat(weight);
                let input = &input[from * after..(from + 1) * after];
                for (slot, value) in output.iter_mut().zip(input) {
                    let value = V::load(value);
                    let sum = if n == 0 {
                        value * weight
                    } else {
                        value.mul_add(weight, V::load(slot))
                    };
                    sum.store(slot);
                }
            }
        }
    }
    std::mem::swap(block, spare);
}

/// Cartesian functions and their weights.
type Sum = Vec<(usize, f64)>;

/// For each l and kind, every function as a sum of plain Cartesian ones.
static TRANSFORMS: LazyLock<[[Vec<Sum>; 2]; L + 1]> = LazyLock::new(|| {
    std::array::from_fn(|l| {
        let l = l as u8;
        let scale = cart_scale(l);
        let cartesian = scale.iter().enumerate().map(|(i, &s)| vec![(i, s)]);
        let spherical = cart_to_sph(l).chunks(n_cart(l)).map(|row| {
            let terms = row.iter().zip(scale).map(|(weight, scale)| weight * scale);
            terms.enumerate().filter(|&(_, w)| w != 0.0).collect()
        });
        [cartesian.collect(), spherical.collect()]
    })
});

#[inline(always)]
fn transpose<V: Vector>(
    rows: usize,
    columns: usize,
    block: &mut Vec<Lanes>,
    spare: &mut Vec<Lanes>,
) {
    if rows > 1 && columns > 1 {
        spare.resize(rows * columns, Lanes::default());
        for (j, output) in spare.chunks_mut(rows).enumerate() {
            for (slot, value) in output.iter_mut().zip(block[j..].iter().step_by(columns)) {
                V::load(value).store(slot);
            }
        }
        std::mem::swap(block, spare);
    }
}

/// Powers of x, y and z of a shell's Cartesian functions, in the order xx, xy, xz, yy, yz, zz.
pub(crate) fn cartesian_powers(l: usize) -> Vec<[usize; 3]> {
    (0..=l)
        .rev()
        .flat_map(|x| (0..=l - x).rev().map(move |y| [x, y, l - x - y]))
        .collect()
}

const _: () = assert!(4 * L <= MAX_ORDER && 2 * L < MAX_ROOTS);
