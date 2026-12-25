//! Points and weights for integrals over a molecule.
//!
//! Space is divided among the atoms as in A. D. Becke, J. Chem. Phys. 88, 2547 (1988). The
//! spheres around an atom, and the way its size enters, are from O. Treutler and R. Ahlrichs,
//! J. Chem. Phys. 102, 346 (1995), whose M4 rule places the spheres.

use std::f64::consts::{LN_2, PI};
use std::ops::Range;

use meta_mol::{BOHR_IN_ANGSTROM, Element, Molecule};
use rayon::prelude::*;

use super::lebedev;
use crate::ScfError;

/// Points with a smaller weight are left out.
const SMALLEST_WEIGHT: f64 = 1e-16;
/// An atom's share of a point is taken to be zero below this.
const SMALLEST_SHARE: f64 = 1e-20;

/// How many points each atom gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSpec {
    /// Spheres around each atom.
    pub radial: usize,
    /// Points on each sphere: 14, 50, 302 or 590.
    pub angular: usize,
    /// Use fewer points on the inner spheres, where the density is almost round.
    pub prune: bool,
}

impl GridSpec {
    pub const DEFAULT: Self = Self {
        radial: 75,
        angular: 302,
        prune: true,
    };
    pub const FINE: Self = Self {
        radial: 99,
        angular: 590,
        prune: true,
    };

    /// Number of points on a sphere, counted from the innermost.
    fn angular_at(&self, sphere: usize) -> usize {
        let most = if !self.prune {
            self.angular
        } else if 3 * sphere < self.radial {
            14
        } else if 2 * sphere < self.radial {
            50
        } else {
            self.angular
        };
        most.min(self.angular)
    }
}

#[derive(Clone, Debug)]
pub struct Grid {
    /// In bohr.
    pub points: Vec<[f64; 3]>,
    pub weights: Vec<f64>,
    /// The atom each point belongs to and moves with.
    pub owner: Vec<u32>,
}

impl Grid {
    pub fn new(m: &Molecule, s: GridSpec) -> Result<Self, ScfError> {
        let unsupported = ScfError::UnsupportedGrid {
            angular: s.angular,
            available: &lebedev::AVAILABLE,
        };
        if lebedev::rule(s.angular).is_none() {
            return Err(unsupported);
        }
        if s.radial == 0 {
            return Err(ScfError::Unsupported {
                what: "a grid needs at least one sphere around each atom".to_string(),
            });
        }
        let mut rules = Vec::new();
        for sphere in 0..s.radial {
            rules.push(lebedev::rule(s.angular_at(sphere)).ok_or(unsupported.clone())?);
        }

        let partition = Partition::new(m);
        let mut grid = Self::from_points(Vec::new(), Vec::new(), Vec::new());
        for (owner, atom) in m.atoms().iter().enumerate() {
            let spheres = spheres(s.radial, radial_scale(atom.element));
            let mut offsets = Vec::new();
            for ((radius, weight), rule) in spheres.into_iter().zip(&rules) {
                let points = rule.iter();
                offsets.extend(points.map(|(p, share)| (p.map(|x| radius * x), weight * share)));
            }
            let points: Vec<_> = offsets
                .par_iter()
                .map_init(Scratch::default, |scratch, &(offset, weight)| {
                    let point = [0, 1, 2].map(|k| atom.position[k] + offset[k]);
                    (point, weight * partition.share(point, owner, scratch))
                })
                .filter(|(_, weight)| *weight > SMALLEST_WEIGHT)
                .collect();
            for (point, weight) in points {
                grid.points.push(point);
                grid.weights.push(weight);
                grid.owner.push(owner as u32);
            }
        }
        Ok(grid)
    }

    /// A grid made elsewhere.
    ///
    /// # Panics
    /// If the lists differ in length.
    pub fn from_points(points: Vec<[f64; 3]>, weights: Vec<f64>, owner: Vec<u32>) -> Self {
        assert!(
            points.len() == weights.len() && points.len() == owner.len(),
            "every point needs a weight and an owner"
        );
        Self {
            points,
            weights,
            owner,
        }
    }

    /// Derivative of the weights of `range` with respect to the position of every atom, when
    /// points move with their owner: one list for each atom, in the order of the points.
    ///
    /// `m` must be the molecule the grid was made for.
    ///
    /// # Panics
    /// If `range` goes beyond the last point, or a point's owner is not in `m`.
    pub fn weight_gradient(&self, m: &Molecule, range: Range<usize>) -> Vec<Vec<[f64; 3]>> {
        let partition = Partition::new(m);
        let atoms = m.atoms().len();
        let mut gradient = vec![vec![[0.0; 3]; range.len()]; atoms];
        let mut scratch = Scratch::default();
        let mut of_point = vec![[0.0; 3]; atoms];
        for (place, i) in range.enumerate() {
            let owner = self.owner[i] as usize;
            partition.share_gradient(self.points[i], owner, &mut scratch, &mut of_point);
            for (list, value) in gradient.iter_mut().zip(&of_point) {
                list[place] = value.map(|x| self.weights[i] * x);
            }
        }
        gradient
    }
}

/// Radii of the spheres around an atom, smallest first, with their weights for the volume.
fn spheres(n: usize, scale: f64) -> Vec<(f64, f64)> {
    let step = PI / (n + 1) as f64;
    let sphere = |i: usize| {
        let angle = i as f64 * step;
        let x = angle.cos();
        // Logarithm of 2 / (1 - x).
        let log = -((1.0 - x) / 2.0).ln();
        let scale = scale * (1.0 + x).powf(0.6) / LN_2;
        let radius = scale * log;
        let slope = scale * (0.6 / (1.0 + x) * log + 1.0 / (1.0 - x));
        (
            radius,
            4.0 * PI * radius * radius * slope * step * angle.sin(),
        )
    };
    (1..=n).rev().map(sphere).collect()
}

/// Becke's division of space among the atoms.
pub(crate) struct Partition {
    centers: Vec<[f64; 3]>,
    /// For each pair of atoms, one over their distance.
    inverse: Vec<f64>,
    /// For each pair of atoms, how far the border is moved towards the smaller one.
    shift: Vec<f64>,
}

/// Memory for one point.
#[derive(Default)]
pub(crate) struct Scratch {
    distance: Vec<f64>,
    /// Atoms, nearest first.
    order: Vec<usize>,
    /// Becke's cell function of each atom.
    cell: Vec<f64>,
}

impl Partition {
    pub(crate) fn new(m: &Molecule) -> Self {
        let centers: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
        let size: Vec<f64> = m
            .atoms()
            .iter()
            .map(|a| bragg_radius(a.element).sqrt())
            .collect();
        let n = centers.len();
        let (mut inverse, mut shift) = (vec![0.0; n * n], vec![0.0; n * n]);
        for a in 0..n {
            for b in (0..n).filter(|b| *b != a) {
                inverse[a * n + b] = 1.0 / distance(centers[a], centers[b]);
                let ratio = size[b] / size[a];
                shift[a * n + b] = (0.25 * (ratio - 1.0 / ratio)).clamp(-0.5, 0.5);
            }
        }
        Self {
            centers,
            inverse,
            shift,
        }
    }

    pub(crate) fn atoms(&self) -> usize {
        self.centers.len()
    }

    /// Fills `s` and returns the sum of the cell functions.
    fn cells(&self, point: [f64; 3], s: &mut Scratch) -> f64 {
        let n = self.centers.len();
        s.distance.clear();
        s.distance
            .extend(self.centers.iter().map(|c| distance(point, *c)));
        s.order.clear();
        s.order.extend(0..n);
        let distance = &s.distance;
        s.order
            .sort_unstable_by(|a, b| distance[*a].total_cmp(&distance[*b]));
        s.cell.clear();
        s.cell.resize(n, 0.0);
        for a in 0..n {
            let mut cell = 1.0;
            // The nearest atoms make the product small soonest.
            for &b in s.order.iter().filter(|b| **b != a) {
                cell *= smooth(self.border(a, b, &s.distance)).0;
                if cell < SMALLEST_SHARE {
                    cell = 0.0;
                    break;
                }
            }
            s.cell[a] = cell;
        }
        s.cell.iter().sum()
    }

    /// The part of a point that belongs to an atom.
    fn share(&self, point: [f64; 3], owner: usize, s: &mut Scratch) -> f64 {
        let sum = self.cells(point, s);
        s.cell[owner] / sum
    }

    /// Where a point lies between two atoms: -1 at `a`, and 1 at `b`.
    fn border(&self, a: usize, b: usize, distance: &[f64]) -> f64 {
        let pair = a * self.centers.len() + b;
        let mu = (distance[a] - distance[b]) * self.inverse[pair];
        mu + self.shift[pair] * (1.0 - mu * mu)
    }

    /// Derivative of the logarithm of the owner's share with respect to the position of each
    /// atom. The point moves with its owner.
    pub(crate) fn share_gradient(
        &self,
        point: [f64; 3],
        owner: usize,
        s: &mut Scratch,
        gradient: &mut [[f64; 3]],
    ) {
        gradient.fill([0.0; 3]);
        let n = self.centers.len();
        let sum = self.cells(point, s);
        if s.cell[owner] == 0.0 {
            return;
        }
        // From the point to an atom, with length 1.
        let direction = |a: usize| {
            let scale = if s.distance[a] > 0.0 {
                1.0 / s.distance[a]
            } else {
                0.0
            };
            [0, 1, 2].map(|k| scale * (self.centers[a][k] - point[k]))
        };
        for a in 0..n {
            let factor = f64::from(u8::from(a == owner)) - s.cell[a] / sum;
            if s.cell[a] == 0.0 || factor == 0.0 {
                continue;
            }
            let to_a = direction(a);
            for b in (0..n).filter(|b| *b != a) {
                let (value, slope) = smooth(self.border(a, b, &s.distance));
                if slope == 0.0 {
                    continue;
                }
                let pair = a * n + b;
                let inverse = self.inverse[pair];
                let mu = (s.distance[a] - s.distance[b]) * inverse;
                let factor = factor * slope / value * (1.0 - 2.0 * self.shift[pair] * mu) * inverse;
                let to_b = direction(b);
                for k in 0..3 {
                    let along = mu * inverse * (self.centers[a][k] - self.centers[b][k]);
                    gradient[a][k] += factor * (to_a[k] - along);
                    gradient[b][k] -= factor * (to_b[k] - along);
                }
            }
        }
        // Nothing changes when all atoms move together with the point.
        gradient[owner] = [0.0; 3];
        gradient[owner] = [0, 1, 2].map(|k| -gradient.iter().map(|g| g[k]).sum::<f64>());
    }
}

/// Becke's step from 1 to 0 in three rounds of smoothing, and its derivative.
fn smooth(x: f64) -> (f64, f64) {
    let (mut value, mut slope) = (x, 1.0);
    for _ in 0..3 {
        slope *= 1.5 * (1.0 - value * value);
        value *= 1.5 - 0.5 * value * value;
    }
    (0.5 * (1.0 - value), -0.5 * slope)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let square: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
    square.sqrt()
}

/// Size of an atom in bohr.
fn bragg_radius(element: Element) -> f64 {
    BRAGG[usize::from(element.z()) - 1] / BOHR_IN_ANGSTROM
}

/// Stretches the spheres around an atom.
fn radial_scale(element: Element) -> f64 {
    let scale = RADIAL_SCALE.get(usize::from(element.z()) - 1);
    scale.copied().unwrap_or(1.5)
}

/// Treutler and Ahlrichs' ξ for hydrogen to krypton, and values from PySCF for the rest.
#[rustfmt::skip]
const RADIAL_SCALE: [f64; 89] = [
    0.8, 0.9,
    1.8, 1.4, 1.3, 1.1, 0.9, 0.9, 0.9, 0.9,
    1.4, 1.3, 1.3, 1.2, 1.1, 1.0, 1.0, 1.0,
    1.5, 1.4, 1.3, 1.2, 1.2, 1.2, 1.2, 1.2, 1.2, 1.1, 1.1, 1.1, 1.1, 1.0, 0.9, 0.9, 0.9, 0.9,
    2.0, 1.7, 1.5, 1.5, 1.35, 1.35, 1.25, 1.2, 1.25, 1.3, 1.5, 1.5, 1.3, 1.2, 1.2, 1.15, 1.15, 1.15,
    2.5, 2.2, 2.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5,
    1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5, 1.5,
    2.5, 2.1, 3.685,
];

/// Bragg-Slater radii in ångström, in order of atomic number: J. C. Slater, J. Chem. Phys. 41,
/// 3199 (1964), with Becke's 0.35 for hydrogen. Elements without a measured value, among them
/// the noble gases, have the values PySCF uses.
#[rustfmt::skip]
const BRAGG: [f64; 118] = [
    0.35, 1.40,
    1.45, 1.05, 0.85, 0.70, 0.65, 0.60, 0.50, 1.50,
    1.80, 1.50, 1.25, 1.10, 1.00, 1.00, 1.00, 1.80,
    2.20, 1.80, 1.60, 1.40, 1.35, 1.40, 1.40, 1.40, 1.35, 1.35, 1.35, 1.35, 1.30, 1.25, 1.15, 1.15,
    1.15, 1.90,
    2.35, 2.00, 1.80, 1.55, 1.45, 1.45, 1.35, 1.30, 1.35, 1.40, 1.60, 1.55, 1.55, 1.45, 1.45, 1.40,
    1.40, 2.10,
    2.60, 2.15, 1.95, 1.85, 1.85, 1.85, 1.85, 1.85, 1.85, 1.80, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75,
    1.75, 1.55, 1.45, 1.35, 1.35, 1.30, 1.35, 1.35, 1.35, 1.50, 1.90, 1.80, 1.60, 1.90, 1.45, 2.10,
    1.80, 2.15, 1.95, 1.80, 1.80, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75,
    1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75, 1.75,
];
