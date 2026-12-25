//! Checks molecules and basis sets against the PySCF reference file.

use approx::assert_abs_diff_eq;
use meta_basis::{AngularKind, BasisSet, available};
use meta_mol::{Atom, Element, Molecule};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    symbols: Vec<String>,
    positions: Vec<[f64; 3]>,
    charge: i32,
    multiplicity: u32,
    basis: String,
    kind: String,
    functions: usize,
    electrons: (usize, usize),
    nuclear_repulsion: f64,
}

fn cases() -> Vec<Case> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/hf.json");
    let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    fixture.cases
}

#[test]
fn molecules_and_basis_sets_match_pyscf() {
    for case in cases() {
        let label = format!("{} {}", case.name, case.basis);
        let atoms = case.symbols.iter().zip(&case.positions);
        let atoms = atoms.map(|(symbol, &position)| Atom {
            element: Element::from_symbol(symbol).unwrap(),
            position,
        });
        let molecule = Molecule::new(atoms.collect(), case.charge, case.multiplicity).unwrap();
        assert_eq!(molecule.electrons(), case.electrons, "{label}");
        assert_abs_diff_eq!(
            molecule.nuclear_repulsion(),
            case.nuclear_repulsion,
            epsilon = 1e-9
        );

        let kind = match case.kind.as_str() {
            "cartesian" => AngularKind::Cartesian,
            "spherical" => AngularKind::Spherical,
            other => panic!("{label}: unknown kind {other}"),
        };
        let basis = BasisSet::load(&case.basis, &molecule, Some(kind)).unwrap();
        assert_eq!(basis.len(), case.functions, "{label}");
    }
}

#[test]
fn every_orbital_basis_is_used_twice() {
    let cases = cases();
    for name in available().iter().filter(|name| !name.ends_with("jfit")) {
        let uses = cases.iter().filter(|case| case.basis == *name).count();
        assert!(uses >= 2, "{name} is used {uses} times");
    }
}
