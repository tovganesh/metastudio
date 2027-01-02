//! Bonds and charges of atoms, from files and from distances.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use meta_mol::{
    BOHR_IN_ANGSTROM, Bond, BondOrder, MolError, Molecule, read_file, read_sdf, read_xyz,
};

const GLYCINE_ZWITTERION: &str = "10

N 2.1052 -1.1999 0.0000
H 1.7164 -1.6424 0.8327
H 1.8671 -0.2081 0.0000
H 1.7164 -1.6424 -0.8327
C 3.5572 -1.3525 0.0000
H 3.9728 -0.8796 -0.8898
H 3.9728 -0.8796 0.8898
C 3.9519 -2.8255 0.0000
O 3.0230 -3.6620 0.0000
O 5.1746 -3.0854 0.0000
";

const AMMONIUM: &str = "5

N 0 0 0
H 0.59 0.59 0.59
H -0.59 -0.59 0.59
H -0.59 0.59 -0.59
H 0.59 -0.59 -0.59
";

fn folder(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn benchmark(name: &str) -> Molecule {
    let path = folder("../metastudio/benchmarks/molecules").join(format!("{name}.sdf"));
    read_file(&path, None, 1).unwrap()
}

fn geometry(name: &str) -> Molecule {
    let path = folder("crates/meta-opt/tests/geometries").join(name);
    read_file(&path, None, 1).unwrap()
}

/// The same atoms with bonds from distances only.
fn from_distances(m: &Molecule) -> Molecule {
    Molecule::new(m.atoms().to_vec(), m.charge(), m.multiplicity())
        .unwrap()
        .with_connectivity()
        .unwrap()
}

fn pairs(m: &Molecule) -> BTreeSet<(usize, usize)> {
    let ordered = |b: &Bond| (b.i.min(b.j), b.i.max(b.j));
    m.bonds().iter().map(ordered).collect()
}

fn is_multiple(m: &Molecule, pair: (usize, usize)) -> bool {
    m.bonds()
        .iter()
        .find(|b| (b.i.min(b.j), b.i.max(b.j)) == pair)
        .is_some_and(|b| b.order != BondOrder::Single)
}

fn small_rings(m: &Molecule) -> Vec<bool> {
    m.bonds().iter().map(|b| m.in_small_ring(b, 8)).collect()
}

#[test]
fn distances_give_the_files_bonds() {
    let files = [
        benchmark("alpha-cyclodextrin"),
        benchmark("alpha-tocopherol"),
        benchmark("beta-carotene"),
        benchmark("cholesterol"),
        benchmark("folic-acid"),
        benchmark("taxol"),
        geometry("ethanol.sdf"),
    ];
    for m in files {
        assert_eq!(pairs(&from_distances(&m)), pairs(&m));
    }
}

/// Files give aromatic rings alternating single and double bonds. From distances, every bond of
/// such a ring is multiple; no other single bond is.
#[test]
fn multiple_bonds_are_recognized() {
    let cases = [
        ("alpha-cyclodextrin", 0),
        ("alpha-tocopherol", 3),
        ("beta-carotene", 0),
        ("cholesterol", 0),
        ("taxol", 9),
    ];
    for (name, aromatic) in cases {
        let file = benchmark(name);
        let found = from_distances(&file);
        let mut more = 0;
        for bond in file.bonds() {
            let pair = (bond.i.min(bond.j), bond.i.max(bond.j));
            let multiple = is_multiple(&found, pair);
            if bond.order == BondOrder::Single {
                more += usize::from(multiple);
                assert!(!multiple || file.in_small_ring(bond, 6), "{name} {pair:?}");
            } else {
                assert!(multiple, "{name} {pair:?}");
            }
        }
        assert_eq!(more, aromatic, "{name}");
    }

    for (name, multiple) in [
        ("acetylene.xyz", 1),
        ("2-butyne.xyz", 1),
        ("acetonitrile.xyz", 1),
        ("carbon-dioxide.xyz", 2),
        ("ketene.xyz", 2),
        ("benzene.xyz", 6),
        ("urea.xyz", 1),
        ("formic-acid.xyz", 1),
        ("phosphoric-acid.xyz", 1),
        ("norbornane.xyz", 0),
        ("hydrogen-peroxide.xyz", 0),
    ] {
        let m = geometry(name).with_connectivity().unwrap();
        let found = m.bonds().iter().filter(|b| b.order != BondOrder::Single);
        assert_eq!(found.count(), multiple, "{name}");
    }
}

/// Amides and rings of folic acid: no multiple bond joins two of its ring systems.
#[test]
fn ring_systems_stay_apart() {
    let file = benchmark("folic-acid");
    let found = from_distances(&file);
    for bond in file.bonds() {
        let pair = (bond.i.min(bond.j), bond.i.max(bond.j));
        if bond.order != BondOrder::Single {
            assert!(is_multiple(&found, pair), "{pair:?}");
        } else if !file.in_small_ring(bond, 8) {
            assert!(!is_multiple(&found, pair), "{pair:?}");
        }
    }
}

#[test]
fn hydrogens_have_one_bond_each() {
    // Two water molecules with hydrogens only 0.78 Å apart, and a hydrogen molecule.
    let waters =
        "6\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\nO 2.70 0 0\nH 1.74 0 0\nH 2.94 0.93 0\n";
    let m = read_xyz(waters, 0, 1).unwrap().with_connectivity().unwrap();
    assert_eq!(pairs(&m), BTreeSet::from([(0, 1), (0, 2), (3, 4), (3, 5)]));
    let hydrogen = read_xyz("2\n\nH 0 0 0\nH 0 0 0.74\n", 0, 1).unwrap();
    assert_eq!(hydrogen.with_connectivity().unwrap().bonds().len(), 1);
}

#[test]
fn charges_are_found() {
    let glycine = read_xyz(GLYCINE_ZWITTERION, 0, 1)
        .unwrap()
        .with_connectivity()
        .unwrap();
    let mut expected = [0; 10];
    expected[0] = 1;
    expected[9] = -1;
    assert_eq!(glycine.formal_charges(), expected);

    let ammonium = read_xyz(AMMONIUM, 1, 1).unwrap();
    assert_eq!(
        ammonium.with_connectivity().unwrap().formal_charges(),
        [1, 0, 0, 0, 0]
    );
    // Carbon dioxide has two such oxygens too, but no charge.
    let dioxide = geometry("carbon-dioxide.xyz").with_connectivity().unwrap();
    assert_eq!(dioxide.formal_charges(), [0; 3]);
}

#[test]
fn unclear_charges_are_an_error() {
    // Two electrons too many for ammonium with a charge of 1.
    let ammonium = read_xyz(AMMONIUM, -1, 1).unwrap();
    let error = ammonium.with_connectivity().unwrap_err();
    assert_eq!(
        error,
        MolError::UnclearCharges {
            found: 1,
            expected: -1
        }
    );
    assert!(error.to_string().contains("SDF"), "{error}");
}

fn sdf(charge_code: u8, lines: &str) -> String {
    format!(
        "\n\n\n  2  1  0  0  0  0  0  0  0  0999 V2000\n    0.0000    0.0000    0.0000 O   0{charge_code:3}\n    0.0000    0.0000    0.9640 H   0  0\n  1  2  1  0\n{lines}M  END\n"
    )
}

#[test]
fn charges_of_the_file_are_kept() {
    for text in [
        sdf(5, ""),
        sdf(0, "M  CHG  1   1  -1\n"),
        sdf(3, "M  CHG  1   1  -1\n"),
    ] {
        let m = read_sdf(&text, 1).unwrap();
        assert_eq!(m.formal_charges(), [-1, 0]);
        let m = m.with_connectivity().unwrap();
        assert_eq!((m.formal_charges(), m.bonds().len()), (&[-1, 0][..], 1));
    }
    // A line for radicals also replaces the charges in the atom block.
    let radical = read_sdf(&sdf(5, "M  RAD  1   1   2\n"), 2).unwrap();
    assert_eq!(radical.formal_charges(), [0, 0]);
    assert!(
        read_xyz(AMMONIUM, 1, 1)
            .unwrap()
            .formal_charges()
            .is_empty()
    );
}

#[test]
fn a_replaced_charge_must_agree_with_the_file() {
    let path = std::env::temp_dir().join(format!("metastudio-{}-oh.sdf", std::process::id()));
    std::fs::write(&path, sdf(5, "")).unwrap();
    let given = read_file(&path, Some(-1), 1).unwrap().with_connectivity();
    let other = read_file(&path, Some(1), 1).unwrap().with_connectivity();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(given.unwrap().formal_charges(), [-1, 0]);
    assert!(matches!(
        other,
        Err(MolError::UnclearCharges {
            found: -1,
            expected: 1
        })
    ));
}

#[test]
fn small_rings_are_found() {
    let norbornane = geometry("norbornane.xyz").with_connectivity().unwrap();
    // Eight bonds of the skeleton; the other twelve go to hydrogens.
    assert_eq!(small_rings(&norbornane).iter().filter(|&&r| r).count(), 8);

    // Two fused hexagons of side 1.4 Å.
    let (a, h) = (0.7, 1.4 * 0.75_f64.sqrt());
    let mut text = String::from("18\n\n");
    for (x, y) in [
        (0.0, a),
        (0.0, -a),
        (h, 2.0 * a),
        (h, -2.0 * a),
        (-h, 2.0 * a),
        (-h, -2.0 * a),
        (2.0 * h, a),
        (2.0 * h, -a),
        (-2.0 * h, a),
        (-2.0 * h, -a),
    ] {
        text += &format!("C {x} {y} 0\n");
    }
    for (x, y) in [
        (h, 2.0 * a + 1.09),
        (h, -2.0 * a - 1.09),
        (-h, 2.0 * a + 1.09),
        (-h, -2.0 * a - 1.09),
        (2.0 * h + 0.944, a + 0.545),
        (2.0 * h + 0.944, -a - 0.545),
        (-2.0 * h - 0.944, a + 0.545),
        (-2.0 * h - 0.944, -a - 0.545),
    ] {
        text += &format!("H {x} {y} 0\n");
    }
    let naphthalene = read_xyz(&text, 0, 1).unwrap().with_connectivity().unwrap();
    for (bond, small) in naphthalene.bonds().iter().zip(small_rings(&naphthalene)) {
        assert_eq!(small, bond.i < 10 && bond.j < 10, "{bond:?}");
        // The rings have six bonds, so they are not found among those of up to five.
        assert!(!naphthalene.in_small_ring(bond, 5));
    }
    assert_eq!(naphthalene.bonds().len(), 19);

    // Six glucose rings of six bonds. The large ring through them has 30.
    let ring = benchmark("alpha-cyclodextrin");
    assert_eq!(small_rings(&ring).iter().filter(|&&r| r).count(), 36);
    let within = |most: usize| {
        ring.bonds()
            .iter()
            .filter(|b| ring.in_small_ring(b, most))
            .count()
    };
    assert_eq!(within(29), 36);
    assert!(within(30) > 36);
}

#[test]
fn fifty_thousand_atoms_within_a_second() {
    let taxol = benchmark("taxol");
    let mut text = format!("{}\n\n", 443 * taxol.atoms().len());
    for copy in 0..443 {
        let shift = [copy % 8, copy / 8 % 8, copy / 64].map(|cell| f64::from(cell) * 25.0);
        for atom in taxol.atoms() {
            text += atom.element.symbol();
            for axis in 0..3 {
                let x = atom.position[axis] * BOHR_IN_ANGSTROM + shift[axis];
                text += &format!(" {x:.5}");
            }
            text += "\n";
        }
    }
    let start = Instant::now();
    let m = read_xyz(&text, 0, 1).unwrap().with_connectivity().unwrap();
    let time = start.elapsed().as_secs_f64();
    println!("read 50,059 atoms and found their bonds in {time:.2} s");
    assert_eq!(m.atoms().len(), 50_059);
    assert_eq!(m.bonds().len(), 443 * taxol.bonds().len());
    // The aim is one second; a busy computer gets more.
    assert!(time < 5.0, "{time:.2} s");
}

const GUANIDINIUM: &str = "10

C 0 0 0
N 1.33 0 0
N -0.665 1.1518 0
N -0.665 -1.1518 0
H 1.835 0.8747 0
H 1.835 -0.8747 0
H -1.675 1.1518 0
H -0.160 2.0265 0
H -0.160 -2.0265 0
H -1.675 -1.1518 0
";

#[test]
fn unclear_charges_keep_the_bonds() {
    let ion = read_xyz(GUANIDINIUM, 1, 1).unwrap();
    let (m, reason) = ion.with_likely_connectivity();
    let (found, expected) = (0, 1);
    assert_eq!(reason, Some(MolError::UnclearCharges { found, expected }));
    assert_eq!(m.bonds().len(), 9);
    // Charges that do not add up are not given.
    assert!(m.formal_charges().is_empty());

    let (m, reason) = read_xyz(AMMONIUM, 1, 1).unwrap().with_likely_connectivity();
    assert_eq!((m.formal_charges(), reason), (&[1, 0, 0, 0, 0][..], None));
}
