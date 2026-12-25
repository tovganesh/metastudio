//! Generator of two-electron integral kernels.
//!
//! A kernel does the vertical recurrence of Obara and Saika, as arranged by Head-Gordon and Pople,
//! J. Chem. Phys. 89, 5777 (1988), doi:10.1063/1.455553: from the Boys function to the integrals
//! (e0|f0), with e from la to la + lb and f from lc to lc + ld, for one primitive quartet. The
//! engine sums these over primitives and then moves powers to B and D.

mod plan;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use plan::{Node, Side, cartesian, plan};

/// Highest angular momentum on each of the four centers. The derivatives of integrals over s, p
/// and d shells need one f.
const HIGHEST: [usize; 4] = [3, 2, 2, 2];

/// Source text of all kernels, and of the functions that look them up.
pub fn kernels() -> String {
    let mut text = String::new();
    let mut classes = Vec::new();
    for la in 0..=HIGHEST[0] {
        for lb in 0..=la.min(HIGHEST[1]) {
            for lc in 0..=la.min(HIGHEST[2]) {
                for ld in 0..=lc.min(HIGHEST[3]) {
                    if (la, lb) >= (lc, ld) {
                        kernel(&mut text, [la, lb, lc, ld]);
                        classes.push([la, lb, lc, ld]);
                    }
                }
            }
        }
    }
    let highest: usize = HIGHEST.iter().sum();
    writeln!(text, "pub(crate) const MAX_TOTAL: usize = {highest};").unwrap();
    lookup(&mut text, &classes);
    text
}

fn name([a, b, c, d]: [usize; 4]) -> String {
    format!("kernel_{a}{b}{c}{d}")
}

/// Name of a kernel's function for each instruction set, its register, and its attributes.
const LEVELS: [(&str, &str, &str); 3] = [
    ("portable", "f64", ""),
    (
        "avx2",
        "Avx2",
        "#[cfg(target_arch = \"x86_64\")] #[target_feature(enable = \"avx2,fma\")]",
    ),
    (
        "neon",
        "Pair",
        "#[cfg(target_arch = \"aarch64\")] #[target_feature(enable = \"neon\")]",
    ),
];

/// For each instruction set, a function from a class to its kernel.
fn lookup(text: &mut String, classes: &[[usize; 4]]) {
    for (level, _, attributes) in LEVELS {
        // Only the kernels themselves need the instructions.
        let condition = attributes.split_inclusive(']').next().unwrap_or("");
        writeln!(
            text,
            "{condition} pub(crate) fn {level}(l: [usize; 4]) -> Option<Kernel> {{ match l {{"
        )
        .unwrap();
        for &class in classes {
            writeln!(text, "{class:?} => Some({}::{level}),", name(class)).unwrap();
        }
        writeln!(text, "_ => None }} }}").unwrap();
    }
}

/// One module with the kernel of a class.
fn kernel(text: &mut String, class: [usize; 4]) {
    let [la, lb, lc, ld] = class;
    let kets: Vec<_> = (lc..=lc + ld).flat_map(cartesian).collect();
    let targets: Vec<Node> = (la..=la + lb)
        .flat_map(cartesian)
        .flat_map(|e| kets.iter().map(move |&f| Node { e, f, m: 0 }))
        .collect();
    let mut writer = Writer {
        steps: plan(&targets),
        names: HashMap::new(),
        body: String::new(),
    };
    for (i, &target) in targets.iter().enumerate() {
        let value = writer.value(target);
        writeln!(
            writer.body,
            "({value} + R::load_from(&out[{i}], lane)).store_from(&mut out[{i}], lane);"
        )
        .unwrap();
    }

    let size = targets.len();
    let total: usize = class.iter().sum();
    let body = writer.body;
    write!(
        text,
        "mod {} {{
use super::*;
#[inline(always)]
fn lanes<R: Register>(x: &Primitive<Lanes>, g: &[Lanes], out: &mut [Lanes; {size}], lane: usize) {{
let [pax, pay, paz] = xyz!(k => R::load_from(&x.pa[k], lane));
let [qcx, qcy, qcz] = xyz!(k => R::load_from(&x.qc[k], lane));
let [wpx, wpy, wpz] = xyz!(k => R::load_from(&x.wp[k], lane));
let [wqx, wqy, wqz] = xyz!(k => R::load_from(&x.wq[k], lane));
let half_p = R::load_from(&x.half_p, lane);
let half_q = R::load_from(&x.half_q, lane);
let half_pq = R::load_from(&x.half_pq, lane);
let rho_p = R::load_from(&x.rho_p, lane);
let rho_q = R::load_from(&x.rho_q, lane);
let mut start = [R::splat(0.0); {total} + 1];
for m in 0..={total} {{ start[m] = R::load_from(&g[m], lane); }}
let g = start;
{body}}}
#[inline(always)]
fn kernel<R: Register>(x: &Primitive<Lanes>, g: &[Lanes], out: &mut [Lanes]) {{
let out = out.first_chunk_mut().expect(\"room for the integrals\");
for lane in (0..LANES).step_by(R::WIDTH) {{
lanes::<R>(x, g, out, lane);
}}
}}
",
        name(class)
    )
    .unwrap();
    for (level, register, attributes) in LEVELS {
        writeln!(
            text,
            "{attributes} pub(super) unsafe fn {level}(x: &Primitive<Lanes>, g: &[Lanes], out: &mut [Lanes]) {{
kernel::<{register}>(x, g, out)
}}"
        )
        .unwrap();
    }
    writeln!(text, "}}").unwrap();
}

/// Writes each intermediate once, just before it is first needed.
struct Writer {
    steps: BTreeMap<Node, (Side, usize)>,
    /// Variables, by the expression they stand for.
    names: HashMap<String, String>,
    body: String,
}

impl Writer {
    /// A variable that holds `expression`.
    fn variable(&mut self, expression: String) -> String {
        if let Some(name) = self.names.get(&expression) {
            return name.clone();
        }
        let name = format!("v{}", self.names.len());
        writeln!(self.body, "let {name} = {expression};").unwrap();
        self.names.insert(expression, name.clone());
        name
    }

    /// A variable that holds an integral.
    fn value(&mut self, node: Node) -> String {
        if node.is_base() {
            return format!("g[{}]", node.m);
        }
        let key = format!("{node:?}");
        if let Some(name) = self.names.get(&key) {
            return name.clone();
        }
        let (side, axis) = self.steps[&node];
        let (near, weight, half, rho) = match side {
            Side::Bra => ("pa", "wp", "half_p", "rho_p"),
            Side::Ket => ("qc", "wq", "half_q", "rho_q"),
        };
        let k = ["x", "y", "z"][axis];

        // (e+1|f)ᵐ = PA (e|f)ᵐ + WP (e|f)ᵐ⁺¹
        //          + e/2p ((e-1|f)ᵐ - q/(p+q) (e-1|f)ᵐ⁺¹) + f/2(p+q) (e|f-1)ᵐ⁺¹
        let lower = node.lower(side, axis);
        let (now, next) = (self.value(lower), self.value(lower.raised_order()));
        let mut sum = format!("{next}.mul_add({weight}{k}, {now} * {near}{k})");
        let power = lower.power(side, axis);
        if power > 0 {
            let lowest = lower.lower(side, axis);
            let (now, next) = (self.value(lowest), self.value(lowest.raised_order()));
            let term = self.variable(format!("({now} - {rho} * {next}) * {half}"));
            sum = add_multiple(&sum, power, &term);
        }
        let power = lower.power(side.other(), axis);
        if power > 0 {
            let coupled = self.value(lower.lower(side.other(), axis).raised_order());
            let term = self.variable(format!("{coupled} * half_pq"));
            sum = add_multiple(&sum, power, &term);
        }
        let name = self.variable(sum);
        self.names.insert(key, name.clone());
        name
    }
}

fn add_multiple(sum: &str, times: usize, term: &str) -> String {
    if times == 1 {
        format!("{sum} + {term}")
    } else {
        format!("{term}.mul_add(R::splat({times}.0), {sum})")
    }
}
