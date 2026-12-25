//! Internal coordinates of a whole molecule.

use std::collections::BTreeSet;
use std::f64::consts::PI;

use faer::Mat;
use meta_mol::Molecule;

use crate::primitive::{Primitive, angle};
use crate::vector::{Vector, add, center, cross, dot, norm, sub, unit};

/// Atoms are bonded if closer than this times the sum of their covalent radii.
const BONDED: f64 = 1.3;
/// Angles above this get two linear bends, and no torsion passes through them.
const LINEAR: f64 = 165.0 * PI / 180.0;
/// Singular values of B below this share of the largest count as zero.
const SINGULAR: f64 = 1e-4;
/// The same for the rigid motions, of which a straight molecule has one less.
const RIGID: f64 = 1e-3;
/// Sine of the smallest angle between the neighbours of an atom that span a plane.
const FLAT: f64 = 0.1;
/// A conversion to positions stops when they change by less than this, in bohr, ...
const ARRIVED: f64 = 1e-7;
/// ... or after this many rounds, if they then change by less than `CLOSE`.
const ROUNDS: usize = 25;
const CLOSE: f64 = 1e-4;
/// No atom may move further than this at once, in bohr.
const FARTHEST: f64 = 1.0;

/// Enough coordinates to describe every change of shape, usually more.
pub(crate) struct Coordinates {
    primitives: Vec<Primitive>,
    atoms: usize,
    /// All atoms hang together, and only their shape counts.
    single: bool,
    cartesian: bool,
}

/// The derivatives B of the coordinates with respect to the positions as U S Vᵀ, without the
/// directions in which nothing changes.
pub(crate) struct Decomposition {
    /// The changes of the coordinates that can happen, as orthonormal columns.
    pub possible: Mat<f64>,
    values: Vec<f64>,
    moves: Mat<f64>,
}

impl Decomposition {
    /// Moves the atoms so that the coordinates change as closely as possible to this.
    pub fn displacement(&self, dq: &[f64]) -> Vec<Vector> {
        let moved = self.through(&self.possible, &self.moves, dq);
        vectors(&moved)
    }

    /// Gradient with respect to the coordinates.
    pub fn internal_gradient(&self, gradient: &[Vector]) -> Vec<f64> {
        self.through(&self.moves, &self.possible, gradient.as_flattened())
    }

    /// to S⁻¹ fromᵀ v
    fn through(&self, from: &Mat<f64>, to: &Mat<f64>, v: &[f64]) -> Vec<f64> {
        let v = Mat::from_fn(v.len(), 1, |i, _| v[i]);
        let mut parts = from.transpose() * v;
        for (i, value) in self.values.iter().enumerate() {
            parts[(i, 0)] /= value;
        }
        let result = to * parts;
        (0..result.nrows()).map(|i| result[(i, 0)]).collect()
    }
}

impl Coordinates {
    /// Chooses coordinates from the distances between the atoms. Bonds given by a file are not
    /// used, so that the format of the file does not matter.
    pub fn new(m: &Molecule) -> Self {
        let x: Vec<Vector> = m.atoms().iter().map(|a| a.position).collect();
        let n = x.len();
        let neighbours = neighbours(m);
        let straight = |i: usize, j: usize, k: usize| angle(x[i], x[j], x[k]) > LINEAR;
        let bonds = || {
            let of = |i: usize| neighbours[i].iter().map(move |&j| (i, j));
            (0..n).flat_map(of).filter(|(i, j)| i < j)
        };

        let mut all: Vec<Primitive> = bonds().map(|(i, j)| Primitive::Distance { i, j }).collect();
        let mut has_angle = vec![false; n];
        for j in 0..n {
            for (count, &i) in neighbours[j].iter().enumerate() {
                for &k in &neighbours[j][count + 1..] {
                    if straight(i, j, k) {
                        let axes = perpendicular(unit(sub(x[k], x[i])));
                        all.extend(axes.map(|axis| Primitive::LinearBend { i, j, k, axis }));
                    } else {
                        all.push(Primitive::Angle { i, j, k });
                        has_angle[j] = true;
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        for (j, k) in bonds() {
            for (i, near_i) in ends(&neighbours, &straight, j, k) {
                for (l, near_l) in ends(&neighbours, &straight, k, j) {
                    let chain = [i, near_i, near_l, l];
                    let reverse = [l, near_l, near_i, i];
                    let distinct: BTreeSet<usize> = chain.into();
                    // The two middle atoms may be the ends of a longer straight chain.
                    let twistable = distinct.len() == 4
                        && !straight(i, near_i, near_l)
                        && !straight(near_i, near_l, l);
                    if twistable && seen.insert(chain.min(reverse)) {
                        let [i, j, k, l] = chain;
                        all.push(Primitive::Torsion { i, j, k, l });
                    }
                }
            }
        }
        for (atom, near) in neighbours.iter().enumerate() {
            if let [a, b, c] = near[..] {
                let (u, v) = (unit(sub(x[b], x[a])), unit(sub(x[c], x[a])));
                if norm(cross(u, v)) > FLAT {
                    all.push(Primitive::OutOfPlane {
                        center: atom,
                        a,
                        b,
                        c,
                    });
                }
            }
        }

        let fragments = fragments(&neighbours);
        if fragments.len() > 1 {
            for atoms in &fragments {
                let bent = atoms.iter().any(|&a| has_angle[a]);
                all.extend(placement(atoms, &x, bent));
            }
        }
        Self {
            primitives: all,
            atoms: n,
            single: fragments.len() == 1,
            cartesian: false,
        }
    }

    /// The positions themselves.
    pub fn cartesian(m: &Molecule) -> Self {
        let n = m.atoms().len();
        let of = |atom: usize| {
            [0, 1, 2].map(|axis| Primitive::Translation {
                atoms: vec![atom],
                axis,
            })
        };
        Self {
            primitives: (0..n).flat_map(of).collect(),
            atoms: n,
            single: false,
            cartesian: true,
        }
    }

    pub fn primitives(&self) -> &[Primitive] {
        &self.primitives
    }

    pub fn is_cartesian(&self) -> bool {
        self.cartesian
    }

    pub fn values(&self, x: &[Vector]) -> Vec<f64> {
        self.primitives.iter().map(|p| p.value(x)).collect()
    }

    pub fn difference(&self, a: &[f64], b: &[f64]) -> Vec<f64> {
        let pairs = a.iter().zip(b).zip(&self.primitives);
        pairs.map(|((a, b), p)| p.difference(*a, *b)).collect()
    }

    /// One row for each coordinate, with its derivatives with respect to x, y, z of each atom.
    /// Coordinates of a single molecule do not follow its motion as a whole.
    pub fn b_matrix(&self, x: &[Vector]) -> Mat<f64> {
        let mut b = Mat::zeros(self.primitives.len(), 3 * self.atoms);
        for (row, primitive) in self.primitives.iter().enumerate() {
            for (atom, derivative) in primitive.derivatives(x) {
                for axis in 0..3 {
                    b[(row, 3 * atom + axis)] += derivative[axis];
                }
            }
        }
        // Only linear bends and rounding errors have such a part.
        if self.single
            && let Some(rigid) = rigid_motions(x)
        {
            let part = &b * &rigid;
            b -= part * rigid.transpose();
        }
        b
    }

    /// `None` if there are numbers that are not finite.
    pub fn decompose(&self, x: &[Vector]) -> Option<Decomposition> {
        let b = self.b_matrix(x);
        if !b.as_ref().is_all_finite() {
            return None;
        }
        let (possible, values, moves) = significant(&b, SINGULAR)?;
        Some(Decomposition {
            possible,
            values,
            moves,
        })
    }

    /// Whether every change of shape changes a coordinate.
    pub fn is_complete(&self, x: &[Vector]) -> bool {
        let rigid = match rigid_motions(x) {
            Some(rigid) if self.single => rigid.ncols(),
            _ => 0,
        };
        self.decompose(x)
            .is_some_and(|d| d.values.len() + rigid == 3 * self.atoms)
    }

    /// Whether the molecule has changed so much that other coordinates suit it better.
    pub fn is_stale(&self, x: &[Vector]) -> bool {
        self.primitives.iter().any(|p| p.is_stale(x))
    }

    /// Positions where the coordinates have changed by `dq`, as far as they can. `None` if that
    /// is not found, or too far away.
    pub fn move_by(&self, x: &[Vector], dq: &[f64]) -> Option<Vec<Vector>> {
        let start = self.values(x);
        let mut moved = x.to_vec();
        let mut last = f64::INFINITY;
        for _ in 0..ROUNDS {
            let so_far = self.difference(&self.values(&moved), &start);
            let missing: Vec<f64> = dq.iter().zip(so_far).map(|(d, s)| d - s).collect();
            let change = self.decompose(&moved)?.displacement(&missing);
            for (p, change) in moved.iter_mut().zip(&change) {
                *p = add(*p, *change);
            }
            let near = |(p, x): (&Vector, &Vector)| (0..3).all(|k| (p[k] - x[k]).abs() <= FARTHEST);
            if !moved.iter().zip(x).all(near) {
                return None;
            }
            let size = rms(change.as_flattened());
            if size < ARRIVED {
                return Some(moved);
            }
            if size > 2.0 * last {
                return None;
            }
            last = size;
        }
        (last < CLOSE).then_some(moved)
    }
}

pub(crate) fn rms(values: &[f64]) -> f64 {
    let squares: f64 = values.iter().map(|v| v * v).sum();
    (squares / values.len() as f64).sqrt()
}

fn vectors(values: &[f64]) -> Vec<Vector> {
    values.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect()
}

fn neighbours(m: &Molecule) -> Vec<Vec<usize>> {
    let atoms = m.atoms();
    let bonded = |i: usize, j: usize| {
        let (a, b) = (&atoms[i], &atoms[j]);
        let reach = BONDED * (a.element.covalent_radius() + b.element.covalent_radius());
        i != j && norm(sub(a.position, b.position)) < reach
    };
    let of = |i: usize| (0..atoms.len()).filter(|&j| bonded(i, j)).collect();
    (0..atoms.len()).map(of).collect()
}

/// Atoms that hang together, by number.
fn fragments(neighbours: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut found = vec![false; neighbours.len()];
    let mut fragments = Vec::new();
    for start in 0..neighbours.len() {
        if found[start] {
            continue;
        }
        found[start] = true;
        let mut atoms = vec![start];
        let mut next = 0;
        while next < atoms.len() {
            for &j in &neighbours[atoms[next]] {
                if !found[j] {
                    found[j] = true;
                    atoms.push(j);
                }
            }
            next += 1;
        }
        atoms.sort_unstable();
        fragments.push(atoms);
    }
    fragments
}

/// The bonds at the end of a bond, seen from `k` over `j`, as pairs of outer and inner atom.
/// Where the chain is straight, those further on.
fn ends(
    neighbours: &[Vec<usize>],
    straight: &impl Fn(usize, usize, usize) -> bool,
    j: usize,
    k: usize,
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut open = vec![(j, k)];
    // Each bond once, in case a chain closes to a ring.
    let mut seen = BTreeSet::from([(j, k)]);
    while let Some((j, k)) = open.pop() {
        for &i in neighbours[j].iter().filter(|&&i| i != k) {
            if !straight(i, j, k) {
                found.push((i, j));
            } else if seen.insert((i, j)) {
                open.push((i, j));
            }
        }
    }
    found
}

/// Coordinates for the place and orientation of one of several fragments.
fn placement(atoms: &[usize], x: &[Vector], bent: bool) -> Vec<Primitive> {
    let mut all: Vec<Primitive> = (0..3)
        .map(|axis| Primitive::Translation {
            atoms: atoms.to_vec(),
            axis,
        })
        .collect();
    let middle = center(atoms.iter().map(|&a| x[a]));
    let reference: Vec<Vector> = atoms.iter().map(|&a| sub(x[a], middle)).collect();
    let squares: f64 = reference.iter().map(|r| dot(*r, *r)).sum();
    let scale = (squares / atoms.len() as f64).sqrt();
    if atoms.len() == 1 {
        // Has no orientation.
    } else if bent {
        all.extend((0..3).map(|axis| Primitive::Rotation {
            atoms: atoms.to_vec(),
            reference: reference.clone(),
            axis,
            scale,
        }));
    } else {
        // The two ends are farthest from the middle, on either side.
        let farthest = |from: Vector| {
            let distance = |a: &usize| norm(sub(x[*a], from));
            let of = atoms.iter().copied();
            of.max_by(|a, b| distance(a).total_cmp(&distance(b)))
                .expect("a fragment has atoms")
        };
        let first = farthest(middle);
        let last = farthest(x[first]);
        let axes = perpendicular(unit(sub(x[last], x[first])));
        all.extend(axes.map(|axis| Primitive::Direction {
            first,
            last,
            axis,
            scale,
        }));
    }
    all
}

/// Two unit vectors perpendicular to a unit vector and to each other.
fn perpendicular(direction: Vector) -> [Vector; 2] {
    let smallest = (0..3)
        .min_by(|&i, &j| direction[i].abs().total_cmp(&direction[j].abs()))
        .expect("there are three axes");
    let mut axis = [0.0; 3];
    axis[smallest] = 1.0;
    let first = unit(cross(direction, axis));
    [first, cross(direction, first)]
}

/// Orthonormal columns that move all atoms together: three translations, and three rotations or
/// two if all atoms are on a line. `None` for positions that are not finite.
fn rigid_motions(x: &[Vector]) -> Option<Mat<f64>> {
    let middle = center(x.iter().copied());
    let motions = Mat::from_fn(3 * x.len(), 6, |row, motion| {
        let mut e = [0.0; 3];
        e[motion % 3] = 1.0;
        let moved = if motion < 3 {
            e
        } else {
            cross(e, sub(x[row / 3], middle))
        };
        moved[row % 3]
    });
    if !motions.as_ref().is_all_finite() {
        return None;
    }
    Some(significant(&motions, RIGID)?.0)
}

/// U, S and V of a matrix, with the singular values above this share of the largest.
fn significant(matrix: &Mat<f64>, share: f64) -> Option<(Mat<f64>, Vec<f64>, Mat<f64>)> {
    let svd = matrix.thin_svd().ok()?;
    let values = svd.S().column_vector();
    let values: Vec<f64> = (0..values.nrows()).map(|i| values[i]).collect();
    let smallest = share * values.first().copied().unwrap_or(0.0);
    let count = values.iter().take_while(|&&v| v > smallest).count();
    Some((
        svd.U().subcols(0, count).to_owned(),
        values[..count].to_vec(),
        svd.V().subcols(0, count).to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use meta_mol::{Atom, Element, read_sdf, read_xyz};

    use super::*;
    use crate::vector::scale;

    macro_rules! read {
        ($name:literal) => {
            read_xyz(
                include_str!(concat!("../tests/geometries/", $name, ".xyz")),
                0,
                1,
            )
            .unwrap()
        };
    }

    fn positions(m: &Molecule) -> Vec<Vector> {
        m.atoms().iter().map(|a| a.position).collect()
    }

    /// Positions in ångström.
    fn molecule(atoms: &[(&str, Vector)], multiplicity: u32) -> Molecule {
        let atoms = atoms.iter().map(|&(symbol, p)| Atom {
            element: Element::from_symbol(symbol).unwrap(),
            position: scale(1.0 / meta_mol::BOHR_IN_ANGSTROM, p),
        });
        Molecule::new(atoms.collect(), 0, multiplicity).unwrap()
    }

    fn cluster(parts: &[(&[(&'static str, Vector)], Vector)]) -> Molecule {
        let mut atoms = Vec::new();
        for (part, shift) in parts {
            atoms.extend(part.iter().map(|&(symbol, p)| (symbol, add(p, *shift))));
        }
        molecule(&atoms, 1)
    }

    const WATER: [(&str, Vector); 3] = [
        ("O", [0.0, 0.0, 0.0]),
        ("H", [0.96, 0.0, 0.0]),
        ("H", [-0.24, 0.93, 0.1]),
    ];
    const CARBON_DIOXIDE: [(&str, Vector); 3] = [
        ("O", [-1.16, 0.0, 0.0]),
        ("C", [0.0; 3]),
        ("O", [1.16, 0.0, 0.0]),
    ];
    const HYDROGEN_FLUORIDE: [(&str, Vector); 2] = [("F", [0.0; 3]), ("H", [0.7, 0.6, 0.0])];

    fn turned(p: Vector, about: Vector, axis: Vector, angle: f64) -> Vector {
        // Rodrigues' formula.
        let (s, c) = angle.sin_cos();
        let v = sub(p, about);
        let along = scale((1.0 - c) * dot(axis, v), axis);
        add(
            about,
            add(add(scale(c, v), scale(s, cross(axis, v))), along),
        )
    }

    /// 2-butyne with these angles at its two middle atoms, bent in different directions.
    fn bent_butyne(first: f64, second: f64) -> Molecule {
        let m = read!("2-butyne");
        let mut x = positions(&m);
        let line = unit(sub(x[3], x[2]));
        let across = unit(cross(line, [0.3, 0.5, 0.8]));
        let axes = [
            across,
            unit(cross(line, unit(add(across, cross(line, across))))),
        ];
        for (center, group, axis, bend) in [
            (2, [0, 4, 5, 6], axes[0], first),
            (3, [1, 7, 8, 9], axes[1], second),
        ] {
            // Straighten, then bend.
            let other = 5 - center;
            let now = angle(x[group[0]], x[center], x[other]);
            let normal = cross(sub(x[group[0]], x[center]), sub(x[other], x[center]));
            for atom in group {
                x[atom] = turned(x[atom], x[center], unit(normal), now - std::f64::consts::PI);
            }
            for atom in group {
                x[atom] = turned(x[atom], x[center], axis, (180.0 - bend).to_radians());
            }
        }
        m.with_positions(&x).unwrap()
    }

    #[test]
    fn coordinate_sets_are_complete() {
        let formaldehyde = molecule(
            &[
                ("C", [0.0; 3]),
                ("O", [1.2, 0.0, 0.0]),
                ("H", [-0.6, 0.94, 0.0]),
                ("H", [-0.6, -0.94, 0.0]),
            ],
            1,
        );
        let methyl = molecule(
            &[
                ("C", [0.0; 3]),
                ("H", [1.08, 0.0, 0.0]),
                ("H", [-0.54, 0.935, 0.0]),
                ("H", [-0.54, -0.935, 0.0]),
            ],
            2,
        );
        let apart = [0.3, 2.9, 0.4];
        let neon: [(&str, Vector); 1] = [("Ne", [0.0, 0.0, 3.2])];
        for (name, m, single) in [
            ("water", read!("water"), true),
            ("ammonia", read!("ammonia"), true),
            ("methyl", methyl, true),
            ("formaldehyde", formaldehyde, true),
            ("carbon dioxide", read!("carbon-dioxide"), true),
            ("hydrogen cyanide", read!("hydrogen-cyanide"), true),
            ("acetylene", read!("acetylene"), true),
            ("propyne", read!("propyne"), true),
            ("2-butyne", read!("2-butyne"), true),
            ("benzene", read!("benzene"), true),
            ("norbornane", read!("norbornane"), true),
            ("ethanol", read!("ethanol"), true),
            (
                "water dimer",
                cluster(&[(&WATER, [0.0; 3]), (&WATER, apart)]),
                false,
            ),
            (
                "HF dimer",
                cluster(&[(&HYDROGEN_FLUORIDE, [0.0; 3]), (&HYDROGEN_FLUORIDE, apart)]),
                false,
            ),
            (
                "CO2 with water",
                cluster(&[(&CARBON_DIOXIDE, [0.0; 3]), (&WATER, apart)]),
                false,
            ),
            (
                "neon with water",
                cluster(&[(&neon, [0.0; 3]), (&WATER, [0.0; 3])]),
                false,
            ),
        ] {
            let c = Coordinates::new(&m);
            let x = positions(&m);
            assert_eq!(c.single, single, "{name}");
            assert!(c.is_complete(&x), "{name}: {:?}", c.primitives());
            assert!(!c.is_stale(&x), "{name}");
            assert!(!c.is_cartesian());
        }
    }

    #[test]
    fn missing_coordinates_are_noticed() {
        let m = read!("ethanol");
        let mut c = Coordinates::new(&m);
        c.primitives
            .retain(|p| !matches!(p, Primitive::Torsion { .. }));
        assert!(!c.is_complete(&positions(&m)));
    }

    #[test]
    fn cartesian_coordinates_are_positions() {
        let m = read!("water");
        let x = positions(&m);
        let c = Coordinates::cartesian(&m);
        assert!(c.is_cartesian() && c.is_complete(&x) && !c.is_stale(&x));
        assert_eq!(c.values(&x), x.concat());
        let dq: Vec<f64> = (0..9).map(|i| 0.01 * f64::from(i)).collect();
        let moved = c.move_by(&x, &dq).unwrap().concat();
        for ((moved, x), dq) in moved.iter().zip(x.concat()).zip(&dq) {
            assert!((moved - x - dq).abs() < 1e-12);
        }
    }

    #[test]
    fn butyne_with_bends_on_both_sides_of_175_is_complete() {
        let m = bent_butyne(173.7, 175.3);
        let x = positions(&m);
        for (atoms, expected) in [([0, 2, 3], 173.7_f64), ([2, 3, 1], 175.3)] {
            let found = angle(x[atoms[0]], x[atoms[1]], x[atoms[2]]);
            assert!((found.to_degrees() - expected).abs() < 1e-6, "{found}");
        }
        let c = Coordinates::new(&m);
        assert_eq!(c.decompose(&x).unwrap().possible.ncols(), 24);
        assert!(c.is_complete(&x));
        let twist = |p: &&Primitive| matches!(p, Primitive::Torsion { .. });
        assert_eq!(c.primitives().iter().filter(twist).count(), 9);
    }

    #[test]
    fn rigid_motion_changes_nothing() {
        for m in [
            read!("ethanol"),
            read!("carbon-dioxide"),
            bent_butyne(170.0, 172.0),
        ] {
            let x = positions(&m);
            let b = Coordinates::new(&m).b_matrix(&x);
            for axis in 0..3 {
                let mut e = [0.0; 3];
                e[axis] = 1.0;
                for motion in [vec![e; x.len()], x.iter().map(|p| cross(e, *p)).collect()] {
                    let motion = motion.concat();
                    let change = &b * Mat::from_fn(motion.len(), 1, |i, _| motion[i]);
                    assert!(change.norm_max() < 1e-10, "{}", change.norm_max());
                }
            }
        }
    }

    #[test]
    fn moves_arrive() {
        let m = read!("ethanol");
        let x = positions(&m);
        let c = Coordinates::new(&m);
        let torsion = |p: &Primitive| matches!(p, Primitive::Torsion { .. });
        let mut dq = vec![0.0; c.primitives().len()];
        dq[c.primitives().iter().position(torsion).unwrap()] = 0.1;
        let moved = c.move_by(&x, &dq).unwrap();
        let change = c.difference(&c.values(&moved), &c.values(&x));
        assert!(norm(sub(moved[8], x[8])) > 1e-3 || norm(sub(moved[3], x[3])) > 1e-3);
        let possible = c.decompose(&moved).unwrap().possible;
        let missing = Mat::from_fn(dq.len(), 1, |i, _| dq[i] - change[i]);
        let missing = possible.transpose() * missing;
        assert!(missing.norm_max() < 1e-6, "{}", missing.norm_max());
    }

    #[test]
    fn impossible_moves_are_refused() {
        let m = read!("water");
        let c = Coordinates::new(&m);
        let mut dq = vec![0.0; c.primitives().len()];
        assert!(matches!(c.primitives()[0], Primitive::Distance { .. }));
        for step in [50.0, -50.0, f64::NAN] {
            dq[0] = step;
            assert!(c.move_by(&positions(&m), &dq).is_none(), "{step}");
        }
    }

    #[test]
    fn both_file_formats_agree() {
        let sdf = read_sdf(include_str!("../tests/geometries/ethanol.sdf"), 1).unwrap();
        assert!(!sdf.bonds().is_empty());
        let [a, b] = [&sdf, &read!("ethanol")].map(|m| Coordinates::new(m).primitives);
        assert_eq!(a, b);
    }

    #[test]
    fn large_changes_make_coordinates_stale() {
        // An ordinary angle that opens.
        let m = molecule(&WATER, 1);
        let c = Coordinates::new(&m);
        let straight = |degrees: f64| {
            let (s, c) = degrees.to_radians().sin_cos();
            vec![[0.0; 3], [1.8, 0.0, 0.0], [1.8 * c, 1.8 * s, 0.0]]
        };
        assert!(!c.is_stale(&straight(174.0)));
        assert!(c.is_stale(&straight(176.0)));

        // A straight chain that bends. The file has the carbon last.
        let c = Coordinates::new(&read!("carbon-dioxide"));
        let chain = |degrees: f64| {
            let (s, c) = (90.0 - 0.5 * degrees).to_radians().sin_cos();
            vec![[-2.2 * c, 2.2 * s, 0.0], [2.2 * c, 2.2 * s, 0.0], [0.0; 3]]
        };
        assert!(!c.is_stale(&chain(156.0)));
        assert!(c.is_stale(&chain(154.0)));

        // A fragment that turns.
        let m = cluster(&[(&WATER, [0.0; 3]), (&CARBON_DIOXIDE, [0.0, 3.5, 0.0])]);
        let c = Coordinates::new(&m);
        let turn = |atoms: std::ops::Range<usize>, angle: f64| {
            let mut x = positions(&m);
            let about = x[atoms.start];
            for atom in atoms {
                x[atom] = turned(x[atom], about, [0.0, 0.0, 1.0], angle);
            }
            c.is_stale(&x)
        };
        assert_eq!([0.0, 1.9, 2.1].map(|a| turn(0..3, a)), [false, false, true]);
        assert_eq!([0.5, 1.1].map(|a| turn(3..6, a)), [false, true]);
    }
}
