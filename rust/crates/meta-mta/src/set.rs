//! Fragments that have passed every check.

use meta_mol::{BOHR_IN_ANGSTROM, Molecule};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::caps::distance;
use crate::{
    AtomSet, Cap, Goodness, MtaError, Term, Units, check_counts, relative_cost, signed_terms,
};

/// Two caps closer than this, in bohr, clash.
const CLASH: f64 = 1.2 / BOHR_IN_ANGSTROM;

/// Fragments of a molecule with their overlaps, signs and caps.
///
/// Every atom, every bond and every pair of atoms in a term counts exactly once, and no two caps
/// of a term clash at the geometry it was made for.
#[derive(Clone, Debug, PartialEq)]
pub struct FragmentSet {
    mains: Vec<AtomSet>,
    terms: Vec<Term>,
    /// Those of each term.
    caps: Vec<Vec<Cap>>,
}

impl FragmentSet {
    /// Builds the terms from the main fragments and checks them.
    ///
    /// Where caps clash, the atoms they stand for join every main fragment that has the clash,
    /// even if only its overlap with another does. It is an error if such a fragment then has
    /// more than `most` atoms. Fragments contained in others are left out.
    pub fn new(
        m: &Molecule,
        units: &Units,
        mains: Vec<AtomSet>,
        most: Option<usize>,
    ) -> Result<Self, MtaError> {
        check_units(m, units, &mains)?;
        let mut mains = without_contained(mains);
        loop {
            let set = Self::with_terms(units, mains);
            let clashes = set.clashes(m);
            if clashes.is_empty() {
                check_counts(m, &set.terms)?;
                return Ok(set);
            }
            mains = set.mains.clone();
            for (term, a, b) in clashes {
                let joining = units.of(a).union(units.of(b));
                for (main, before) in mains.iter_mut().zip(&set.mains) {
                    if !before.contains_all(&set.terms[term].atoms) {
                        continue;
                    }
                    *main = main.union(&joining);
                    let size = main.len();
                    if let Some(most) = most.filter(|&most| size > most) {
                        let (a, b) = (a.min(b) + 1, a.max(b) + 1);
                        let what = if a == b {
                            format!("a fragment that needs atom {a} to keep its caps apart")
                        } else {
                            format!(
                                "a fragment that needs atoms {a} and {b} to keep its caps apart"
                            )
                        };
                        return Err(MtaError::TooLarge {
                            what,
                            size,
                            most,
                            enough: size,
                        });
                    }
                }
            }
            mains = without_contained(mains);
        }
    }

    /// The fragments themselves, in the order of their atoms.
    pub fn mains(&self) -> &[AtomSet] {
        &self.mains
    }

    /// Everything whose energy is needed, in the order of the atoms.
    pub fn terms(&self) -> &[Term] {
        &self.terms
    }

    /// The caps of each term, in the order of the kept atoms, then the removed ones.
    pub fn caps(&self) -> &[Vec<Cap>] {
        &self.caps
    }

    /// At this geometry. Which atoms are pendant is known only if the molecule has its
    /// [connectivity](Molecule::with_connectivity).
    pub fn goodness(&self, m: &Molecule) -> Goodness {
        Goodness::new(m, &self.mains)
    }

    /// Whether two caps of a term are too close at this geometry.
    pub fn has_clash(&self, m: &Molecule) -> bool {
        !self.clashes(m).is_empty()
    }

    /// A number that is the same for the same terms, on every computer.
    pub fn id(&self) -> u64 {
        // FNV-1a. The hash of the standard library may change between versions.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut add = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for term in &self.terms {
            add(&term.coefficient.to_le_bytes());
            add(&(term.atoms.len() as u64).to_le_bytes());
            for atom in term.atoms.iter() {
                add(&(atom as u64).to_le_bytes());
            }
        }
        hash
    }

    /// The fragments as a file, with atoms counted from 1. Each fragment has a line of its own,
    /// so that people can edit it.
    pub fn to_json(&self, m: &Molecule) -> String {
        let json = |value: Value| value.to_string();
        let atoms = |set: &AtomSet| set.iter().map(|atom| atom + 1).collect::<Vec<_>>();
        let fragments = self.mains.iter().map(|main| json(json!(atoms(main))));
        let terms = self.terms.iter().map(|t| {
            let atoms = json(json!(atoms(&t.atoms)));
            format!("{{\"coefficient\": {}, \"atoms\": {atoms}}}", t.coefficient)
        });
        // One fragment that holds everything has no limit, which JSON cannot express.
        let angstrom = |r: f64| json(json!(r.is_finite().then_some(r * BOHR_IN_ANGSTROM)));
        let goodness = self.goodness(m);
        let entries = [
            ("symbols", json(json!(symbols(m).collect::<Vec<_>>()))),
            ("fragments", one_per_line(fragments)),
            ("terms", one_per_line(terms)),
            ("goodness_angstrom", angstrom(goodness.lowest)),
            (
                "goodness_without_pendant_angstrom",
                angstrom(goodness.lowest_without_pendant),
            ),
            ("relative_cost", json(json!(relative_cost(m, self)))),
        ];
        let entries = entries.map(|(name, value)| format!("  \"{name}\": {value}"));
        format!("{{\n{}\n}}\n", entries.join(",\n"))
    }

    /// Reads a file of [`to_json`](Self::to_json) for the same molecule.
    ///
    /// Only the main fragments are used. All else is worked out again at the present geometry,
    /// so that a file edited by hand cannot bring wrong signs.
    pub fn from_json(text: &str, m: &Molecule) -> Result<Self, MtaError> {
        let refuse = |message: String| Err(MtaError::File(message));
        let file: Given = serde_json::from_str(text).map_err(|e| MtaError::File(e.to_string()))?;
        let atoms = m.atoms().len();
        if file.symbols.len() != atoms {
            let given = file.symbols.len();
            return refuse(format!(
                "it is for {given} atoms, but the molecule has {atoms}"
            ));
        }
        for (k, (given, symbol)) in file.symbols.iter().zip(symbols(m)).enumerate() {
            if given != symbol {
                let atom = k + 1;
                return refuse(format!("atom {atom} is {given} there, but {symbol} here"));
            }
        }
        if let Some(atom) = file
            .fragments
            .iter()
            .flatten()
            .find(|&&a| a == 0 || a > atoms)
        {
            return refuse(format!(
                "it has atom {atom}, but the atoms are 1 to {atoms}"
            ));
        }
        let m = m.clone().with_connectivity()?;
        let mains = file
            .fragments
            .iter()
            .map(|main| main.iter().map(|atom| atom - 1).collect())
            .collect();
        Self::new(&m, &Units::new(&m), mains, None)
    }

    fn with_terms(units: &Units, mains: Vec<AtomSet>) -> Self {
        let terms = signed_terms(&mains);
        let cap = |(kept, removed)| Cap { kept, removed };
        let caps = terms
            .iter()
            .map(|t| units.cuts(&t.atoms).into_iter().map(cap).collect())
            .collect();
        Self { mains, terms, caps }
    }

    /// The number of a term and the two atoms whose caps clash in it.
    fn clashes(&self, m: &Molecule) -> Vec<(usize, usize, usize)> {
        let mut clashes = Vec::new();
        for (term, caps) in self.caps.iter().enumerate() {
            clashes.extend(clash(m, caps).map(|(a, b)| (term, a, b)));
        }
        clashes
    }
}

/// Pairs of removed atoms whose caps are too close to each other.
pub(crate) fn clash(m: &Molecule, caps: &[Cap]) -> impl Iterator<Item = (usize, usize)> {
    let positions: Vec<[f64; 3]> = caps.iter().map(|c| c.position(m)).collect();
    let pairs = (0..caps.len()).flat_map(|j| (0..j).map(move |i| (i, j)));
    let close = pairs.filter(move |&(i, j)| distance(positions[i], positions[j]) < CLASH);
    close.map(|(i, j)| (caps[i].removed, caps[j].removed))
}

/// The part of the file that is read.
#[derive(Deserialize)]
struct Given {
    symbols: Vec<String>,
    fragments: Vec<Vec<usize>>,
}

fn one_per_line(values: impl Iterator<Item = String>) -> String {
    let lines: Vec<String> = values.map(|value| format!("    {value}")).collect();
    format!("[\n{}\n  ]", lines.join(",\n"))
}

fn symbols(m: &Molecule) -> impl Iterator<Item = &'static str> {
    m.atoms().iter().map(|atom| atom.element.symbol())
}

fn check_units(m: &Molecule, units: &Units, mains: &[AtomSet]) -> Result<(), MtaError> {
    let atoms = m.atoms().len();
    for main in mains {
        if let Some(atom) = main.iter().find(|&atom| atom >= atoms) {
            return Err(MtaError::NoSuchAtom { atom, atoms });
        }
        for atom in main.iter() {
            if let Some(removed) = units.of(atom).iter().find(|&other| !main.contains(other)) {
                return Err(MtaError::SplitUnit {
                    kept: atom,
                    removed,
                });
            }
        }
    }
    Ok(())
}

/// Leaves out sets that are part of others. The rest are in the order of their atoms.
pub(crate) fn without_contained(mut sets: Vec<AtomSet>) -> Vec<AtomSet> {
    sets.sort_by_key(|set| std::cmp::Reverse(set.len()));
    let mut kept: Vec<AtomSet> = Vec::new();
    for set in sets {
        if !kept.iter().any(|larger| larger.contains_all(&set)) {
            kept.push(set);
        }
    }
    kept.sort();
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{carbons, octane};

    fn set(atoms: &[usize]) -> AtomSet {
        atoms.iter().copied().collect()
    }

    fn build(
        m: &Molecule,
        mains: &[&[usize]],
        most: Option<usize>,
    ) -> Result<FragmentSet, MtaError> {
        let mains = mains.iter().map(|atoms| set(atoms)).collect();
        FragmentSet::new(m, &Units::new(m), mains, most)
    }

    /// Four arms around atom 0, as in neopentane.
    fn cross() -> Molecule {
        let a = 0.883;
        let arms = [[a, a, a], [a, -a, -a], [-a, a, -a], [-a, -a, a]];
        carbons(
            &[&[[0.0; 3]], &arms[..]].concat(),
            &[(0, 1), (0, 2), (0, 3), (0, 4)],
        )
    }

    /// Atoms 0 and 4 end a horseshoe 0-1-2-3-4 and nearly touch; 5 and 6 hang from its middle.
    fn horseshoe() -> Molecule {
        carbons(
            &[
                [0.7, 1.33, 0.0],
                [0.0, 0.0, 0.0],
                [1.0, -1.1, 0.0],
                [2.0, 0.0, 0.0],
                [1.3, 1.33, 0.0],
                [1.0, -2.6, 0.0],
                [1.0, -4.1, 0.0],
            ],
            &[(0, 1), (1, 2), (2, 3), (3, 4), (2, 5), (5, 6)],
        )
    }

    #[test]
    fn terms_and_caps() {
        let m = octane();
        let units = Units::new(&m);
        let part = |range: std::ops::Range<usize>| units.whole(&range.collect());
        // The last one is contained in another.
        let mains = vec![part(2..6), part(0..4), part(4..8), part(5..7)];
        let fragments = FragmentSet::new(&m, &units, mains, None).unwrap();
        assert_eq!(fragments.mains(), [part(0..4), part(2..6), part(4..8)]);
        let found: Vec<_> = fragments
            .terms()
            .iter()
            .zip(fragments.caps())
            .map(|(t, caps)| (t.atoms.clone(), t.coefficient, caps.clone()))
            .collect();
        let cap = |kept, removed| Cap { kept, removed };
        assert_eq!(
            found,
            [
                (part(0..4), 1, vec![cap(3, 4)]),
                (part(2..6), 1, vec![cap(2, 1), cap(5, 6)]),
                (part(2..4), -1, vec![cap(2, 1), cap(3, 4)]),
                (part(4..8), 1, vec![cap(4, 3)]),
                (part(4..6), -1, vec![cap(4, 3), cap(5, 6)]),
            ]
        );
        assert!(!fragments.has_clash(&m));
    }

    #[test]
    fn clashes_are_mended() {
        // Arms 1 and 2 without the centre: both caps point at it.
        let m = cross();
        let fragments = build(&m, &[&[1, 2], &[0, 1, 3, 4]], None).unwrap();
        assert_eq!(fragments.mains(), [set(&[0, 1, 2]), set(&[0, 1, 3, 4])]);

        // No clash in either half, only in what they share.
        let m = horseshoe();
        let halves: [&[usize]; 3] = [&[0, 1, 2, 3], &[1, 2, 3, 4], &[2, 5, 6]];
        let fragments = build(&m, &halves, None).unwrap();
        assert_eq!(fragments.mains(), [set(&[0, 1, 2, 3, 4]), set(&[2, 5, 6])]);
        assert!(!fragments.has_clash(&m));
        assert_eq!(check_counts(&m, fragments.terms()), Ok(()));
    }

    #[test]
    fn clashes_that_come_later_are_seen() {
        // The horseshoe opened, then as it was.
        let closed = horseshoe();
        let mut positions: Vec<[f64; 3]> = closed.atoms().iter().map(|a| a.position).collect();
        positions[0][0] -= 2.5;
        positions[4][0] += 2.5;
        let open = closed.with_positions(&positions).unwrap();
        let halves: [&[usize]; 3] = [&[0, 1, 2, 3], &[1, 2, 3, 4], &[2, 5, 6]];
        let fragments = build(&open, &halves, None).unwrap();
        assert_eq!(fragments.mains().len(), 3);
        assert!(!fragments.has_clash(&open));
        assert!(fragments.has_clash(&closed));
    }

    #[test]
    fn growth_beyond_the_limit_is_an_error() {
        let halves: [&[usize]; 3] = [&[0, 1, 2, 3], &[1, 2, 3, 4], &[2, 5, 6]];
        let error = build(&horseshoe(), &halves, Some(4)).unwrap_err();
        assert!(matches!(
            error,
            MtaError::TooLarge {
                size: 5,
                most: 4,
                ..
            }
        ));
        assert!(error.to_string().contains("atoms 1 and 5"), "{error}");
        assert!(build(&horseshoe(), &halves, Some(5)).is_ok());
    }

    #[test]
    fn impossible_fragments_are_errors() {
        let m = octane();
        let split = build(&m, &[&[0, 1, 2]], None).unwrap_err();
        assert_eq!(
            split,
            MtaError::SplitUnit {
                kept: 0,
                removed: 8
            }
        );
        assert!(split.to_string().contains("atoms 1 and 9"), "{split}");
        let beyond = build(&m, &[&[0, 26]], None).unwrap_err();
        assert_eq!(
            beyond,
            MtaError::NoSuchAtom {
                atom: 26,
                atoms: 26
            }
        );
        assert!(matches!(
            build(&m, &[], None),
            Err(MtaError::WrongCount { count: 0, .. })
        ));
    }

    #[test]
    fn id_depends_on_the_terms_only() {
        let m = cross();
        let id = |mains: &[&[usize]]| build(&m, mains, None).unwrap().id();
        let one = id(&[&[0, 1, 2], &[0, 1, 3, 4]]);
        assert_eq!(one, id(&[&[0, 1, 3, 4], &[0, 1, 2], &[0, 1]]));
        assert_ne!(one, id(&[&[0, 1, 2], &[0, 2, 3, 4]]));
        assert_eq!(one, 0x96c3_68cc_7ca9_8980);
    }
}
