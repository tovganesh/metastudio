use approx::assert_abs_diff_eq;
use meta_basis::{
    AngularKind, BasisError, BasisSet, Shell, available, cart_scale, cart_to_sph, n_cart, n_sph,
};
use meta_mol::{Atom, Element, Molecule, read_sdf};

use AngularKind::{Cartesian, Spherical};

fn atom(symbol: &str, position: [f64; 3]) -> Atom {
    Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position,
    }
}

/// A lone neutral atom with its lowest possible multiplicity.
fn lone_atom(symbol: &str) -> Molecule {
    let atom = atom(symbol, [0.0; 3]);
    let multiplicity = 1 + u32::from(atom.element.z() % 2);
    Molecule::new(vec![atom], 0, multiplicity).unwrap()
}

fn water() -> Molecule {
    let atoms = vec![
        atom("O", [0.0, -0.143225816552, 0.0]),
        atom("H", [1.638036840407, 1.136548822547, 0.0]),
        atom("H", [-1.638036840407, 1.136548822547, 0.0]),
    ];
    Molecule::new(atoms, 0, 1).unwrap()
}

fn benchmark(name: &str) -> Molecule {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../metastudio/benchmarks/molecules/"
    );
    read_sdf(
        &std::fs::read_to_string(format!("{folder}{name}")).unwrap(),
        1,
    )
    .unwrap()
}

fn functions(name: &str, molecule: &Molecule, kind: Option<AngularKind>) -> usize {
    BasisSet::load(name, molecule, kind).unwrap().len()
}

/// Exponents of x, y, z in the plan's order: xx, xy, xz, yy, yz, zz.
fn powers(l: i32) -> Vec<[i32; 3]> {
    let mut list = Vec::new();
    for x in (0..=l).rev() {
        for y in (0..=l - x).rev() {
            list.push([x, y, l - x - y]);
        }
    }
    list
}

/// ∫ xᵃ yᵇ zᶜ exp(-p r²) over all space.
fn moment(powers: [i32; 3], p: f64) -> f64 {
    let mut value = (std::f64::consts::PI / p).powf(1.5);
    for n in powers {
        if n % 2 == 1 {
            return 0.0;
        }
        let double_factorial: i32 = (1..n).step_by(2).product();
        value *= f64::from(double_factorial) / (2.0 * p).powi(n / 2);
    }
    value
}

/// Overlap of every pair of Cartesian functions in one shell, by its definition.
fn cartesian_overlap(l: u8, exps: &[f64], coefs: &[f64]) -> Vec<Vec<f64>> {
    let powers = powers(i32::from(l));
    let scale = cart_scale(l);
    let element = |i: usize, j: usize| {
        let sum = [0, 1, 2].map(|k| powers[i][k] + powers[j][k]);
        let mut total = 0.0;
        for (a, ca) in exps.iter().zip(coefs) {
            for (b, cb) in exps.iter().zip(coefs) {
                total += ca * cb * moment(sum, a + b);
            }
        }
        total * scale[i] * scale[j]
    };
    (0..powers.len())
        .map(|i| (0..powers.len()).map(|j| element(i, j)).collect())
        .collect()
}

/// C S Cᵀ for one shell.
fn spherical_overlap(l: u8, cartesian: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let rows: Vec<&[f64]> = cart_to_sph(l).chunks(n_cart(l)).collect();
    let element = |a: &[f64], b: &[f64]| {
        let mut total = 0.0;
        for i in 0..a.len() {
            for j in 0..b.len() {
                total += a[i] * cartesian[i][j] * b[j];
            }
        }
        total
    };
    rows.iter()
        .map(|a| rows.iter().map(|b| element(a, b)).collect())
        .collect()
}

#[test]
fn water_function_counts() {
    let water = water();
    assert_eq!(functions("STO-3G", &water, None), 7);
    assert_eq!(functions("6-31G*", &water, None), 19);
    assert_eq!(functions("6-31G*", &water, Some(Cartesian)), 19);
    assert_eq!(functions("6-31G*", &water, Some(Spherical)), 18);
    assert_eq!(functions("cc-pVTZ", &water, None), 58);
    assert_eq!(functions("def2-TZVP", &water, None), 43);
}

#[test]
fn paper_function_counts() {
    assert_eq!(functions("6-31G**", &benchmark("taxol.sdf"), None), 1185);
    assert_eq!(
        functions("6-31G*", &benchmark("alpha-tocopherol.sdf"), None),
        565
    );
}

#[test]
fn iron_function_counts() {
    // STO-3G joins s, p and d in one shell. cc-pVTZ is [7s6p4d2f1g].
    let iron = lone_atom("Fe");
    assert_eq!(functions("STO-3G", &iron, None), 18);
    assert_eq!(functions("cc-pVTZ", &iron, None), 68);
}

#[test]
fn default_kind_follows_the_set() {
    for &name in available() {
        let expected = if name == "3-21G" || name.starts_with("6-31G") || name.starts_with("6-31+")
        {
            Cartesian
        } else {
            Spherical
        };
        let basis = BasisSet::load(name, &lone_atom("O"), None).unwrap();
        assert_eq!((basis.name(), basis.kind()), (name, expected));
    }
}

#[test]
fn contracted_functions_are_normalized() {
    let mut highest = 0;
    for &name in available() {
        for symbol in ["H", "C", "Cl", "Fe", "Br"] {
            let Ok(basis) = BasisSet::load(name, &lone_atom(symbol), None) else {
                continue; // the gaps have their own test
            };
            for shell in basis.shells() {
                highest = highest.max(shell.l);
                let cartesian = cartesian_overlap(shell.l, &shell.exps, &shell.coefs);
                let spherical = spherical_overlap(shell.l, &cartesian);
                for overlap in [cartesian, spherical] {
                    for (i, row) in overlap.iter().enumerate() {
                        assert_abs_diff_eq!(row[i], 1.0, epsilon = 1e-12);
                    }
                }
            }
        }
    }
    assert_eq!(highest, 4);
}

#[test]
fn cart_to_sph_rows_are_orthonormal() {
    for l in 0..=4 {
        assert_eq!(cart_to_sph(l).len(), n_sph(l) * n_cart(l));
        // A primitive with exponent ½, scaled so that xˡ has unit self-overlap.
        let norm = moment([2 * i32::from(l), 0, 0], 1.0).sqrt().recip();
        let overlap = spherical_overlap(l, &cartesian_overlap(l, &[0.5], &[norm]));
        for (i, row) in overlap.iter().enumerate() {
            for (j, &value) in row.iter().enumerate() {
                let expected = if i == j { 1.0 } else { 0.0 };
                assert_abs_diff_eq!(value, expected, epsilon = 1e-13);
            }
        }
    }
}

#[test]
fn spherical_functions_are_in_order() {
    let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    assert_eq!(cart_to_sph(0), [1.0]);
    assert_eq!(cart_to_sph(1), identity);
    let h = 0.75_f64.sqrt();
    #[rustfmt::skip]
    let d = [
        // xx   xy   xz    yy   yz   zz
        0.0,  1.0, 0.0,  0.0, 0.0, 0.0, // xy
        0.0,  0.0, 0.0,  0.0, 1.0, 0.0, // yz
        -0.5, 0.0, 0.0, -0.5, 0.0, 1.0, // 3z² - r²
        0.0,  0.0, 1.0,  0.0, 0.0, 0.0, // xz
        h,    0.0, 0.0,   -h, 0.0, 0.0, // x² - y²
    ];
    for (value, expected) in cart_to_sph(2).iter().zip(d) {
        assert_abs_diff_eq!(*value, expected, epsilon = 1e-15);
    }
    // f, m = 0: 5z³ - 3zr², and m = 3: x³ - 3xy², both positive in their first power.
    let f = cart_to_sph(3);
    assert!(f[3 * 10 + 9] > 0.0 && f[3 * 10 + 2] < 0.0);
    assert!(f[6 * 10] > 0.0 && f[6 * 10 + 3] < 0.0);
}

#[test]
fn missing_element_is_named() {
    let error = BasisSet::load("cc-pVTZ", &lone_atom("K"), None).unwrap_err();
    assert!(matches!(
        error,
        BasisError::MissingElement {
            basis: "cc-pVTZ",
            symbol: "K"
        }
    ));
    let message = error.to_string();
    assert!(message.contains("cc-pVTZ") && message.contains('K'));

    // No built-in set goes past krypton, so the advice must not be to pick another.
    let message = BasisSet::load("STO-3G", &lone_atom("I"), None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("H to Kr"), "{message}");
}

#[test]
fn only_the_known_elements_are_missing() {
    let rubidium = 37;
    for &name in available() {
        for z in 1..=rubidium {
            let expected = match name {
                "cc-pVDZ" | "cc-pVTZ" => z == 19,
                "6-31+G*" | "6-31++G**" => z >= 19,
                "6-311G" | "6-311G*" | "6-311G**" => (21..=30).contains(&z),
                "6-311++G**" => z == 2 || z >= 21,
                _ => false,
            } || z == rubidium;
            let symbol = SYMBOLS[z - 1];
            let result = BasisSet::load(name, &lone_atom(symbol), None);
            let missing = matches!(
                result,
                Err(BasisError::MissingElement { basis, symbol: s }) if basis == name && s == symbol
            );
            assert_eq!(missing, expected, "{symbol} in {name}");
            assert_eq!(result.is_ok(), !expected, "{symbol} in {name}");
        }
    }
}

#[rustfmt::skip]
const SYMBOLS: [&str; 37] = [
    "H", "He", "Li", "Be", "B", "C", "N", "O", "F", "Ne", "Na", "Mg", "Al", "Si", "P", "S", "Cl",
    "Ar", "K", "Ca", "Sc", "Ti", "V", "Cr", "Mn", "Fe", "Co", "Ni", "Cu", "Zn", "Ga", "Ge", "As",
    "Se", "Br", "Kr", "Rb",
];

#[test]
fn unknown_basis_lists_choices() {
    let error = BasisSet::load("6-31G(3df)", &water(), None).unwrap_err();
    assert!(matches!(&error, BasisError::UnknownBasis { name, .. } if name == "6-31G(3df)"));
    let message = error.to_string();
    assert_eq!(available().len(), 16);
    for name in available() {
        assert!(message.contains(name), "{name} is not in: {message}");
    }
}

#[test]
fn pople_spellings_are_equal() {
    let load = |name| BasisSet::load(name, &water(), None).unwrap();
    for (a, b) in [
        ("6-31G(d,p)", "6-31g**"),
        ("6-31G(d)", "6-31G*"),
        ("6-31++g(D, P)", "6-31++G**"),
        (" STO-3g ", "STO-3G"),
        ("CC-PVDZ", "cc-pVDZ"),
    ] {
        assert_eq!(load(a), load(b));
    }
}

#[test]
fn shells_are_placed_and_numbered() {
    let water = water();
    let basis = BasisSet::load("6-31G*", &water, None).unwrap();
    let mut offset = 0;
    for shell in basis.shells() {
        assert_eq!(shell.offset, offset);
        assert_eq!(shell.center, water.atoms()[shell.atom].position);
        offset += n_cart(shell.l);
    }
    assert_eq!(offset, basis.len());

    let mut positions: Vec<[f64; 3]> = water.atoms().iter().map(|a| a.position).collect();
    positions[2] = [0.0, 0.0, 9.0];
    let moved = basis.at(&water.with_positions(&positions).unwrap());
    assert_eq!(moved.len(), basis.len());
    assert_eq!(moved.shells().last().unwrap().center, [0.0, 0.0, 9.0]);
    assert_eq!(moved.shells()[0], basis.shells()[0]);
}

#[test]
fn no_primitive_has_a_zero_coefficient() {
    for name in ["cc-pVDZ", "cc-pVTZ"] {
        let basis = BasisSet::load(name, &lone_atom("Br"), None).unwrap();
        for shell in basis.shells() {
            assert_eq!(shell.exps.len(), shell.coefs.len());
            assert!(!shell.exps.is_empty() && shell.coefs.iter().all(|&c| c != 0.0));
        }
    }
}

#[test]
fn from_shells_numbers_functions() {
    let shell = |l| Shell {
        atom: 0,
        l,
        center: [0.0; 3],
        exps: vec![1.0],
        coefs: vec![1.0],
        offset: 99,
    };
    let offsets = |kind| {
        let basis = BasisSet::from_shells(vec![shell(2), shell(3), shell(0)], kind);
        let offsets: Vec<usize> = basis.shells().iter().map(|s| s.offset).collect();
        (offsets, basis.len())
    };
    assert_eq!(offsets(Cartesian), (vec![0, 6, 16], 17));
    assert_eq!(offsets(Spherical), (vec![0, 5, 12], 13));
}
