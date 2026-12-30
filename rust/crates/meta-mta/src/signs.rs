//! Which fragments and overlaps are added and which are subtracted.

use std::collections::HashMap;

use meta_mol::Molecule;

use crate::{AtomSet, MtaError};

/// A set of atoms and how often its energy counts in the sum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub atoms: AtomSet,
    pub coefficient: i32,
}

/// Fragments minus their overlaps, plus the overlaps of three, and so on, with equal sets put
/// together. The terms are in the order of their atoms.
pub fn signed_terms(mains: &[AtomSet]) -> Vec<Term> {
    // One fragment at a time: what it shares with the sum so far must not count twice.
    let mut terms: HashMap<AtomSet, i32> = HashMap::new();
    for main in mains {
        let mut new = HashMap::from([(main.clone(), 1)]);
        for (atoms, coefficient) in &terms {
            let common = atoms.intersection(main);
            if !common.is_empty() {
                *new.entry(common).or_default() -= coefficient;
            }
        }
        for (atoms, coefficient) in new {
            *terms.entry(atoms).or_default() += coefficient;
        }
        terms.retain(|_, coefficient| *coefficient != 0);
    }
    let mut terms: Vec<Term> = terms
        .into_iter()
        .map(|(atoms, coefficient)| Term { atoms, coefficient })
        .collect();
    terms.sort_unstable_by(|a, b| a.atoms.cmp(&b.atoms));
    terms
}

/// Checks that every atom, every bond, and every pair of atoms that shares a term counts once.
pub fn check_counts(m: &Molecule, terms: &[Term]) -> Result<(), MtaError> {
    let wrong = |what: String, count: i32| Err(MtaError::WrongCount { what, count });
    for atom in 0..m.atoms().len() {
        let holding = terms.iter().filter(|t| t.atoms.contains(atom));
        let count = holding.map(|t| t.coefficient).sum();
        if count != 1 {
            return wrong(format!("atom {}", atom + 1), count);
        }
    }
    let mut bonded = vec![Vec::new(); m.atoms().len()];
    for bond in m.bonds() {
        bonded[bond.i.min(bond.j)].push(bond.i.max(bond.j));
    }
    let mut counts = vec![0; m.atoms().len()];
    let mut together = vec![false; m.atoms().len()];
    for i in 0..m.atoms().len() {
        // How often atom i counts together with each atom from i on.
        counts[i..].fill(0);
        together[i..].fill(false);
        for term in terms.iter().filter(|t| t.atoms.contains(i)) {
            for j in term.atoms.iter().filter(|&j| j >= i) {
                counts[j] += term.coefficient;
                together[j] = true;
            }
        }
        for &j in &bonded[i] {
            if counts[j] != 1 {
                let what = format!("the bond between atoms {} and {}", i + 1, j + 1);
                return wrong(what, counts[j]);
            }
        }
        for j in i + 1..counts.len() {
            if together[j] && counts[j] != 1 {
                let what = format!("the pair of atoms {} and {}", i + 1, j + 1);
                return wrong(what, counts[j]);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{Random, xyz};
    use std::time::Instant;

    fn set(atoms: &[usize]) -> AtomSet {
        atoms.iter().copied().collect()
    }

    #[test]
    fn signs_match_brute_force() {
        let mut random = Random(11);
        for _ in 0..1500 {
            let mains: Vec<AtomSet> = (0..2 + random.below(6))
                .map(|_| (0..1 + random.below(9)).map(|_| random.below(12)).collect())
                .collect();
            // Every combination of fragments, with alternating sign.
            let mut expected: HashMap<AtomSet, i32> = HashMap::new();
            for chosen in 1_u32..1 << mains.len() {
                let common = (0..mains.len())
                    .filter(|k| chosen >> k & 1 == 1)
                    .map(|k| mains[k].clone())
                    .reduce(|a, b| a.intersection(&b))
                    .unwrap();
                let sign = if chosen.count_ones() % 2 == 1 { 1 } else { -1 };
                *expected.entry(common).or_default() += sign;
            }
            expected.retain(|atoms, c| *c != 0 && !atoms.is_empty());
            let terms = signed_terms(&mains);
            assert!(terms.is_sorted_by(|a, b| a.atoms < b.atoms));
            let found: HashMap<AtomSet, i32> = terms
                .into_iter()
                .map(|t| (t.atoms, t.coefficient))
                .collect();
            assert_eq!(found, expected);
        }
    }

    #[test]
    fn long_chains_are_fast() {
        let mains: Vec<AtomSet> = (0..400).map(|k| (2 * k..2 * k + 4).collect()).collect();
        let start = Instant::now();
        assert_eq!(signed_terms(&mains).len(), 799);
        assert!(start.elapsed().as_secs_f64() < 1.0);
    }

    #[test]
    fn wrong_counts_are_found() {
        // Ammonia: atom 0 is bonded to the three others.
        let m = xyz("4\n\nN 0 0 0.12\nH 0 0.94 -0.27\nH 0.81 -0.47 -0.27\nH -0.81 -0.47 -0.27\n");
        let mains = [set(&[0, 1, 2]), set(&[0, 2, 3])];
        let good = signed_terms(&mains);
        assert_eq!(good.len(), 3);
        assert_eq!(check_counts(&m, &good), Ok(()));

        for k in 0..3 {
            for by in [-1, 1] {
                let mut wrong = good.clone();
                wrong[k].coefficient += by;
                assert!(check_counts(&m, &wrong).is_err());
            }
            let mut wrong = good.clone();
            wrong.remove(k);
            assert!(check_counts(&m, &wrong).is_err());
        }

        let apart = signed_terms(&[set(&[0, 1, 2]), set(&[3])]);
        let error = check_counts(&m, &apart).unwrap_err();
        assert_eq!(
            error,
            MtaError::WrongCount {
                what: "the bond between atoms 1 and 4".into(),
                count: 0
            }
        );
        let missing = check_counts(&m, &signed_terms(&[set(&[0, 1, 2])])).unwrap_err();
        assert!(missing.to_string().starts_with("atom 4 is counted 0 times"));

        // Every atom and bond is counted once here, but not the hydrogens 2 and 3 as a pair.
        let term = |atoms: &[usize], coefficient| Term {
            atoms: set(atoms),
            coefficient,
        };
        let pair = [
            term(&[0, 1, 2], 1),
            term(&[0, 2, 3], 1),
            term(&[0, 2], -1),
            term(&[1, 2], 1),
            term(&[1], -1),
            term(&[2], -1),
        ];
        let error = check_counts(&m, &pair).unwrap_err();
        assert!(
            error.to_string().starts_with("the pair of atoms 2 and 3"),
            "{error}"
        );
    }
}
