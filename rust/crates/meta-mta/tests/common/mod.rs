//! Molecules and energy models for tests.
#![allow(dead_code)]

use std::path::PathBuf;

use meta_mol::{
    BOHR_IN_ANGSTROM, EnergyModel, Evaluation, ModelError, Molecule, Need, read_file, read_xyz,
};
use meta_mta::{
    AtomSet, FragmentLimits, FragmentSet, MakeModel, MtaModel, MtaOptions, SphereFragmenter, Units,
};
use meta_scf::{QmEngine, ScfOptions, Theory};

pub fn benchmark(name: &str) -> Molecule {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../metastudio/benchmarks/molecules")
        .join(format!("{name}.sdf"));
    read_file(&path, None, 1).unwrap()
}

type Point = [f64; 3];

fn minus(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] - b[k])
}

fn cross(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3])
}

fn unit(a: Point) -> Point {
    let length = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    a.map(|x| x / length)
}

/// The point at this distance from `c`, angle to `b` and dihedral angle to `a`, in degrees.
fn place(a: Point, b: Point, c: Point, distance: f64, angle: f64, dihedral: f64) -> Point {
    let (angle, dihedral) = (angle.to_radians(), dihedral.to_radians());
    let axis = unit(minus(c, b));
    let normal = unit(cross(minus(b, a), axis));
    let side = cross(normal, axis);
    std::array::from_fn(|k| {
        c[k] - distance * angle.cos() * axis[k]
            + distance * angle.sin() * (dihedral.cos() * side[k] + dihedral.sin() * normal[k])
    })
}

/// Reads atoms in ångström, and finds their bonds and charges.
fn molecule(atoms: &[(&str, Point)], charge: i32, multiplicity: u32) -> Molecule {
    let mut text = format!("{}\n\n", atoms.len());
    for (symbol, [x, y, z]) in atoms {
        text += &format!("{symbol} {x:.9} {y:.9} {z:.9}\n");
    }
    let m = read_xyz(&text, charge, multiplicity).unwrap();
    m.with_connectivity().unwrap()
}

/// A straight alkane: first the carbon atoms, then two hydrogens for each, then one at each end.
/// Without `last_hydrogen` it is a radical with its unpaired electron on the last carbon atom.
pub fn alkane(carbons: usize, last_hydrogen: bool) -> Molecule {
    let half = 56_f64.to_radians();
    let up = |k: usize| if k % 2 == 1 { 1.0 } else { -1.0 };
    let carbon = |k: usize| {
        let x = 1.53 * half.sin() * k as f64;
        [x, 0.0, 0.5 * 1.53 * half.cos() * up(k)]
    };
    let mut atoms: Vec<(&str, Point)> = (0..carbons).map(|k| ("C", carbon(k))).collect();
    for k in 0..carbons {
        let [x, _, z] = carbon(k);
        atoms.extend([0.89, -0.89].map(|y| ("H", [x, y, z + 0.63 * up(k)])));
    }
    for (k, side) in [(0, -1.0), (carbons - 1, 1.0)] {
        let [x, _, z] = carbon(k);
        let end = [
            x + side * 1.09 * half.sin(),
            0.0,
            z - 1.09 * half.cos() * up(k),
        ];
        atoms.push(("H", end));
    }
    if !last_hydrogen {
        atoms.pop();
    }
    molecule(&atoms, 0, if last_hydrogen { 1 } else { 2 })
}

/// Acetyl-(glycine)n-NH-methyl from standard bond lengths and angles. Without glycine it is
/// N-methylacetamide.
pub fn capped_glycines(n: usize, phi: f64, psi: f64) -> Molecule {
    glycines(n, phi, psi, true)
}

/// H3N⁺-(glycine)n-COO⁻
pub fn zwitterion(n: usize, phi: f64, psi: f64) -> Molecule {
    glycines(n, phi, psi, false)
}

fn glycines(n: usize, phi: f64, psi: f64, capped: bool) -> Molecule {
    let above = [0.0, 1.0, 0.0];
    let (mut alpha, mut carbonyl) = ([0.0; 3], [1.52, 0.0, 0.0]);
    let mut nitrogen = place(above, alpha, carbonyl, 1.335, 116.0, 180.0);
    let mut atoms: Vec<(&str, Point)> = Vec::new();
    if capped {
        atoms.push(("C", alpha));
        atoms.push(("C", carbonyl));
        atoms.push(("O", place(above, alpha, carbonyl, 1.23, 121.0, 0.0)));
        for turn in [60.0, 180.0, 300.0] {
            atoms.push(("H", place(nitrogen, carbonyl, alpha, 1.09, 109.5, turn)));
        }
    }
    for k in 0..n {
        let (first, last) = (!capped && k == 0, !capped && k + 1 == n);
        let a = place(alpha, carbonyl, nitrogen, 1.46, 122.0, 180.0);
        let c = place(carbonyl, nitrogen, a, 1.525, 111.0, phi);
        atoms.push(("N", nitrogen));
        if first {
            for turn in [60.0, 180.0, 300.0] {
                atoms.push(("H", place(c, a, nitrogen, 1.02, 109.5, turn)));
            }
        } else {
            atoms.push(("H", place(alpha, carbonyl, nitrogen, 1.01, 119.0, 0.0)));
        }
        atoms.push(("C", a));
        for turn in [120.0, -120.0] {
            atoms.push(("H", place(carbonyl, nitrogen, a, 1.09, 109.5, phi + turn)));
        }
        atoms.push(("C", c));
        let next = place(nitrogen, a, c, 1.335, 116.5, psi);
        if last {
            for turn in [psi + 180.0, psi] {
                atoms.push(("O", place(nitrogen, a, c, 1.25, 117.0, turn)));
            }
        } else {
            atoms.push(("O", place(nitrogen, a, c, 1.23, 120.5, psi + 180.0)));
        }
        (alpha, carbonyl, nitrogen) = (a, c, next);
    }
    if capped {
        let methyl = place(alpha, carbonyl, nitrogen, 1.45, 122.0, 180.0);
        atoms.push(("N", nitrogen));
        atoms.push(("H", place(alpha, carbonyl, nitrogen, 1.01, 119.0, 0.0)));
        atoms.push(("C", methyl));
        for turn in [60.0, 180.0, 300.0] {
            atoms.push(("H", place(carbonyl, nitrogen, methyl, 1.09, 109.5, turn)));
        }
    }
    molecule(&atoms, 0, 1)
}

/// Fragments made of the units of these atoms.
pub fn by_hand(m: &Molecule, mains: &[&[usize]]) -> FragmentSet {
    let units = Units::new(m);
    let whole = |atoms: &&[usize]| units.whole(&atoms.iter().copied().collect::<AtomSet>());
    FragmentSet::new(m, &units, mains.iter().map(whole).collect(), None).unwrap()
}

/// Hartree-Fock/STO-3G, converged tightly enough for numerical derivatives.
pub fn tight_engine() -> QmEngine {
    QmEngine {
        options: ScfOptions {
            energy_tol: 1e-10,
            gradient_tol: 1e-7,
            ..ScfOptions::default()
        },
        ..QmEngine::new(Theory::HartreeFock, "STO-3G")
    }
}

pub fn hartree_fock() -> MakeModel {
    Box::new(|_| Box::new(QmEngine::new(Theory::HartreeFock, "STO-3G").reusing_density()))
}

pub fn tight_hartree_fock() -> MakeModel {
    Box::new(|_| Box::new(tight_engine().reusing_density()))
}

/// Chooses fragments for an R-goodness in ångström.
pub fn automatic(goodness: f64, options: MtaOptions, make: MakeModel) -> MtaModel {
    let limits = FragmentLimits {
        goodness: goodness / BOHR_IN_ANGSTROM,
        most_atoms: None,
    };
    MtaModel::new(Box::new(SphereFragmenter), limits, options, make)
}

/// Each pair of atoms has the energy s (c - r)³ up to the distance c, in bohr, where s depends on
/// the elements.
#[derive(Clone, Debug)]
pub struct Pairs {
    pub reach: f64,
    /// If given, only atoms at these positions count.
    pub only: Option<Vec<[f64; 3]>>,
}

impl EnergyModel for Pairs {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        let atoms = m.atoms();
        let counts = |p: &[f64; 3]| self.only.as_ref().is_none_or(|only| only.contains(p));
        let mut energy = 0.0;
        let mut gradient = vec![[0.0; 3]; atoms.len()];
        for j in 0..atoms.len() {
            for i in 0..j {
                let (a, b) = (&atoms[i], &atoms[j]);
                let apart = minus(a.position, b.position);
                let r = apart.iter().map(|x| x * x).sum::<f64>().sqrt();
                if r >= self.reach || !counts(&a.position) || !counts(&b.position) {
                    continue;
                }
                let s = 1e-3 * f64::from(a.element.z()) * (1.0 + f64::from(b.element.z()));
                let s = s + 1e-3 * f64::from(b.element.z());
                energy += s * (self.reach - r).powi(3);
                for k in 0..3 {
                    let slope = -3.0 * s * (self.reach - r).powi(2) * apart[k] / r;
                    gradient[i][k] += slope;
                    gradient[j][k] -= slope;
                }
            }
        }
        Ok(Evaluation {
            energy,
            gradient: (need == Need::Gradient).then_some(gradient),
            warnings: Vec::new(),
            surface: 0,
        })
    }
}

pub fn pairs(reach: f64) -> MakeModel {
    Box::new(move |_| Box::new(Pairs { reach, only: None }))
}

pub fn positions(m: &Molecule) -> Vec<[f64; 3]> {
    m.atoms().iter().map(|a| a.position).collect()
}

/// The largest difference between a gradient and central differences of the energy, for every
/// coordinate.
pub fn error_of_every_component(m: &Molecule, model: &dyn EnergyModel, step: f64) -> f64 {
    let gradient = model.evaluate(m, Need::Gradient).unwrap().gradient.unwrap();
    let start = positions(m);
    let mut largest = 0.0_f64;
    for atom in 0..start.len() {
        for k in 0..3 {
            let energy = |by: f64| {
                let mut moved = start.clone();
                moved[atom][k] += by;
                let moved = m.with_positions(&moved).unwrap();
                model.evaluate(&moved, Need::Energy).unwrap().energy
            };
            let numeric = (energy(step) - energy(-step)) / (2.0 * step);
            largest = largest.max((gradient[atom][k] - numeric).abs());
        }
    }
    largest
}

/// The same along a few directions in which all atoms move at once.
pub fn error_along_directions(m: &Molecule, model: &dyn EnergyModel, step: f64) -> f64 {
    let gradient = model.evaluate(m, Need::Gradient).unwrap().gradient.unwrap();
    let start = positions(m);
    let mut largest = 0.0_f64;
    for direction in 1..=4 {
        let part = |i: usize| (1.7 * (i * direction) as f64 + direction as f64).sin();
        let energy = |by: f64| {
            let mut moved = start.clone();
            for (i, x) in moved.as_flattened_mut().iter_mut().enumerate() {
                *x += by * part(i);
            }
            let moved = m.with_positions(&moved).unwrap();
            model.evaluate(&moved, Need::Energy).unwrap().energy
        };
        let numeric = (energy(step) - energy(-step)) / (2.0 * step);
        let flat = gradient.as_flattened().iter().enumerate();
        let expected: f64 = flat.map(|(i, g)| g * part(i)).sum();
        largest = largest.max((expected - numeric).abs());
    }
    largest
}
