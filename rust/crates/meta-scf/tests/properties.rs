//! Dipoles, charges, and fields on a grid.

mod common;

use approx::assert_abs_diff_eq;
use common::{molecule, water};
use meta_basis::BasisSet;
use meta_mol::Molecule;
use meta_scf::{
    CubeGrid, Field, Reference, ScfError, ScfOptions, ScfResult, dipole, evaluate_field,
    mulliken_charges, run_hf, write_cube,
};

const DEBYE: f64 = 2.541746;

fn solve(m: &Molecule, basis: &str) -> (BasisSet, ScfResult) {
    let b = BasisSet::load(basis, m, None).unwrap();
    let reference = if m.multiplicity() == 1 {
        Reference::Restricted
    } else {
        Reference::Unrestricted
    };
    let r = run_hf(m, &b, reference, &ScfOptions::default(), None).unwrap();
    (b, r)
}

fn hydroxide() -> Molecule {
    molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.0, 1.8217])], -1, 1)
}

fn hydroxyl() -> Molecule {
    molecule(&[("O", [0.0; 3]), ("H", [0.0, 0.0, 1.8331])], 0, 2)
}

/// A grid of one point.
fn point(origin: [f64; 3]) -> CubeGrid {
    CubeGrid {
        origin,
        step: [0.1; 3],
        counts: [1; 3],
    }
}

#[test]
fn water_dipole_and_charges() {
    let m = water();
    let (b, r) = solve(&m, "STO-3G");
    let [x, y, z] = dipole(&m, &b, &r);
    // It points from the oxygen to the hydrogens.
    assert_abs_diff_eq!(y * DEBYE, 1.533998, epsilon = 1e-4);
    assert_abs_diff_eq!(x, 0.0, epsilon = 1e-6);
    assert_abs_diff_eq!(z, 0.0, epsilon = 1e-6);
    let charges = mulliken_charges(&m, &b, &r);
    for (charge, expected) in charges.iter().zip([-0.253146, 0.126573, 0.126573]) {
        assert_abs_diff_eq!(*charge, expected, epsilon = 1e-5);
    }
}

#[test]
fn charges_add_up() {
    for (m, total) in [(water(), 0.0), (hydroxide(), -1.0), (hydroxyl(), 0.0)] {
        let (b, r) = solve(&m, "6-31G*");
        let sum: f64 = mulliken_charges(&m, &b, &r).iter().sum();
        assert_abs_diff_eq!(sum, total, epsilon = 1e-9);
    }
}

#[test]
fn dipole_of_an_ion_moves_with_it() {
    let m = hydroxide();
    let (b, r) = solve(&m, "STO-3G");
    let here = dipole(&m, &b, &r);
    let moved = m
        .with_positions(&[[5.0, -3.0, 2.0], [5.0, -3.0, 3.8217]])
        .unwrap();
    let (b, r) = solve(&moved, "STO-3G");
    let there = dipole(&moved, &b, &r);
    for k in 0..3 {
        assert_abs_diff_eq!(here[k], there[k], epsilon = 1e-6);
    }
}

#[test]
fn density_is_the_sum_of_the_orbitals() {
    for (m, electrons) in [(water(), 2.0), (hydroxyl(), 1.0)] {
        let (b, r) = solve(&m, "6-31G*");
        let grid = CubeGrid {
            origin: [-1.1, -1.3, -0.4],
            step: [0.7, 0.5, 0.3],
            counts: [4, 5, 70],
        };
        let field = |field| evaluate_field(&m, &b, &r, field, &grid).unwrap();
        let density = field(Field::Density);
        assert_eq!(density.len(), 4 * 5 * 70);
        let mut sum = vec![0.0; density.len()];
        for (spin, state) in r.spins.iter().enumerate() {
            for index in 0..state.occupied {
                for (sum, value) in sum.iter_mut().zip(field(Field::Orbital { spin, index })) {
                    *sum += electrons * value * value;
                }
            }
        }
        // The orbitals are one step ahead of the density, by about the convergence threshold.
        for (density, sum) in density.iter().zip(&sum) {
            assert_abs_diff_eq!(*density, *sum, epsilon = 1e-6);
        }
        assert!(density.iter().any(|x| *x > 0.1));
    }
}

/// The last index changes fastest, as cube files need.
#[test]
fn values_are_in_order() {
    let m = water();
    let (b, r) = solve(&m, "STO-3G");
    let grid = CubeGrid {
        origin: [-1.0, -0.8, 0.3],
        step: [0.5, 0.4, 0.02],
        counts: [3, 4, 50],
    };
    let orbital = Field::Orbital { spin: 0, index: 1 };
    for field in [orbital, Field::Density, Field::Potential] {
        let all = evaluate_field(&m, &b, &r, field, &grid).unwrap();
        // Points of a line are computed in blocks, so look at one of the first and of the last.
        for (z, height) in [(1, 0.32), (47, 1.24)] {
            let single = point([0.0, 0.4, height]);
            let one = evaluate_field(&m, &b, &r, field, &single).unwrap();
            assert_abs_diff_eq!(all[2 * 200 + 3 * 50 + z], one[0], epsilon = 1e-10);
        }
    }
}

#[test]
#[ignore = "slow"]
fn density_integrates_to_ten() {
    let m = water();
    let (b, r) = solve(&m, "6-31G*");
    let grid = CubeGrid::around(&m, 0.1, 6.0);
    let density = evaluate_field(&m, &b, &r, Field::Density, &grid).unwrap();
    let volume: f64 = grid.step.iter().product();
    let electrons = density.iter().sum::<f64>() * volume;
    assert_abs_diff_eq!(electrons, 10.0, epsilon = 0.05);
}

#[test]
fn potential_of_an_ion_far_away() {
    let m = hydroxide();
    let (b, r) = solve(&m, "6-31++G**");
    for distance in [30.0, 60.0] {
        let grid = point([distance, 0.0, 0.0]);
        let potential = evaluate_field(&m, &b, &r, Field::Potential, &grid).unwrap()[0];
        assert_abs_diff_eq!(potential * distance, -1.0, epsilon = 0.01);
    }
}

#[test]
fn potential_at_a_nucleus_is_finite() {
    let m = water();
    let (b, r) = solve(&m, "STO-3G");
    let grid = point(m.atoms()[0].position);
    let potential = evaluate_field(&m, &b, &r, Field::Potential, &grid).unwrap()[0];
    assert!(potential.is_finite() && potential > 1e3, "{potential}");
}

#[test]
fn missing_orbitals_are_refused() {
    let m = water();
    let (b, r) = solve(&m, "STO-3G");
    for (spin, index, available) in [(0, 7, 7), (1, 0, 0)] {
        let field = Field::Orbital { spin, index };
        assert_eq!(
            evaluate_field(&m, &b, &r, field, &point([0.0; 3])),
            Err(ScfError::NoSuchOrbital {
                spin,
                index,
                available
            })
        );
    }
}

#[test]
fn unusable_input_is_refused() {
    let m = water();
    let (b, r) = solve(&m, "STO-3G");
    let refused = |b: &BasisSet, grid: CubeGrid| {
        let result = evaluate_field(&m, b, &r, Field::Density, &grid);
        assert!(
            matches!(result, Err(ScfError::Unsupported { .. })),
            "{grid:?}"
        );
    };
    for spacing in [0.0, -0.1, f64::NAN, 1e-9] {
        refused(&b, CubeGrid::around(&m, spacing, 4.0));
    }
    refused(&b, CubeGrid::around(&m, 0.2, f64::INFINITY));
    refused(&b, CubeGrid::around(&m, 0.2, -50.0));
    let other = BasisSet::load("6-31G*", &m, None).unwrap();
    refused(&other, point([0.0; 3]));
}

#[test]
fn grid_surrounds_the_molecule() {
    let m = water();
    let grid = CubeGrid::around(&m, 0.25, 4.0);
    assert_eq!(grid.step, [0.25; 3]);
    for atom in m.atoms() {
        for k in 0..3 {
            let last = grid.origin[k] + grid.step[k] * (grid.counts[k] - 1) as f64;
            assert!(grid.origin[k] <= atom.position[k] - 4.0 + 1e-12);
            assert!(last >= atom.position[k] + 4.0 - 1e-12);
            assert!(last <= 1.7 + 4.0 + 0.5);
        }
    }
}

#[test]
fn cube_file() {
    let m = water();
    let grid = CubeGrid {
        origin: [-1.0, 0.5, 2.0],
        step: [0.1, 0.2, 0.3],
        counts: [1, 2, 7],
    };
    let mut values = vec![0.0; 14];
    values[0] = -1.5;
    values[6] = 12345.678;
    values[7] = 2.5e-7;
    values[8] = 1e-150;
    let text = write_cube(&m, &grid, &values, "Water\ndensity");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Water density");
    assert_eq!(lines[2], "    3   -1.000000    0.500000    2.000000");
    assert_eq!(lines[3], "    1    0.100000    0.000000    0.000000");
    assert_eq!(lines[4], "    2    0.000000    0.200000    0.000000");
    assert_eq!(lines[5], "    7    0.000000    0.000000    0.300000");
    assert_eq!(
        lines[6],
        "    8    8.000000    0.000000   -0.143226    0.000000"
    );
    assert_eq!(
        lines[7],
        "    1    1.000000    1.638037    1.136549    0.000000"
    );
    // Six numbers on a line, and a new line for each row along z.
    assert_eq!(
        lines[9],
        " -1.50000E+00  0.00000E+00  0.00000E+00  0.00000E+00  0.00000E+00  0.00000E+00"
    );
    assert_eq!(lines[10], "  1.23457E+04");
    assert!(lines[11].starts_with("  2.50000E-07  0.00000E+00"));
    assert_eq!(lines.len(), 13);
}
