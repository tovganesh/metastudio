//! What can be read off a finished calculation: dipole, charges, and fields for visualization.

use std::fmt::Write;

use faer::Mat;
use meta_basis::{AngularKind, BasisSet, n_cart, n_sph};
use meta_ints::{overlap, potential_at};
use meta_mol::Molecule;
use rayon::prelude::*;

use crate::dft::{Orbitals, Order, Values};
use crate::orth::trace_of_product;
use crate::{ScfError, ScfResult};

/// Points evaluated at once; they are neighbours on a line.
const BLOCK: usize = 32;
/// Largest grid, 4 GB of values.
const MOST_POINTS: usize = 500_000_000;
/// The potential is infinite at a nucleus. Closer than this, in bohr, it no longer grows.
const NEAREST: f64 = 1e-4;

/// Dipole moment in atomic units (1 is 2.541746 debye), pointing from negative to positive.
///
/// That of an ion depends on the origin, which is the center of the nuclear charges.
///
/// # Panics
/// If the result is of a calculation with another basis set.
pub fn dipole(m: &Molecule, b: &BasisSet, r: &ScfResult) -> [f64; 3] {
    let density = total_density(b, r);
    let charge = |atom: &meta_mol::Atom| f64::from(atom.element.z());
    let all: f64 = m.atoms().iter().map(charge).sum();
    let center = [0, 1, 2].map(|k| {
        let moments = m.atoms().iter().map(|atom| charge(atom) * atom.position[k]);
        moments.sum::<f64>() / all
    });
    // From that center, the nuclei have no moment.
    meta_ints::dipole(b, center).map(|x| -trace_of_product(density.as_ref(), x.as_ref()))
}

/// Mulliken's charge of each atom.
///
/// # Panics
/// If the result is of a calculation with another basis set.
pub fn mulliken_charges(m: &Molecule, b: &BasisSet, r: &ScfResult) -> Vec<f64> {
    let (density, overlap) = (total_density(b, r), overlap(b));
    let mut charges: Vec<f64> = m.atoms().iter().map(|a| f64::from(a.element.z())).collect();
    for shell in b.shells() {
        let size = match b.kind() {
            AngularKind::Cartesian => n_cart(shell.l),
            AngularKind::Spherical => n_sph(shell.l),
        };
        for i in shell.offset..shell.offset + size {
            for j in 0..b.len() {
                charges[shell.atom] -= density[(i, j)] * overlap[(j, i)];
            }
        }
    }
    charges
}

/// Evenly spaced points in a box along the axes, in bohr.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubeGrid {
    /// The first point.
    pub origin: [f64; 3],
    pub step: [f64; 3],
    /// Points along each axis.
    pub counts: [usize; 3],
}

impl CubeGrid {
    /// Reaches at least `margin` beyond every atom.
    pub fn around(m: &Molecule, spacing: f64, margin: f64) -> Self {
        let bound = |k: usize, pick: fn(f64, f64) -> f64| {
            let positions = m.atoms().iter().map(|atom| atom.position[k]);
            positions.reduce(pick).unwrap_or(0.0)
        };
        let low = [0, 1, 2].map(|k| bound(k, f64::min) - margin);
        let high = [0, 1, 2].map(|k| bound(k, f64::max) + margin);
        Self {
            origin: low,
            step: [spacing; 3],
            // An unusable spacing or margin gives a count that `evaluate_field` refuses.
            counts: [0, 1, 2].map(|k| (((high[k] - low[k]) / spacing).ceil() + 1.0) as usize),
        }
    }

    fn len(&self) -> Option<usize> {
        let [x, y, z] = self.counts;
        x.checked_mul(y)?.checked_mul(z)
    }

    fn check(&self) -> Result<(), ScfError> {
        let usable = self.origin.iter().all(|x| x.is_finite())
            && self.step.iter().all(|x| x.is_finite() && *x > 0.0)
            && self.len().is_some_and(|n| (1..=MOST_POINTS).contains(&n));
        if usable {
            return Ok(());
        }
        Err(ScfError::Unsupported {
            what: format!(
                "a grid of {:?} points with steps of {:?} bohr cannot be used; it needs a \
                 positive spacing and between 1 and {MOST_POINTS} points",
                self.counts, self.step
            ),
        })
    }

    fn point(&self, x: usize, y: usize, z: usize) -> [f64; 3] {
        let place = [x, y, z];
        [0, 1, 2].map(|k| self.origin[k] + place[k] as f64 * self.step[k])
    }
}

/// What to compute at each point of a grid, in atomic units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// One orbital. Spin 0 is alpha, or both if restricted; 1 is beta. Orbitals count from 0,
    /// the lowest in energy.
    Orbital { spin: usize, index: usize },
    /// Electrons of both spins per volume.
    Density,
    /// Electrostatic potential of the nuclei and electrons.
    Potential,
}

/// Values at each point, with z changing fastest and x slowest.
pub fn evaluate_field(
    m: &Molecule,
    b: &BasisSet,
    r: &ScfResult,
    field: Field,
    grid: &CubeGrid,
) -> Result<Vec<f64>, ScfError> {
    grid.check()?;
    if r.spins.iter().any(|spin| spin.density.nrows() != b.len()) {
        return Err(ScfError::Unsupported {
            what: "the result is of a calculation with another basis set".to_string(),
        });
    }
    match field {
        Field::Orbital { spin, index } => {
            let state = r.spins.get(spin);
            let available = state.map_or(0, |state| state.coefficients.ncols());
            let Some(state) = state.filter(|_| index < available) else {
                return Err(ScfError::NoSuchOrbital {
                    spin,
                    index,
                    available,
                });
            };
            let orbital = state.coefficients.col(index);
            Ok(on_grid(b, grid, |functions, values, out| {
                for (&function, column) in functions.iter().zip(values.chunks(out.len())) {
                    for (sum, value) in out.iter_mut().zip(column) {
                        *sum += orbital[function] * value;
                    }
                }
            }))
        }
        Field::Density => {
            let density = total_density(b, r);
            Ok(on_grid(b, grid, |functions, values, out| {
                let n = out.len();
                let mut product = vec![0.0; n];
                for (&i, column) in functions.iter().zip(values.chunks(n)) {
                    product.fill(0.0);
                    for (&j, other) in functions.iter().zip(values.chunks(n)) {
                        let element = density[(i, j)];
                        for (sum, value) in product.iter_mut().zip(other) {
                            *sum += element * value;
                        }
                    }
                    for ((sum, value), product) in out.iter_mut().zip(column).zip(&product) {
                        *sum += value * product;
                    }
                }
            }))
        }
        Field::Potential => {
            let [nx, ny, nz] = grid.counts;
            let points: Vec<[f64; 3]> = (0..nx * ny * nz)
                .map(|i| grid.point(i / (ny * nz), i / nz % ny, i % nz))
                .collect();
            let mut potential = potential_at(b, total_density(b, r).as_ref(), &points);
            for (value, point) in potential.iter_mut().zip(&points) {
                for atom in m.atoms() {
                    let square: f64 = (0..3).map(|k| (point[k] - atom.position[k]).powi(2)).sum();
                    *value += f64::from(atom.element.z()) / square.sqrt().max(NEAREST);
                }
            }
            Ok(potential)
        }
    }
}

/// Evaluates the basis functions a block of points at a time. `add` gets the functions that
/// matter there and their values, one column of points for each, and adds to the result.
fn on_grid(
    b: &BasisSet,
    grid: &CubeGrid,
    add: impl Fn(&[usize], &[f64], &mut [f64]) + Sync,
) -> Vec<f64> {
    let [nx, ny, nz] = grid.counts;
    let orbitals = Orbitals::new(b);
    let mut all = vec![0.0; nx * ny * nz];
    all.par_chunks_mut(nz)
        .enumerate()
        .for_each_init(Values::default, |values, (line, out)| {
            for (block, out) in out.chunks_mut(BLOCK).enumerate() {
                let points: Vec<[f64; 3]> = (0..out.len())
                    .map(|z| grid.point(line / ny, line % ny, block * BLOCK + z))
                    .collect();
                let shells = orbitals.near(points[0], points[points.len() - 1]);
                orbitals.evaluate(&points, &shells, Order::Value, values);
                let functions: Vec<usize> = shells
                    .iter()
                    .flat_map(|&shell| {
                        let first = orbitals.shells()[shell].offset;
                        first..first + orbitals.size(shell)
                    })
                    .collect();
                add(&functions, &values.components[0], out);
            }
        });
    all
}

fn total_density(b: &BasisSet, r: &ScfResult) -> Mat<f64> {
    let fits = r.spins.iter().all(|spin| spin.density.nrows() == b.len());
    assert!(
        fits,
        "the result is of a calculation with another basis set"
    );
    let mut total = r.spins[0].density.clone();
    for spin in &r.spins[1..] {
        total += &spin.density;
    }
    total
}

/// Writes a Gaussian cube file, in bohr. Line breaks in the title become spaces.
///
/// # Panics
/// If there is not one value for each point.
pub fn write_cube(m: &Molecule, grid: &CubeGrid, values: &[f64], title: &str) -> String {
    assert_eq!(
        Some(values.len()),
        grid.len(),
        "there must be one value for each point"
    );
    let title = title.replace(['\r', '\n'], " ");
    let mut text = format!("{title}\nMeTA Studio, atomic units, z changes fastest\n");
    let mut line = |count: usize, numbers: &[f64]| {
        write!(text, "{count:5}").expect("writing to a String cannot fail");
        for x in numbers {
            write!(text, "{x:12.6}").expect("writing to a String cannot fail");
        }
        text.push('\n');
    };
    line(m.atoms().len(), &grid.origin);
    for k in 0..3 {
        let mut step = [0.0; 3];
        step[k] = grid.step[k];
        line(grid.counts[k], &step);
    }
    for atom in m.atoms() {
        let z = atom.element.z();
        let [x, y, w] = atom.position;
        line(usize::from(z), &[f64::from(z), x, y, w]);
    }
    for row in values.chunks(grid.counts[2].max(1)) {
        for six in row.chunks(6) {
            for &value in six {
                text.push_str(&scientific(value));
            }
            text.push('\n');
        }
    }
    text
}

/// 13 characters with a signed exponent of two digits, as Fortran writes it.
fn scientific(value: f64) -> String {
    let value = if value.abs() < 1e-99 { 0.0 } else { value };
    let text = format!("{value:.5E}");
    let (digits, exponent) = text.split_once('E').unwrap_or((&text, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{:>13}", format!("{digits}E{sign}{:02}", exponent.abs()))
}
