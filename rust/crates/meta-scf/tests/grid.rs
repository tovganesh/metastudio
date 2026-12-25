mod common;

use std::f64::consts::PI;

use common::{WATER, grid_fixture, molecule, water};
use meta_mol::Molecule;
use meta_scf::{Grid, GridSpec, ScfError};

const UNPRUNED: GridSpec = GridSpec {
    prune: false,
    ..GridSpec::DEFAULT
};

fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum()
}

fn integral(grid: &Grid, f: impl Fn([f64; 3]) -> f64) -> f64 {
    let pairs = grid.points.iter().zip(&grid.weights);
    pairs.map(|(p, w)| w * f(*p)).sum()
}

fn moved(m: &Molecule, atom: usize, axis: usize, by: f64) -> Molecule {
    let mut positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    positions[atom][axis] += by;
    m.with_positions(&positions).unwrap()
}

#[test]
fn gaussians_integrate_to_one() {
    let m = water();
    for spec in [GridSpec::DEFAULT, UNPRUNED, GridSpec::FINE] {
        let grid = Grid::new(&m, spec).unwrap();
        for atom in m.atoms() {
            for alpha in [0.3_f64, 1.0] {
                let norm = (alpha / PI).powf(1.5);
                let sum = integral(&grid, |p| {
                    norm * (-alpha * distance_squared(p, atom.position)).exp()
                });
                assert!((sum - 1.0).abs() < 1e-6, "{spec:?} {alpha}: {sum}");
            }
        }
    }
}

/// The same recipe as in PySCF, so each atom's part of an integral agrees, not only the sum.
#[test]
fn grid_equals_reference() {
    let reference = grid_fixture("grid_water.json");
    let reference = Grid::from_points(reference.points, reference.weights, reference.owner);
    let grid = Grid::new(&water(), UNPRUNED).unwrap();
    assert_eq!(grid.points.len(), reference.points.len());
    let functions: [fn([f64; 3]) -> f64; 4] = [
        |p| (-distance_squared(p, [0.3, -0.2, 0.5])).exp(),
        |p| (-0.2 * distance_squared(p, [1.6, 1.1, 0.0])).exp(),
        |p| p[0] * p[1] * (-0.5 * distance_squared(p, [0.0; 3])).exp(),
        |p| (-8.0 * distance_squared(p, [0.0, -0.1, 0.0])).exp(),
    ];
    for f in functions {
        for atom in 0..3 {
            let part = |grid: &Grid| {
                let points = grid.points.iter().zip(&grid.weights).zip(&grid.owner);
                let own = points.filter(|(_, owner)| **owner == atom);
                own.map(|((p, w), _)| w * f(*p)).sum::<f64>()
            };
            let (ours, theirs) = (part(&grid), part(&reference));
            assert!((ours - theirs).abs() < 1e-11, "{ours} {theirs}");
        }
    }
}

#[test]
fn pruning_removes_points() {
    let len = |spec| Grid::new(&water(), spec).unwrap().points.len();
    assert!(len(GridSpec::DEFAULT) < len(UNPRUNED) * 3 / 4);
}

#[test]
fn unknown_angular_grid_is_refused() {
    let spec = GridSpec {
        angular: 300,
        ..GridSpec::DEFAULT
    };
    let error = Grid::new(&water(), spec).unwrap_err();
    assert_eq!(
        error,
        ScfError::UnsupportedGrid {
            angular: 300,
            available: &[14, 50, 302, 590]
        }
    );
    let text = error.to_string();
    assert!(text.contains("300") && text.contains("14, 50, 302, 590"));
}

#[test]
fn empty_grid_is_refused() {
    let spec = GridSpec {
        radial: 0,
        ..GridSpec::DEFAULT
    };
    let error = Grid::new(&water(), spec).unwrap_err();
    assert!(matches!(error, ScfError::Unsupported { .. }));
}

#[test]
fn weight_gradient_matches_finite_differences() {
    // Few enough points that no weight is small enough to be left out. Not symmetric.
    let mut atoms = WATER.to_vec();
    atoms[1].1[2] = 0.4;
    atoms.push(("Li", [0.5, -2.0, 3.0]));
    let m = molecule(&atoms, 0, 2);
    let spec = GridSpec {
        radial: 12,
        angular: 50,
        prune: false,
    };
    let grid = Grid::new(&m, spec).unwrap();
    let all = grid.weight_gradient(&m, 0..grid.points.len());
    assert_eq!(all.len(), m.atoms().len());
    let step = 1e-4;
    for atom in 0..m.atoms().len() {
        assert_eq!(all[atom].len(), grid.points.len());
        for axis in 0..3 {
            let up = Grid::new(&moved(&m, atom, axis, step), spec).unwrap();
            let down = Grid::new(&moved(&m, atom, axis, -step), spec).unwrap();
            assert_eq!(up.points.len(), grid.points.len());
            assert_eq!(down.points.len(), grid.points.len());
            for (point, gradient) in all[atom].iter().enumerate() {
                let difference = (up.weights[point] - down.weights[point]) / (2.0 * step);
                let error = (gradient[axis] - difference).abs();
                // Weights far from the atoms are large.
                let size = grid.weights[point].abs().max(1.0);
                assert!(
                    error < 1e-6 * size,
                    "atom {atom} axis {axis} point {point}: {} {difference}",
                    gradient[axis]
                );
            }
        }
    }
    // A part of the grid gives the same numbers.
    let part = grid.weight_gradient(&m, 700..720);
    for (part, all) in part.iter().zip(&all) {
        assert_eq!(part[..], all[700..720]);
    }
}

#[test]
fn single_atom_has_no_weight_gradient() {
    let m = molecule(&[("Ne", [0.1, 0.2, 0.3])], 0, 1);
    let grid = Grid::new(&m, GridSpec::DEFAULT).unwrap();
    let gradient = grid.weight_gradient(&m, 0..grid.points.len());
    assert!(gradient.iter().flatten().flatten().all(|x| *x == 0.0));
}
