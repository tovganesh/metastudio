//! The fast one-electron integrals against the slow, independent ones.

use approx::{assert_abs_diff_eq, assert_relative_eq};
use faer::Mat;
use meta_basis::AngularKind::{Cartesian, Spherical};
use meta_basis::{AngularKind, BasisSet, Shell, cart_scale, n_cart, n_sph};
use meta_ints::{dipole, kinetic, nuclear, oracle, overlap, potential_at};
use meta_mol::{Atom, Element, Molecule};

/// A small fixed sequence of numbers from 0 to 1.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    /// A normalized shell with exponents from 0.1 to 50 and one to three primitives.
    fn shell(&mut self, l: u8, center: [f64; 3]) -> Shell {
        let primitives = 1 + (3.0 * self.next()) as usize;
        let mut shell = Shell {
            atom: 0,
            l,
            center,
            exps: (0..primitives)
                .map(|_| 0.1 * 500_f64.powf(self.next()))
                .collect(),
            coefs: (0..primitives).map(|_| self.between(0.2, 1.0)).collect(),
            offset: 0,
        };
        let norm = oracle::overlap(&shell, &shell, Cartesian)[0].sqrt();
        shell.coefs.iter_mut().for_each(|c| *c /= norm);
        shell
    }

    fn symmetric(&mut self, n: usize) -> Mat<f64> {
        let mut matrix = Mat::zeros(n, n);
        for i in 0..n {
            for j in 0..=i {
                let value = self.between(-1.0, 1.0);
                matrix[(i, j)] = value;
                matrix[(j, i)] = value;
            }
        }
        matrix
    }
}

fn water() -> Molecule {
    let atom = |symbol, position| Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position,
    };
    let atoms = vec![
        atom("O", [0.0, -0.143225816552, 0.0]),
        atom("H", [1.638036840407, 1.136548822547, 0.0]),
        atom("H", [-1.638036840407, 1.136548822547, 0.0]),
    ];
    Molecule::new(atoms, 0, 1).unwrap()
}

fn charges(molecule: &Molecule) -> Vec<(f64, [f64; 3])> {
    let atoms = molecule.atoms().iter();
    atoms
        .map(|a| (f64::from(a.element.z()), a.position))
        .collect()
}

/// Four shells of each l from s to g on four centers, one of them a nucleus of `water`. Every
/// pair of l values then meets on the same center, on near ones and on distant ones.
fn shells() -> Vec<Shell> {
    let mut random = Random(5);
    let centers = [
        [0.0, -0.143225816552, 0.0],
        [0.6, 0.4, -0.5],
        [-0.9, 1.2, 0.8],
        [2.5, -3.0, 1.5],
    ];
    (0..=4)
        .flat_map(|l| centers.map(|center| random.shell(l, center)))
        .collect()
}

fn size(l: u8, kind: AngularKind) -> usize {
    match kind {
        Cartesian => n_cart(l),
        Spherical => n_sph(l),
    }
}

/// Compares every block of a matrix with a block from the slow code.
fn compare(
    name: &str,
    matrix: &Mat<f64>,
    basis: &BasisSet,
    slow: impl Fn(&Shell, &Shell) -> Vec<f64>,
) {
    assert_eq!((matrix.nrows(), matrix.ncols()), (basis.len(), basis.len()));
    for a in basis.shells() {
        for b in basis.shells() {
            let width = size(b.l, basis.kind());
            for (n, expected) in slow(a, b).into_iter().enumerate() {
                let value = matrix[(a.offset + n / width, b.offset + n % width)];
                // Absolute up to 1; tight kinetic and nuclear integrals reach several hundred.
                let error = (value - expected).abs() / expected.abs().max(1.0);
                assert!(
                    error <= 1e-12,
                    "{name}, l = {} and {}, {:?}, element {n}: {value} and {expected}",
                    a.l,
                    b.l,
                    basis.kind()
                );
            }
        }
    }
}

#[test]
fn overlap_and_kinetic_match_the_slow_code() {
    for kind in [Cartesian, Spherical] {
        let basis = BasisSet::from_shells(shells(), kind);
        compare("overlap", &overlap(&basis), &basis, |a, b| {
            oracle::overlap(a, b, kind)
        });
        compare("kinetic", &kinetic(&basis), &basis, |a, b| {
            oracle::kinetic(a, b, kind)
        });
    }
}

#[test]
fn nuclear_attraction_matches_the_slow_code() {
    let molecule = water();
    let charges = charges(&molecule);
    for kind in [Cartesian, Spherical] {
        let basis = BasisSet::from_shells(shells(), kind);
        compare("nuclear", &nuclear(&basis, &molecule), &basis, |a, b| {
            oracle::nuclear(a, b, kind, &charges)
        });
    }
}

#[test]
fn functions_have_unit_overlap_with_themselves() {
    for name in ["6-31G*", "cc-pVTZ"] {
        let basis = BasisSet::load(name, &water(), None).unwrap();
        let overlap = overlap(&basis);
        for i in 0..basis.len() {
            assert_abs_diff_eq!(overlap[(i, i)], 1.0, epsilon = 1e-12);
        }
    }
}

#[test]
fn matrices_are_symmetric() {
    let molecule = water();
    let basis = BasisSet::load("cc-pVTZ", &molecule, None).unwrap();
    let mut matrices = vec![overlap(&basis), kinetic(&basis), nuclear(&basis, &molecule)];
    matrices.extend(dipole(&basis, [0.3, 0.1, -0.2]));
    for matrix in matrices {
        for i in 0..basis.len() {
            for j in 0..i {
                assert_eq!(matrix[(i, j)], matrix[(j, i)]);
            }
        }
    }
}

#[test]
fn dipole_raises_the_first_function() {
    // (x - A) times xⁱ on A is xⁱ⁺¹ on A, so with the origin at A the dipole integral is an
    // overlap with the next shell up, which the slow code gives.
    let index = |[_, y, z]: [usize; 3]| (y + z) * (y + z + 1) / 2 + z;
    let shells = shells();
    let basis = BasisSet::from_shells(shells.clone(), Cartesian);
    for (a, b) in [(0, 5), (4, 9), (5, 14), (9, 9), (10, 6), (13, 18), (15, 8)] {
        let (a, b) = (&basis.shells()[a], &basis.shells()[b]);
        let raised = Shell {
            l: a.l + 1,
            ..a.clone()
        };
        let overlap = oracle::overlap(&raised, b, Cartesian);
        let dipole = dipole(&basis, a.center);
        let l = usize::from(a.l);
        for x in 0..=l {
            for y in 0..=l - x {
                let power = [x, y, l - x - y];
                for axis in 0..3 {
                    let mut up = power;
                    up[axis] += 1;
                    let scale = cart_scale(a.l)[index(power)] / cart_scale(raised.l)[index(up)];
                    for j in 0..n_cart(b.l) {
                        let expected = overlap[index(up) * n_cart(b.l) + j] * scale;
                        let value = dipole[axis][(a.offset + index(power), b.offset + j)];
                        assert_abs_diff_eq!(value, expected, epsilon = 1e-12);
                    }
                }
            }
        }
    }
}

#[test]
fn dipole_follows_its_origin() {
    for kind in [Cartesian, Spherical] {
        let basis = BasisSet::from_shells(shells(), kind);
        let overlap = overlap(&basis);
        let shift = [0.7, -1.3, 2.1];
        let (here, there) = (dipole(&basis, [0.0; 3]), dipole(&basis, shift));
        for axis in 0..3 {
            for i in 0..basis.len() {
                for j in 0..basis.len() {
                    let expected = here[axis][(i, j)] - shift[axis] * overlap[(i, j)];
                    assert_abs_diff_eq!(there[axis][(i, j)], expected, epsilon = 1e-12);
                }
            }
        }
    }
}

#[test]
fn potential_is_the_density_seen_by_a_unit_charge() {
    // Far away, close by, and exactly on a nucleus.
    let points = [
        [9.0, 4.0, -7.0],
        [0.4, 0.8, 0.9],
        [0.0, -0.143225816552, 0.0],
    ];
    for kind in [Cartesian, Spherical] {
        let basis = BasisSet::from_shells(shells(), kind);
        let density = Random(8).symmetric(basis.len());
        let potential = potential_at(&basis, density.as_ref(), &points);
        assert_eq!(potential.len(), points.len());
        for (value, point) in potential.into_iter().zip(points) {
            let mut expected = 0.0;
            for a in basis.shells() {
                for b in basis.shells() {
                    let width = size(b.l, kind);
                    let block = oracle::nuclear(a, b, kind, &[(1.0, point)]);
                    for (n, integral) in block.into_iter().enumerate() {
                        let element = (a.offset + n / width, b.offset + n % width);
                        expected += density[element] * integral;
                    }
                }
            }
            assert_relative_eq!(value, expected, epsilon = 1e-10, max_relative = 1e-12);
        }
    }
}

#[test]
fn electrons_repel_an_electron_and_attract_a_proton() {
    // One electron in a 1s function, seen from far away: potential -1/r.
    let hydrogen = Molecule::new(vec![water().atoms()[1]], 0, 2).unwrap();
    let basis = BasisSet::load("STO-3G", &hydrogen, None).unwrap();
    let density = Mat::from_fn(1, 1, |_, _| 1.0);
    let mut point = hydrogen.atoms()[0].position;
    point[2] += 50.0;
    let potential = potential_at(&basis, density.as_ref(), &[point]);
    assert_abs_diff_eq!(potential[0], -1.0 / 50.0, epsilon = 1e-10);
}

#[test]
fn moving_the_molecule_changes_nothing() {
    let molecule = water();
    let positions: Vec<[f64; 3]> = molecule
        .atoms()
        .iter()
        .map(|a| {
            [
                a.position[0] + 3.0,
                a.position[1] - 2.0,
                a.position[2] + 5.0,
            ]
        })
        .collect();
    let moved = molecule.with_positions(&positions).unwrap();
    let basis = BasisSet::load("cc-pVTZ", &molecule, None).unwrap();
    let moved_basis = basis.at(&moved);
    for (before, after) in [
        (overlap(&basis), overlap(&moved_basis)),
        (kinetic(&basis), kinetic(&moved_basis)),
        (nuclear(&basis, &molecule), nuclear(&moved_basis, &moved)),
    ] {
        for i in 0..basis.len() {
            for j in 0..basis.len() {
                assert_abs_diff_eq!(before[(i, j)], after[(i, j)], epsilon = 1e-11);
            }
        }
    }
}
