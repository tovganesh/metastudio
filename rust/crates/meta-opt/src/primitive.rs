//! Single internal coordinates.

use std::f64::consts::PI;

use faer::{Mat, Side};

use crate::vector::{Vector, add, center as middle, cross, dot, norm, scale, sub, unit};

/// One number that describes the shape of a molecule, or the place of a part of it. Atoms are
/// counted from 0.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Primitive {
    Distance {
        i: usize,
        j: usize,
    },
    /// Angle at `j`.
    Angle {
        i: usize,
        j: usize,
        k: usize,
    },
    /// Bend of a nearly straight chain towards a fixed unit vector.
    LinearBend {
        i: usize,
        j: usize,
        k: usize,
        axis: Vector,
    },
    /// Signed dihedral angle. `j` and `k` need not be bonded.
    Torsion {
        i: usize,
        j: usize,
        k: usize,
        l: usize,
    },
    /// Height of an atom over the plane of its three neighbours, in mean bond lengths.
    OutOfPlane {
        center: usize,
        a: usize,
        b: usize,
        c: usize,
    },
    /// Mean of one Cartesian component.
    Translation {
        atoms: Vec<usize>,
        axis: usize,
    },
    /// Component of the rotation vector from the reference to the present positions.
    Rotation {
        atoms: Vec<usize>,
        /// Relative to their center.
        reference: Vec<Vector>,
        axis: usize,
        scale: f64,
    },
    /// Component of the direction of a straight fragment along a fixed unit vector.
    Direction {
        first: usize,
        last: usize,
        axis: Vector,
        scale: f64,
    },
}

/// Rotations below this, as half the sine of the angle, are taken to be infinitesimal.
const TINY: f64 = 1e-6;
/// Ordinary angles above this are stale.
const NEARLY_STRAIGHT: f64 = 175.0 * PI / 180.0;
/// Linear bends of angles below this are stale.
const BENT: f64 = 155.0 * PI / 180.0;
/// Axes that were perpendicular to a chain are stale when their share along it is above this.
const TILTED: f64 = 0.6;
/// Rotations by more than this are stale. At π they jump.
const TURNED: f64 = 2.0;

impl Primitive {
    pub fn value(&self, x: &[Vector]) -> f64 {
        match *self {
            Self::Distance { i, j } => norm(sub(x[i], x[j])),
            Self::Angle { i, j, k } => angle(x[i], x[j], x[k]),
            Self::LinearBend { i, j, k, axis } => {
                let sum = add(unit(sub(x[i], x[j])), unit(sub(x[k], x[j])));
                dot(sum, axis)
            }
            Self::Torsion { i, j, k, l } => {
                let [a, b, c] = [sub(x[j], x[i]), sub(x[k], x[j]), sub(x[l], x[k])];
                let (n, m) = (cross(a, b), cross(b, c));
                (norm(b) * dot(a, m)).atan2(dot(n, m))
            }
            Self::OutOfPlane { center, a, b, c } => {
                let normal = unit(cross(sub(x[b], x[a]), sub(x[c], x[a])));
                let neighbours = [x[a], x[b], x[c]];
                let height = dot(normal, sub(x[center], middle(neighbours.into_iter())));
                height / mean_distance(x[center], neighbours)
            }
            Self::Translation { ref atoms, axis } => middle(atoms.iter().map(|&a| x[a]))[axis],
            Self::Rotation {
                ref atoms,
                ref reference,
                axis,
                scale,
            } => scale * Turn::new(atoms, reference, x).vector()[axis],
            Self::Direction {
                first,
                last,
                axis,
                scale,
            } => scale * dot(unit(sub(x[last], x[first])), axis),
        }
    }

    /// Derivatives with respect to the position of each atom that matters.
    pub fn derivatives(&self, x: &[Vector]) -> Vec<(usize, Vector)> {
        match *self {
            Self::Distance { i, j } => {
                let u = unit(sub(x[i], x[j]));
                vec![(i, u), (j, scale(-1.0, u))]
            }
            Self::Angle { i, j, k } => {
                let (u, v) = (sub(x[i], x[j]), sub(x[k], x[j]));
                let (a, b) = (norm(u), norm(v));
                let (u, v) = (scale(1.0 / a, u), scale(1.0 / b, v));
                let normal = unit(cross(u, v));
                let first = scale(1.0 / a, cross(u, normal));
                let last = scale(1.0 / b, cross(normal, v));
                bend(i, j, k, first, last)
            }
            Self::LinearBend { i, j, k, axis } => {
                let first = unit_derivative(sub(x[i], x[j]), axis);
                let last = unit_derivative(sub(x[k], x[j]), axis);
                bend(i, j, k, first, last)
            }
            Self::Torsion { i, j, k, l } => {
                // Blondel and Karplus, J. Comput. Chem. 17, 1132 (1996),
                // doi:10.1002/(SICI)1096-987X(19960715)17:9<1132::AID-JCC5>3.0.CO;2-T.
                let [f, g, h] = [sub(x[i], x[j]), sub(x[j], x[k]), sub(x[l], x[k])];
                let (a, b) = (cross(f, g), cross(h, g));
                let length = norm(g);
                let (a, b) = (scale(1.0 / dot(a, a), a), scale(1.0 / dot(b, b), b));
                let first = scale(-length, a);
                let last = scale(length, b);
                let twist = sub(scale(dot(f, g) / length, a), scale(dot(h, g) / length, b));
                vec![
                    (i, first),
                    (j, sub(twist, first)),
                    (k, scale(-1.0, add(twist, last))),
                    (l, last),
                ]
            }
            Self::OutOfPlane { center, a, b, c } => {
                let (u, v) = (sub(x[b], x[a]), sub(x[c], x[a]));
                let neighbours = [x[a], x[b], x[c]];
                let from_plane = sub(x[center], middle(neighbours.into_iter()));
                let normal = cross(u, v);
                let size = norm(normal);
                let normal = scale(1.0 / size, normal);
                let height = dot(normal, from_plane);
                let length = mean_distance(x[center], neighbours);
                // The normal turns when a neighbour moves.
                let in_plane = scale(1.0 / size, sub(from_plane, scale(height, normal)));
                let (by_b, by_c) = (cross(v, in_plane), cross(in_plane, u));
                let by_a = scale(-1.0, add(by_b, by_c));
                let mut at_center = scale(1.0 / length, normal);
                let mut all = Vec::with_capacity(4);
                for (atom, turned) in [(a, by_a), (b, by_b), (c, by_c)] {
                    let moved = add(turned, scale(-1.0 / 3.0, normal));
                    let share = height / (3.0 * length * length);
                    let bond = scale(share, unit(sub(x[center], x[atom])));
                    at_center = sub(at_center, bond);
                    all.push((atom, add(scale(1.0 / length, moved), bond)));
                }
                all.push((center, at_center));
                all
            }
            Self::Translation { ref atoms, axis } => {
                let mut share = [0.0; 3];
                share[axis] = 1.0 / atoms.len() as f64;
                atoms.iter().map(|&a| (a, share)).collect()
            }
            Self::Rotation {
                ref atoms,
                ref reference,
                axis,
                scale: factor,
            } => {
                let turn = Turn::new(atoms, reference, x);
                let pairs = atoms.iter().zip(reference);
                pairs
                    .map(|(&atom, r)| {
                        let by = |k| factor * turn.derivative(k, *r)[axis];
                        (atom, [by(0), by(1), by(2)])
                    })
                    .collect()
            }
            Self::Direction {
                first,
                last,
                axis,
                scale: factor,
            } => {
                let d = scale(factor, unit_derivative(sub(x[last], x[first]), axis));
                vec![(last, d), (first, scale(-1.0, d))]
            }
        }
    }

    /// Whether the atoms have moved to where this coordinate is no longer a good one.
    pub fn is_stale(&self, x: &[Vector]) -> bool {
        let straight = |i: usize, j: usize, k: usize| angle(x[i], x[j], x[k]) > NEARLY_STRAIGHT;
        match *self {
            Self::Angle { i, j, k } => straight(i, j, k),
            Self::Torsion { i, j, k, l } => straight(i, j, k) || straight(j, k, l),
            Self::LinearBend { i, j, k, axis } => {
                angle(x[i], x[j], x[k]) < BENT || dot(unit(sub(x[k], x[i])), axis).abs() > TILTED
            }
            Self::Rotation {
                ref atoms,
                ref reference,
                ..
            } => norm(Turn::new(atoms, reference, x).vector()) > TURNED,
            Self::Direction {
                first, last, axis, ..
            } => dot(unit(sub(x[last], x[first])), axis).abs() > TILTED,
            Self::Distance { .. } | Self::OutOfPlane { .. } | Self::Translation { .. } => false,
        }
    }

    /// a - b, the short way round for torsions.
    pub fn difference(&self, a: f64, b: f64) -> f64 {
        let difference = a - b;
        if !matches!(self, Self::Torsion { .. }) {
            return difference;
        }
        let turns = ((difference - PI) / (2.0 * PI)).ceil();
        difference - 2.0 * PI * turns
    }
}

/// Angle at `b`.
pub(crate) fn angle(a: Vector, b: Vector, c: Vector) -> f64 {
    let (u, v) = (sub(a, b), sub(c, b));
    norm(cross(u, v)).atan2(dot(u, v))
}

/// Derivatives of a bend from those of its outer atoms.
fn bend(i: usize, j: usize, k: usize, first: Vector, last: Vector) -> Vec<(usize, Vector)> {
    vec![(i, first), (j, scale(-1.0, add(first, last))), (k, last)]
}

/// Derivative of unit(v) · axis with respect to v.
fn unit_derivative(v: Vector, axis: Vector) -> Vector {
    let length = norm(v);
    let u = scale(1.0 / length, v);
    scale(1.0 / length, sub(axis, scale(dot(axis, u), u)))
}

fn mean_distance(from: Vector, to: [Vector; 3]) -> f64 {
    to.iter().map(|p| norm(sub(from, *p))).sum::<f64>() / 3.0
}

/// The rotation that brings the reference positions closest to the present ones, by quaternions:
/// Coutsias, Seok and Dill, J. Comput. Chem. 25, 1849 (2004), doi:10.1002/jcc.20110.
struct Turn {
    /// Lowest eigenvalue first; the last eigenvector is the quaternion.
    values: [f64; 4],
    vectors: [[f64; 4]; 4],
}

impl Turn {
    fn new(atoms: &[usize], reference: &[Vector], x: &[Vector]) -> Self {
        // The reference is centered, so the center of the present positions drops out. Taking it
        // off first avoids rounding errors far from the origin.
        let middle = middle(atoms.iter().map(|&a| x[a]));
        let mut correlation = [[0.0; 3]; 3];
        for (&atom, r) in atoms.iter().zip(reference) {
            let p = sub(x[atom], middle);
            for i in 0..3 {
                for j in 0..3 {
                    correlation[i][j] += p[i] * r[j];
                }
            }
        }
        let matrix = quaternion_matrix(correlation);
        let matrix = Mat::from_fn(4, 4, |i, j| matrix[i][j]);
        let Ok(eigen) = matrix.self_adjoint_eigen(Side::Lower) else {
            // Positions that are not finite. The caller sees that in the values.
            return Self {
                values: [f64::NAN; 4],
                vectors: [[f64::NAN; 4]; 4],
            };
        };
        let (values, vectors) = (eigen.S().column_vector(), eigen.U());
        let sign = if vectors[(0, 3)] < 0.0 { -1.0 } else { 1.0 };
        Self {
            values: [0, 1, 2, 3].map(|k| values[k]),
            vectors: [0, 1, 2, 3].map(|k| [0, 1, 2, 3].map(|i| sign * vectors[(i, k)])),
        }
    }

    fn vector(&self) -> Vector {
        let [cosine, x, y, z] = self.vectors[3];
        scale(ratio(cosine, norm([x, y, z])), [x, y, z])
    }

    /// Change of the vector when an atom with this reference position moves along an axis.
    fn derivative(&self, axis: usize, reference: Vector) -> Vector {
        let mut correlation = [[0.0; 3]; 3];
        correlation[axis] = reference;
        let matrix = quaternion_matrix(correlation);
        let q = self.vectors[3];
        let product = matrix.map(|row| (0..4).map(|i| row[i] * q[i]).sum::<f64>());
        let mut change = [0.0; 4];
        for (value, vector) in self.values.iter().zip(&self.vectors).take(3) {
            let overlap: f64 = (0..4).map(|i| vector[i] * product[i]).sum();
            for i in 0..4 {
                change[i] += vector[i] * overlap / (self.values[3] - value);
            }
        }
        let ([cosine, x, y, z], [d_cosine, dx, dy, dz]) = (q, change);
        let (part, d_part) = ([x, y, z], [dx, dy, dz]);
        let sine = norm(part);
        let factor = ratio(cosine, sine);
        if sine < TINY {
            return scale(factor, d_part);
        }
        let d_sine = dot(part, d_part) / sine;
        let d_angle = 2.0 * (cosine * d_sine - sine * d_cosine);
        let d_factor = (d_angle - factor * d_sine) / sine;
        add(scale(factor, d_part), scale(d_factor, part))
    }
}

/// Angle of a rotation over the sine of its half.
fn ratio(cosine: f64, sine: f64) -> f64 {
    if sine < TINY {
        2.0
    } else {
        2.0 * sine.atan2(cosine) / sine
    }
}

/// The matrix F with qᵀFq = Σ U(q)_ij c_ij, where U(q) is the rotation of a unit quaternion.
fn quaternion_matrix(c: [[f64; 3]; 3]) -> [[f64; 4]; 4] {
    let (a, b, d) = (c[2][1] - c[1][2], c[0][2] - c[2][0], c[1][0] - c[0][1]);
    let (xy, xz, yz) = (c[0][1] + c[1][0], c[0][2] + c[2][0], c[1][2] + c[2][1]);
    let [x, y, z] = [c[0][0], c[1][1], c[2][2]];
    [
        [x + y + z, a, b, d],
        [a, x - y - z, xy, xz],
        [b, xy, y - x - z, yz],
        [d, xz, yz, z - x - y],
    ]
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use approx::assert_abs_diff_eq;

    use super::*;
    use crate::vector::center;

    const WATER: [Vector; 3] = [[0.0, -0.14, 0.0], [1.64, 1.14, 0.0], [-1.64, 1.14, 0.3]];

    /// Numbers from -1 to 1, always the same.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
        }

        fn shaken(&mut self, x: &[Vector], by: f64) -> Vec<Vector> {
            x.iter().map(|p| p.map(|v| v + by * self.next())).collect()
        }
    }

    fn about_z(x: &[Vector], angle: f64) -> Vec<Vector> {
        let (s, c) = angle.sin_cos();
        let turn = |p: &Vector| [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]];
        x.iter().map(turn).collect()
    }

    fn rotations(reference: &[Vector]) -> [Primitive; 3] {
        let middle = center(reference.iter().copied());
        [0, 1, 2].map(|axis| Primitive::Rotation {
            atoms: (0..reference.len()).collect(),
            reference: reference.iter().map(|p| sub(*p, middle)).collect(),
            axis,
            scale: 1.0,
        })
    }

    /// Four atoms with this dihedral angle.
    fn twisted(angle: f64) -> [Vector; 4] {
        let (s, c) = angle.sin_cos();
        [
            [1.8, 0.0, -0.7],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 2.9],
            [1.9 * c, 1.9 * s, 3.5],
        ]
    }

    /// Three atoms with this angle at the middle one.
    fn bent(angle: f64) -> [Vector; 3] {
        let (s, c) = angle.sin_cos();
        [[2.1, 0.0, 0.0], [0.0; 3], [1.9 * c, 1.9 * s, 0.0]]
    }

    const TORSION: Primitive = Primitive::Torsion {
        i: 0,
        j: 1,
        k: 2,
        l: 3,
    };
    const ANGLE: Primitive = Primitive::Angle { i: 0, j: 1, k: 2 };
    const OUT_OF_PLANE: Primitive = Primitive::OutOfPlane {
        center: 0,
        a: 1,
        b: 2,
        c: 3,
    };

    fn methyl(height: f64) -> [Vector; 4] {
        [
            [0.0, 0.0, height],
            [2.0, 0.0, 0.0],
            [-1.0, 1.7, 0.0],
            [-1.0, -1.7, 0.0],
        ]
    }

    #[test]
    fn values_are_right() {
        let distance = Primitive::Distance { i: 0, j: 1 };
        assert_eq!(distance.value(&[[0.0; 3], [0.0, 0.0, 2.0]]), 2.0);
        for angle in [0.3, FRAC_PI_2, 3.1] {
            assert_abs_diff_eq!(ANGLE.value(&bent(angle)), angle, epsilon = 1e-14);
        }
        for angle in [PI / 3.0, -PI / 3.0, 3.1] {
            assert_abs_diff_eq!(TORSION.value(&twisted(angle)), angle, epsilon = 1e-14);
        }
        assert_eq!(OUT_OF_PLANE.value(&methyl(0.0)), 0.0);
        let [up, down] = [0.4, -0.4].map(|h| OUT_OF_PLANE.value(&methyl(h)));
        assert_abs_diff_eq!(up, -down, epsilon = 1e-15);
        assert_abs_diff_eq!(up.abs(), 0.4 / 2.0, epsilon = 0.01);

        let chain = bent(3.0);
        let bend = Primitive::LinearBend {
            i: 0,
            j: 1,
            k: 2,
            axis: [0.0, 1.0, 0.0],
        };
        assert_abs_diff_eq!(bend.value(&chain), 3.0_f64.sin(), epsilon = 1e-14);

        let moved: Vec<Vector> = WATER.iter().map(|p| add(*p, [0.0, 0.5, 0.0])).collect();
        let translation = Primitive::Translation {
            atoms: vec![0, 1, 2],
            axis: 1,
        };
        let change = translation.value(&moved) - translation.value(&WATER);
        assert_abs_diff_eq!(change, 0.5, epsilon = 1e-15);

        let direction = Primitive::Direction {
            first: 0,
            last: 2,
            axis: [0.0, 1.0, 0.0],
            scale: 2.0,
        };
        let line = [[1.0, 0.0, 0.0], [2.0, 1.0, 0.0], [3.0, 2.0, 0.0]];
        assert_abs_diff_eq!(direction.value(&line), 2.0_f64.sqrt(), epsilon = 1e-15);
    }

    #[test]
    fn rotations_are_vectors() {
        for angle in [0.3, -1.9, 1e-9, 0.0] {
            let mut turned = about_z(&WATER, angle);
            for p in &mut turned {
                *p = add(*p, [3.0, -1.0, 0.2]);
            }
            let vector = rotations(&WATER).map(|r| r.value(&turned));
            for (found, expected) in vector.iter().zip([0.0, 0.0, angle]) {
                assert_abs_diff_eq!(*found, expected, epsilon = 1e-12);
            }
        }
    }

    fn check(primitive: &Primitive, x: &[Vector]) {
        const STEP: f64 = 1e-5;
        let mut analytic = vec![[0.0; 3]; x.len()];
        for (atom, d) in primitive.derivatives(x) {
            analytic[atom] = add(analytic[atom], d);
        }
        for atom in 0..x.len() {
            for axis in 0..3 {
                let [up, down] = [STEP, -STEP].map(|step| {
                    let mut x = x.to_vec();
                    x[atom][axis] += step;
                    primitive.value(&x)
                });
                let numeric = primitive.difference(up, down) / (2.0 * STEP);
                let error = analytic[atom][axis] - numeric;
                assert!(
                    error.abs() < 1e-8,
                    "{primitive:?} at {x:?}, atom {atom}, axis {axis}: {} instead of {numeric}",
                    analytic[atom][axis]
                );
            }
        }
    }

    #[test]
    fn derivatives_equal_finite_differences() {
        let mut random = Random(42);
        let axis = unit([0.3, 0.8, -0.2]);
        let linear = Primitive::LinearBend {
            i: 0,
            j: 1,
            k: 2,
            axis,
        };
        let distance = Primitive::Distance { i: 2, j: 0 };
        let direction = Primitive::Direction {
            first: 0,
            last: 2,
            axis,
            scale: 1.7,
        };
        for _ in 0..20 {
            let three = random.shaken(&WATER, 0.3);
            for p in [&ANGLE, &distance] {
                check(p, &three);
            }
            for axis in 0..3 {
                let atoms = vec![0, 2];
                check(&Primitive::Translation { atoms, axis }, &three);
            }
            for p in rotations(&WATER) {
                check(&p, &three);
                check(&p, &about_z(&three, 1.8));
            }
            let straight = random.shaken(&bent(PI), 0.2);
            check(&linear, &straight);
            check(&direction, &straight);
            let angle = PI * random.next();
            check(&TORSION, &random.shaken(&twisted(angle), 0.2));
            check(&OUT_OF_PLANE, &random.shaken(&methyl(0.3), 0.3));
        }
        check(&ANGLE, &bent(170_f64.to_radians()));
        check(&TORSION, &twisted(179.99_f64.to_radians()));
        for p in rotations(&WATER) {
            check(&p, &WATER);
        }
    }

    #[test]
    fn torsion_differences_wrap() {
        let difference = TORSION.difference(3.1, -3.1);
        assert_abs_diff_eq!(difference, 6.2 - 2.0 * PI, epsilon = 1e-12);
        assert_eq!(TORSION.difference(PI, 0.0), PI);
        assert_eq!(TORSION.difference(0.0, PI), PI);
        assert_abs_diff_eq!(ANGLE.difference(3.1, -3.1), 6.2);
    }
}
