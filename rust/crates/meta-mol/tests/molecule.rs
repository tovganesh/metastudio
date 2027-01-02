use std::collections::BTreeMap;

use approx::assert_abs_diff_eq;
use meta_mol::{
    Atom, BOHR_IN_ANGSTROM, BondOrder, Element, MolError, Molecule, read_sdf, read_xyz, write_xyz,
};

fn atom(symbol: &str, position: [f64; 3]) -> Atom {
    Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position,
    }
}

fn water_with(charge: i32, multiplicity: u32) -> Result<Molecule, MolError> {
    Molecule::new(
        vec![
            atom("O", [0.0, -0.143225816552, 0.0]),
            atom("H", [1.638036840407, 1.136548822547, 0.0]),
            atom("H", [-1.638036840407, 1.136548822547, 0.0]),
        ],
        charge,
        multiplicity,
    )
}

fn water() -> Molecule {
    water_with(0, 1).unwrap()
}

/// A V2000 file from atom lines, bond lines and property lines.
fn sdf(atoms: &[(&str, f64, u8)], bonds: &[(usize, usize, u8)], properties: &[&str]) -> String {
    let mut text = format!(
        "title\n  test\n\n{:3}{:3}  0  0  0  0  0  0  0  0999 V2000\n",
        atoms.len(),
        bonds.len()
    );
    for (symbol, x, charge_code) in atoms {
        text += &format!(
            "{x:10.4}{:10.4}{:10.4} {symbol:<3} 0{charge_code:3}  0  0  0  0  0  0  0  0  0  0\n",
            0.0, 0.0
        );
    }
    for (i, j, order) in bonds {
        text += &format!("{i:3}{j:3}{order:3}  0  0  0  0\n");
    }
    for line in properties {
        text += &format!("{line}\n");
    }
    text + "M  END\n$$$$\n"
}

#[test]
fn water_repulsion() {
    assert_abs_diff_eq!(water().nuclear_repulsion(), 8.002367061811, epsilon = 1e-11);
}

#[test]
fn repulsion_gradient_matches_finite_difference() {
    let molecule = water();
    let gradient = molecule.nuclear_repulsion_gradient();
    let start: Vec<[f64; 3]> = molecule.atoms().iter().map(|a| a.position).collect();
    let step = 1e-4;
    for i in 0..start.len() {
        for axis in 0..3 {
            let energy = |sign: f64| {
                let mut moved = start.clone();
                moved[i][axis] += sign * step;
                molecule.with_positions(&moved).unwrap().nuclear_repulsion()
            };
            let numeric = (energy(1.0) - energy(-1.0)) / (2.0 * step);
            assert_abs_diff_eq!(gradient[i][axis], numeric, epsilon = 1e-7);
        }
    }
}

#[test]
fn neutral_water_doublet_is_rejected() {
    assert!(matches!(
        water_with(0, 2),
        Err(MolError::BadMultiplicity {
            electrons: 10,
            multiplicity: 2
        })
    ));
}

#[test]
fn impossible_multiplicities_are_rejected() {
    for multiplicity in [0, 13, u32::MAX] {
        assert!(matches!(
            water_with(0, multiplicity),
            Err(MolError::BadMultiplicity { electrons: 10, .. })
        ));
    }
    assert_eq!(water_with(0, 11).unwrap().electrons(), (10, 0));
}

#[test]
fn electrons_follow_charge_and_multiplicity() {
    assert_eq!(water().electrons(), (5, 5));
    assert_eq!(water_with(0, 3).unwrap().electrons(), (6, 4));
    assert_eq!(water_with(1, 2).unwrap().electrons(), (5, 4));
    assert_eq!(water_with(-1, 2).unwrap().electrons(), (6, 5));
}

#[test]
fn coincident_atoms_are_named() {
    let result = Molecule::new(
        vec![
            atom("O", [0.0; 3]),
            atom("H", [1.8, 0.0, 0.0]),
            atom("H", [0.0; 3]),
        ],
        0,
        1,
    );
    assert!(matches!(
        result,
        Err(MolError::CoincidentAtoms { i: 0, j: 2, .. })
    ));
}

#[test]
fn coordinates_that_are_not_numbers_are_rejected() {
    for bad in [f64::NAN, f64::INFINITY] {
        let result = Molecule::new(vec![atom("He", [0.0, bad, 0.0])], 0, 1);
        assert!(matches!(result, Err(MolError::NotFinite { atom: 0 })));
    }
}

#[test]
fn wrong_number_of_positions_is_rejected() {
    assert!(matches!(
        water().with_positions(&[[0.0; 3]]),
        Err(MolError::AtomCount {
            expected: 3,
            found: 1
        })
    ));
}

#[test]
fn hydrogen_cation_has_one_alpha() {
    let ion = Molecule::new(vec![atom("H", [0.0; 3]), atom("H", [0.0, 0.0, 2.0])], 1, 2).unwrap();
    assert_eq!(ion.electrons(), (1, 0));
}

#[test]
fn bare_proton_is_rejected() {
    let result = Molecule::new(vec![atom("H", [0.0; 3])], 1, 1);
    assert!(matches!(result, Err(MolError::NoElectrons)));
}

#[test]
fn no_atoms_is_rejected() {
    assert!(matches!(Molecule::new(vec![], 0, 1), Err(MolError::Empty)));
}

#[test]
fn elements_know_their_symbols() {
    for (symbol, z) in [("H", 1), ("C", 6), ("Fe", 26), ("Kr", 36), ("Og", 118)] {
        let element = Element::from_symbol(symbol).unwrap();
        assert_eq!((element.symbol(), element.z()), (symbol, z));
    }
    assert_eq!(Element::from_symbol("CL").unwrap().symbol(), "Cl");
    assert_eq!(Element::from_symbol("br").unwrap().symbol(), "Br");
    for bad in ["", "Xx", "é", "12"] {
        assert!(matches!(
            Element::from_symbol(bad),
            Err(MolError::UnknownElement(s)) if s == bad
        ));
    }
}

#[test]
fn covalent_radii_are_in_bohr() {
    for (symbol, angstrom) in [("H", 0.32), ("C", 0.75), ("Fe", 1.16), ("Og", 1.57)] {
        let radius = Element::from_symbol(symbol).unwrap().covalent_radius();
        assert_abs_diff_eq!(radius * BOHR_IN_ANGSTROM, angstrom, epsilon = 1e-12);
    }
}

#[test]
fn xyz_round_trip() {
    let molecule = water();
    // A line break in the comment must not add a line to the file.
    let text = write_xyz(&molecule, "water\n99");
    let back = read_xyz(&text, 0, 1).unwrap();
    assert_eq!(back.atoms().len(), 3);
    for (a, b) in molecule.atoms().iter().zip(back.atoms()) {
        assert_eq!(a.element, b.element);
        for axis in 0..3 {
            assert_abs_diff_eq!(a.position[axis], b.position[axis], epsilon = 1e-8);
        }
    }
}

#[test]
fn xyz_is_in_angstrom() {
    let molecule = read_xyz("2\n\nH 0 0 0\nH 0 0 0.529177210903\n", 0, 1).unwrap();
    assert_abs_diff_eq!(molecule.atoms()[1].position[2], 1.0, epsilon = 1e-14);
}

#[test]
fn xyz_with_missing_line_reports_line() {
    let result = read_xyz("3\nwater\nO 0 0 0\nH 0 0 1\n", 0, 1);
    assert!(matches!(result, Err(MolError::Parse { line: 5, .. })));
}

#[test]
fn malformed_xyz_reports_line() {
    let cases = [
        ("", 1),
        ("two\n\n", 1),
        ("99999999999999999999\n\n", 1),
        ("2\n\nH 0 0 0\nH 0 0\n", 4),
        ("2\n\nH 0 0 0\nH 0 0 x\n", 4),
        ("2\n\nH 0 0 0\nH 0 0 nan\n", 4),
        // One more atom than the count: dropping it silently would change the molecule.
        ("1\n\nHe 0 0 0\nHe 0 0 5\n", 4),
    ];
    for (text, expected) in cases {
        match read_xyz(text, 0, 1) {
            Err(MolError::Parse { line, .. }) => assert_eq!(line, expected, "{text:?}"),
            other => panic!("{text:?} gave {other:?}"),
        }
    }
}

#[test]
fn first_frame_of_a_trajectory_is_read() {
    let molecule = read_xyz("1\na\nHe 0 0 0\n1\nb\nHe 0 0 5\n", 0, 1).unwrap();
    assert_eq!(molecule.atoms().len(), 1);
}

#[test]
fn windows_line_endings_are_accepted() {
    let xyz = "2\nhydrogen\nH 0 0 0\nH 0 0 0.74\n";
    let unix = read_xyz(xyz, 0, 1).unwrap();
    let windows = read_xyz(&xyz.replace('\n', "\r\n"), 0, 1).unwrap();
    assert_eq!(unix, windows);

    let sdf = sdf(
        &[("O", 0.0, 0), ("H", 0.96, 0)],
        &[(1, 2, 1)],
        &["M  CHG  1   1  -1"],
    );
    let unix = read_sdf(&sdf, 1).unwrap();
    let windows = read_sdf(&sdf.replace('\n', "\r\n"), 1).unwrap();
    assert_eq!(unix, windows);
}

#[test]
fn reads_benchmark_sdf() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../metastudio/benchmarks/molecules/taxol.sdf"
    );
    let taxol = read_sdf(&std::fs::read_to_string(path).unwrap(), 1).unwrap();
    let mut formula = BTreeMap::new();
    for atom in taxol.atoms() {
        *formula.entry(atom.element.symbol()).or_insert(0) += 1;
    }
    assert_eq!(taxol.atoms().len(), 113);
    assert_eq!(
        formula,
        BTreeMap::from([("C", 47), ("H", 51), ("N", 1), ("O", 14)])
    );
    // Seven rings: bonds = atoms + rings - 1.
    assert_eq!(taxol.bonds().len(), 119);
}

#[test]
fn sdf_bonds_and_charges() {
    let atoms = [("C", 0.0, 0), ("O", 1.2, 0), ("O", 2.6, 0)];
    let bonds = [(1, 2, 2), (1, 3, 1)];
    let ion = read_sdf(&sdf(&atoms, &bonds, &["M  CHG  1   3  -1"]), 2).unwrap();
    assert_eq!(ion.charge(), -1);
    assert_eq!((ion.bonds()[0].i, ion.bonds()[0].j), (0, 1));
    assert_eq!(ion.bonds()[0].order, BondOrder::Double);
    assert_eq!(ion.bonds()[1].order, BondOrder::Single);
}

#[test]
fn sdf_charge_lines_replace_atom_charges() {
    // Atom-block code 3 means +1. Any M  CHG line makes readers ignore the atom block.
    let sodium = [("Na", 0.0, 3)];
    assert_eq!(read_sdf(&sdf(&sodium, &[], &[]), 1).unwrap().charge(), 1);
    let lines = ["M  CHG  1   1   1"];
    assert_eq!(read_sdf(&sdf(&sodium, &[], &lines), 1).unwrap().charge(), 1);
}

#[test]
fn malformed_sdf_is_an_error() {
    let good = sdf(
        &[("O", 0.0, 0), ("H", 0.96, 0)],
        &[(1, 2, 1)],
        &["M  CHG  1   1  -1"],
    );
    assert!(read_sdf(&good, 1).is_ok());
    let cases = [
        (String::new(), 4),
        (good.replace("V2000", "V3000"), 4),
        (good.lines().take(5).collect::<Vec<_>>().join("\n"), 6),
        (good.replace("    0.9600", "    0.96é0"), 6),
        (good.replace("  1  2  1", "  1  9  1"), 7),
        (good.replace("  1  2  1", "  1  2  8"), 7),
        (good.replace("CHG  1   1", "CHG  2   1"), 8),
        (good.replace("CHG  1   1", "CHG  1   7"), 8),
        // An atom bonded to itself.
        (good.replace("  1  2  1", "  2  2  1"), 7),
        // Cut off before its end: a charge line could be missing.
        (good.lines().take(7).collect::<Vec<_>>().join("\n"), 8),
    ];
    for (text, expected) in cases {
        match read_sdf(&text, 1) {
            Err(MolError::Parse { line, .. }) => assert_eq!(line, expected, "{text}"),
            other => panic!("{text} gave {other:?}"),
        }
    }
}

mod files {
    use std::path::PathBuf;

    use meta_mol::{MolError, read_file};

    /// A file that is removed at the end of the test.
    struct File(PathBuf);

    impl File {
        fn new(name: &str, text: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("metastudio-{}-{name}", std::process::id()));
            std::fs::write(&path, text).unwrap();
            Self(path)
        }
    }

    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    const NITROGEN_XYZ: &str = "2\n\nN 0 0 0\nN 0 0 1.098\n";
    const HYDROXIDE_SDF: &str = "\n\n\n  2  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 O   0  0\n    0.0000    0.0000    0.9640 H   0  0\n  1  2  1  0\nM  CHG  1   1  -1\nM  END\n";

    #[test]
    fn format_follows_the_name() {
        let xyz = File::new("n2.XYZ", NITROGEN_XYZ);
        let m = read_file(&xyz.0, None, 1).unwrap();
        assert_eq!((m.atoms().len(), m.charge()), (2, 0));
        assert_eq!(read_file(&xyz.0, Some(1), 2).unwrap().charge(), 1);
        for name in ["oh.sdf", "oh.mol"] {
            let sdf = File::new(name, HYDROXIDE_SDF);
            let m = read_file(&sdf.0, None, 1).unwrap();
            assert_eq!((m.charge(), m.bonds().len()), (-1, 1));
        }
    }

    /// Also when the charge in the file would not go with the multiplicity.
    #[test]
    fn a_given_charge_replaces_the_one_in_the_file() {
        let sdf = File::new("radical.sdf", HYDROXIDE_SDF);
        let m = read_file(&sdf.0, Some(0), 2).unwrap();
        assert_eq!((m.charge(), m.multiplicity(), m.bonds().len()), (0, 2, 1));
        assert!(matches!(
            read_file(&sdf.0, None, 2),
            Err(MolError::BadMultiplicity { .. })
        ));
    }

    #[test]
    fn unusable_files() {
        let missing = read_file("no/such/file.xyz".as_ref(), None, 1).unwrap_err();
        assert!(missing.to_string().contains("file.xyz"), "{missing}");
        let other = File::new("molecule.cif", "");
        let error = read_file(&other.0, None, 1).unwrap_err().to_string();
        assert!(error.contains(".xyz") && error.contains(".sdf"), "{error}");
        let broken = File::new("broken.xyz", "2\n\nN 0 0 0\n");
        assert!(matches!(
            read_file(&broken.0, None, 1),
            Err(MolError::Parse { .. })
        ));
    }
}

/// The first fault in the order of the atoms is named, as a person reading the file finds it.
#[test]
fn the_first_fault_is_named() {
    let helium = |x: f64| atom("He", [x, 0.0, 0.0]);
    let fault = |xs: &[f64]| Molecule::new(xs.iter().map(|&x| helium(x)).collect(), 0, 1);
    assert!(matches!(
        fault(&[5.0, 0.0, 0.01, 5.0, f64::NAN]),
        Err(MolError::CoincidentAtoms { i: 1, j: 2, .. })
    ));
    assert!(matches!(
        fault(&[5.0, f64::NAN, 5.0]),
        Err(MolError::NotFinite { atom: 1 })
    ));
}

/// Carbon, hydrogen, then the others by letter; without carbon all by letter.
#[test]
fn formulas_are_in_the_usual_order() {
    let atoms = |symbols: &[&str]| {
        let place = |(k, s): (usize, &&str)| atom(s, [3.0 * k as f64, 0.0, 0.0]);
        symbols.iter().enumerate().map(place).collect::<Vec<Atom>>()
    };
    for (symbols, expected) in [
        (&["O", "H", "C", "H", "H", "H"][..], "CH4O"),
        (&["H", "O", "H"], "H2O"),
        (&["Cl", "Na"], "ClNa"),
        (&["N", "C", "Br", "C"], "C2BrN"),
    ] {
        let atoms = atoms(symbols);
        let m = Molecule::new(atoms.clone(), 0, 1).or_else(|_| Molecule::new(atoms, 0, 2));
        assert_eq!(m.unwrap().formula(), expected);
    }
}
