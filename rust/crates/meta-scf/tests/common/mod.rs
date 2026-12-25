//! Shared by the tests; not every test file uses all of it.
#![allow(dead_code)]

use faer::Mat;
use meta_basis::{AngularKind, BasisSet};
use meta_mol::{Atom, Element, Molecule};
use meta_scf::Functional;

pub fn molecule(atoms: &[(&str, [f64; 3])], charge: i32, multiplicity: u32) -> Molecule {
    let atoms = atoms
        .iter()
        .map(|&(symbol, position)| Atom {
            element: Element::from_symbol(symbol).unwrap(),
            position,
        })
        .collect();
    Molecule::new(atoms, charge, multiplicity).unwrap()
}

pub const WATER: [(&str, [f64; 3]); 3] = [
    ("O", [0.0, -0.143225816552, 0.0]),
    ("H", [1.638036840407, 1.136548822547, 0.0]),
    ("H", [-1.638036840407, 1.136548822547, 0.0]),
];

pub fn water() -> Molecule {
    molecule(&WATER, 0, 1)
}

/// Turned so that nothing lies along an axis.
pub fn rotated(m: &Molecule) -> Molecule {
    let ((s, c), (t, d)) = (0.7_f64.sin_cos(), 0.4_f64.sin_cos());
    let turn = |[x, y, z]: [f64; 3]| {
        let (x, y) = (c * x - s * y, s * x + c * y);
        [x, d * y - t * z, t * y + d * z]
    };
    let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| turn(a.position)).collect();
    m.with_positions(&positions).unwrap()
}

/// A symmetric matrix with elements from -1 to 1, the same one for the same seed.
pub fn random_symmetric(n: usize, seed: u64) -> Mat<f64> {
    let mut state = seed;
    let mut matrix = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..=i {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let value = (state >> 11) as f64 / (1_u64 << 52) as f64 - 1.0;
            matrix[(i, j)] = value;
            matrix[(j, i)] = value;
        }
    }
    matrix
}

pub fn largest_difference(a: &Mat<f64>, b: &Mat<f64>) -> f64 {
    assert_eq!((a.nrows(), a.ncols()), (b.nrows(), b.ncols()));
    let mut largest = 0.0;
    for j in 0..a.ncols() {
        for i in 0..a.nrows() {
            let difference = (a[(i, j)] - b[(i, j)]).abs();
            // f64::max would drop a NaN.
            assert!(!difference.is_nan(), "not a number at ({i}, {j})");
            largest = f64::max(largest, difference);
        }
    }
    largest
}

pub fn fixture(name: &str) -> serde_json::Value {
    let path = format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Points, weights and owners of a grid made by PySCF, and energies computed on it.
pub struct GridFixture {
    pub points: Vec<[f64; 3]>,
    pub weights: Vec<f64>,
    pub owner: Vec<u32>,
    pub energies: Vec<(String, f64)>,
}

pub fn grid_fixture(name: &str) -> GridFixture {
    let data = fixture(name);
    let rows = data["points"].as_array().unwrap();
    let energies = data["energies"].as_object().unwrap().iter();
    GridFixture {
        points: vectors(&data["points"]),
        weights: rows.iter().map(|r| r[3].as_f64().unwrap()).collect(),
        owner: rows.iter().map(|r| r[4].as_u64().unwrap() as u32).collect(),
        energies: energies
            .map(|(name, e)| (name.clone(), e.as_f64().unwrap()))
            .collect(),
    }
}

/// One calculation done with PySCF.
pub struct Case {
    pub name: String,
    pub molecule: Molecule,
    pub basis: BasisSet,
    pub unrestricted: bool,
    pub energy: f64,
    /// Not stored for density functionals.
    pub s_squared: f64,
    pub functional: Option<Functional>,
    /// Hartree per bohr.
    pub gradient: Vec<[f64; 3]>,
}

/// A list of points in space.
fn vectors(value: &serde_json::Value) -> Vec<[f64; 3]> {
    let list = value.as_array().unwrap().iter();
    list.map(|p| [0, 1, 2].map(|k| p[k].as_f64().unwrap()))
        .collect()
}

/// All of `hf.json`.
pub fn fixtures() -> Vec<Case> {
    cases("hf.json")
}

/// All of `dft.json`.
pub fn dft_fixtures() -> Vec<Case> {
    cases("dft.json")
}

pub fn cases(file: &str) -> Vec<Case> {
    let data = fixture(file);
    let cases = data["cases"].as_array().unwrap().iter();
    cases
        .map(|case| {
            let symbols = case["symbols"].as_array().unwrap().iter();
            let positions = case["positions"].as_array().unwrap();
            let atoms: Vec<(&str, [f64; 3])> = symbols
                .zip(positions)
                .map(|(symbol, p)| {
                    (
                        symbol.as_str().unwrap(),
                        [0, 1, 2].map(|k| p[k].as_f64().unwrap()),
                    )
                })
                .collect();
            let charge = case["charge"].as_i64().unwrap() as i32;
            let multiplicity = case["multiplicity"].as_u64().unwrap() as u32;
            let molecule = molecule(&atoms, charge, multiplicity);
            let kind = match case["kind"].as_str().unwrap() {
                "cartesian" => AngularKind::Cartesian,
                _ => AngularKind::Spherical,
            };
            let name = case["basis"].as_str().unwrap();
            Case {
                name: case["name"].as_str().unwrap().to_string(),
                basis: BasisSet::load(name, &molecule, Some(kind)).unwrap(),
                molecule,
                unrestricted: case["reference"] == "unrestricted",
                energy: case["energy"].as_f64().unwrap(),
                s_squared: case["s_squared"].as_f64().unwrap_or(f64::NAN),
                functional: case["functional"]
                    .as_str()
                    .map(|name| Functional::parse(name).unwrap()),
                gradient: vectors(&case["gradient"]),
            }
        })
        .collect()
}
