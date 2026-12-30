//! Automatic fragmentation of the benchmark molecules.

use std::path::PathBuf;
use std::time::Instant;

use meta_mol::{Atom, BOHR_IN_ANGSTROM, Molecule, read_file, read_xyz};
use meta_mta::{
    AtomSet, FragmentLimits, FragmentSet, Fragmenter, MtaError, SphereFragmenter, check_counts,
    relative_cost,
};

const MOLECULES: [&str; 6] = [
    "alpha-cyclodextrin",
    "alpha-tocopherol",
    "beta-carotene",
    "cholesterol",
    "folic-acid",
    "taxol",
];

fn benchmark(name: &str) -> Molecule {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../metastudio/benchmarks/molecules")
        .join(format!("{name}.sdf"));
    read_file(&path, None, 1).unwrap()
}

/// R-goodness in ångström.
fn fragment(m: &Molecule, goodness: f64, most: Option<usize>) -> Result<FragmentSet, MtaError> {
    let limits = FragmentLimits {
        goodness: goodness / BOHR_IN_ANGSTROM,
        most_atoms: most,
    };
    SphereFragmenter.fragment(m, &limits)
}

fn check(m: &Molecule, set: &FragmentSet, goodness: f64) {
    assert!(set.goodness(m).lowest * BOHR_IN_ANGSTROM >= goodness);
    assert!(!set.has_clash(m));
    assert_eq!(check_counts(m, set.terms()), Ok(()));
}

#[test]
fn requests_are_met() {
    let mut limited = 0;
    for name in MOLECULES {
        let m = benchmark(name);
        for goodness in [2.0, 3.0, 4.0, 5.0] {
            check(&m, &fragment(&m, goodness, None).unwrap(), goodness);
            match fragment(&m, goodness, Some(60)) {
                Ok(set) => {
                    limited += 1;
                    check(&m, &set, goodness);
                    assert!(set.mains().iter().all(|f| f.len() <= 60), "{name}");
                }
                Err(MtaError::TooLarge { .. }) => {}
                Err(other) => panic!("{name}: {other}"),
            }
        }
    }
    // The limit is possible in most cases.
    assert!(limited >= 16, "{limited}");
}

#[test]
fn order_of_atoms_does_not_matter() {
    let m = benchmark("alpha-tocopherol");
    let n = m.atoms().len();
    let expected = fragment(&m, 4.0, None).unwrap();
    assert!(expected.mains().len() > 1);

    // Atom i of the new molecule is atom 37 i of the old one; 37 and 81 share no factor.
    let old = |i: usize| 37 * i % n;
    let atoms: Vec<Atom> = (0..n).map(|i| m.atoms()[old(i)]).collect();
    let shuffled = Molecule::new(atoms, 0, 1).unwrap();
    let set = fragment(&shuffled, 4.0, None).unwrap();
    let mut mains: Vec<AtomSet> = set
        .mains()
        .iter()
        .map(|f| f.iter().map(old).collect())
        .collect();
    mains.sort();
    assert_eq!(mains, expected.mains());

    let (sin, cos) = 0.7_f64.sin_cos();
    let moved: Vec<[f64; 3]> = m
        .atoms()
        .iter()
        .map(|a| {
            let [x, y, z] = a.position;
            [z + 3.0, cos * x - sin * y, sin * x + cos * y - 8.0]
        })
        .collect();
    let moved = m.with_positions(&moved).unwrap();
    assert_eq!(fragment(&moved, 4.0, None).unwrap(), expected);
}

/// Eight water molecules at the corners of a cube, 3 Å apart.
#[test]
fn clusters_are_not_cut() {
    let mut text = String::from("24\n\n");
    for k in 0..8 {
        let at = |bit: i32| f64::from(k >> bit & 1) * 3.0;
        let (x, y, z) = (at(0), at(1), at(2));
        text += &format!(
            "O {x} {y} {z}\nH {} {y} {z}\nH {} {} {z}\n",
            x + 0.96,
            x - 0.24,
            y + 0.93
        );
    }
    let m = read_xyz(&text, 0, 1).unwrap().with_connectivity().unwrap();
    let set = fragment(&m, 2.5, None).unwrap();
    check(&m, &set, 2.5);
    assert!(set.mains().len() > 1);
    assert!(set.caps().iter().all(Vec::is_empty));
    assert!(set.mains().iter().all(|f| f.len() % 3 == 0));
}

#[test]
fn limits_that_cannot_be_met() {
    let m = benchmark("cholesterol");
    let error = fragment(&m, 4.0, Some(30)).unwrap_err();
    let MtaError::TooLarge { most, enough, .. } = error else {
        panic!("{error}");
    };
    assert_eq!(most, 30);
    let message = error.to_string();
    assert!(message.contains("around atom"), "{message}");
    assert!(message.contains(&enough.to_string()), "{message}");
    let set = fragment(&m, 4.0, Some(enough)).unwrap();
    assert!(set.mains().iter().all(|f| f.len() <= enough));

    for goodness in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
        assert_eq!(fragment(&m, goodness, None), Err(MtaError::BadGoodness));
    }
}

/// The named limit works wherever 20 atoms are too few, also where caps clash.
#[test]
fn the_named_limit_works() {
    for name in MOLECULES {
        let m = benchmark(name);
        for goodness in [2.0, 3.0, 4.0] {
            if let Err(MtaError::TooLarge { enough, .. }) = fragment(&m, goodness, Some(20)) {
                let set = fragment(&m, goodness, Some(enough)).unwrap();
                assert!(set.mains().iter().all(|f| f.len() <= enough), "{name}");
            }
        }
    }
}

#[test]
fn the_automatic_limit_is_good() {
    for name in MOLECULES {
        let m = benchmark(name);
        let cost = relative_cost(&m, &fragment(&m, 4.0, None).unwrap());
        let mut possible = 0;
        for most in (20..m.atoms().len()).step_by(10) {
            if let Ok(set) = fragment(&m, 4.0, Some(most)) {
                possible += 1;
                assert!(cost <= relative_cost(&m, &set), "{name} with {most}");
            }
        }
        assert!(possible > 0, "{name}");
    }
}

#[test]
fn small_molecules_are_whole() {
    let water = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
    let mut benzene = String::from("12\n\n");
    for k in 0..6 {
        let (y, x) = (f64::from(k) * std::f64::consts::FRAC_PI_3).sin_cos();
        benzene += &format!("C {} {} 0\n", 1.395 * x, 1.395 * y);
        benzene += &format!("H {} {} 0\n", 2.482 * x, 2.482 * y);
    }
    for text in [water, &benzene, "1\n\nNe 0 0 0\n"] {
        let m = read_xyz(text, 0, 1).unwrap();
        let set = fragment(&m, 4.0, None).unwrap();
        assert_eq!((set.mains().len(), set.terms().len()), (1, 1));
        assert_eq!(relative_cost(&m, &set), 1.0);
        assert_eq!(set.goodness(&m).lowest, f64::INFINITY);
    }
}

#[test]
fn cost_of_known_fragments() {
    // Two water molecules apart: each has w = 1 + 2/6 against twice that.
    let m = read_xyz(
        "6\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\nO 9 0 0\nH 9.96 0 0\nH 8.76 0.93 0\n",
        0,
        1,
    )
    .unwrap();
    let set = fragment(&m, 3.0, Some(3)).unwrap();
    assert_eq!(set.terms().len(), 2);
    let expected = 2.0 * 0.5_f64.powf(2.2);
    assert!((relative_cost(&m, &set) - expected).abs() < 1e-12);

    // Propane as two halves that share its middle. With one cap each, they have
    // w = 2 + (5 + 1)/6; the middle has 1 + (2 + 2)/6; propane has 3 + 8/6.
    let propane = read_xyz(
        "11\n\nC 0 0 0\nC 1.53 0 0\nC 2.04 1.44 0\nH -0.36 -1.03 0\nH -0.36 0.51 0.89\n\
         H -0.36 0.51 -0.89\nH 1.89 -0.53 0.88\nH 1.89 -0.53 -0.88\nH 3.13 1.44 0\n\
         H 1.68 1.96 0.89\nH 1.68 1.96 -0.89\n",
        0,
        1,
    )
    .unwrap();
    let text = r#"{"symbols": ["C","C","C","H","H","H","H","H","H","H","H"],
                   "fragments": [[1,4,5,6,2,7,8], [2,7,8,3,9,10,11]]}"#;
    let set = FragmentSet::from_json(text, &propane).unwrap();
    assert_eq!(set.terms().len(), 3);
    let expected = (2.0 * 3_f64.powf(2.2) + (5.0 / 3.0_f64).powf(2.2)) / (13.0 / 3.0_f64).powf(2.2);
    assert!((relative_cost(&propane, &set) - expected).abs() < 1e-12);
}

#[test]
fn files_survive() {
    for name in ["alpha-tocopherol", "taxol"] {
        let m = benchmark(name);
        let set = fragment(&m, 3.0, None).unwrap();
        let text = set.to_json(&m);
        assert_eq!(FragmentSet::from_json(&text, &m).unwrap(), set);
        // Terms are for the reader only. Wrong ones do no harm.
        let edited = text.replace("\"coefficient\": -1", "\"coefficient\": 4");
        assert_ne!(edited, text);
        assert_eq!(FragmentSet::from_json(&edited, &m).unwrap(), set);
        let file: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            file["fragments"].as_array().unwrap().len(),
            set.mains().len()
        );
        assert_eq!(file["fragments"][0][0], 1);
        // One line for each fragment and term, so that people can edit it.
        let lines = set.mains().len() + set.terms().len();
        assert!(
            (lines..lines + 12).contains(&text.lines().count()),
            "{text}"
        );
        let goodness = set.goodness(&m).lowest * BOHR_IN_ANGSTROM;
        assert_eq!(file["goodness_angstrom"], goodness);
        assert_eq!(file["relative_cost"], relative_cost(&m, &set));
    }
}

#[test]
fn foreign_files_are_refused() {
    let m = benchmark("folic-acid");
    let text = fragment(&m, 3.0, None).unwrap().to_json(&m);
    let other = benchmark("taxol");
    let error = FragmentSet::from_json(&text, &other).unwrap_err();
    assert!(matches!(error, MtaError::File(_)));
    assert!(error.to_string().contains("51"), "{error}");

    // As many atoms, but one is another element.
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    file["symbols"][4] = "S".into();
    let error = FragmentSet::from_json(&file.to_string(), &m).unwrap_err();
    assert!(error.to_string().contains("atom 5"), "{error}");

    for number in ["0", "52", "9999999999999999", "-1"] {
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["fragments"][0][0] = serde_json::from_str(number).unwrap();
        let error = FragmentSet::from_json(&file.to_string(), &m).unwrap_err();
        assert!(matches!(error, MtaError::File(_)), "{number}: {error}");
    }
    for text in ["", "{}", "[1, 2]", "not JSON"] {
        let error = FragmentSet::from_json(text, &m).unwrap_err();
        assert!(matches!(error, MtaError::File(_)));
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build is this fast")]
fn fragmentation_is_fast() {
    let molecules = MOLECULES.map(benchmark);
    let start = Instant::now();
    for m in &molecules {
        fragment(m, 4.0, None).unwrap();
    }
    let seconds = start.elapsed().as_secs_f64();
    assert!(seconds < 5.0, "{seconds}");
}
