//! Groups of atoms that are never separated.

use meta_mol::{BondOrder, Molecule};

use crate::AtomSet;

/// Rings of up to this many atoms are not cut.
const LARGEST_RING: usize = 8;

const HYDROGEN: u8 = 1;
/// Oxygen, sulfur and selenium.
const CHALCOGENS: [u8; 3] = [8, 16, 34];

/// Groups of atoms that are never separated, and the single bonds between them.
///
/// These hold atoms together: bonds to hydrogen, multiple bonds, bonds in rings of up to 8 atoms,
/// and the bond of an oxygen with no other neighbour, as in a carboxylate or nitro group.
#[derive(Clone, Debug)]
pub struct Units {
    sets: Vec<AtomSet>,
    /// The index in `sets` for each atom.
    of_atom: Vec<usize>,
    /// Pairs of atoms whose bond may be cut.
    between: Vec<(usize, usize)>,
}

impl Units {
    /// The molecule must have its [connectivity](Molecule::with_connectivity). Atoms without
    /// bonds are units of their own.
    pub fn new(m: &Molecule) -> Self {
        let atoms = m.atoms();
        let mut neighbours = vec![0; atoms.len()];
        for bond in m.bonds() {
            neighbours[bond.i] += 1;
            neighbours[bond.j] += 1;
        }
        let is_held = |i: usize| {
            let z = atoms[i].element.z();
            z == HYDROGEN || (CHALCOGENS.contains(&z) && neighbours[i] == 1)
        };

        // Each unit is known by its lowest atom.
        let mut lowest: Vec<usize> = (0..atoms.len()).collect();
        let mut free = Vec::new();
        for bond in m.bonds() {
            let (i, j) = (bond.i, bond.j);
            let held = bond.order != BondOrder::Single
                || is_held(i)
                || is_held(j)
                || m.in_small_ring(bond, LARGEST_RING);
            if !held {
                free.push((i, j));
                continue;
            }
            let (a, b) = (lowest[i].min(lowest[j]), lowest[i].max(lowest[j]));
            for unit in lowest.iter_mut().filter(|unit| **unit == b) {
                *unit = a;
            }
        }

        let mut names = lowest.clone();
        names.sort_unstable();
        names.dedup();
        let sets = names
            .iter()
            .map(|name| (0..atoms.len()).filter(|&i| lowest[i] == *name).collect())
            .collect();
        let of_atom: Vec<usize> = lowest
            .iter()
            .map(|&name| names.partition_point(|&n| n < name))
            .collect();
        // Other bonds may hold the two atoms together after all.
        free.retain(|&(i, j)| of_atom[i] != of_atom[j]);
        Self {
            sets,
            of_atom,
            between: free,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &AtomSet> {
        self.sets.iter()
    }

    /// The unit that holds an atom.
    pub fn of(&self, atom: usize) -> &AtomSet {
        &self.sets[self.of_atom[atom]]
    }

    /// The atoms with all others of their units.
    pub fn whole(&self, atoms: &AtomSet) -> AtomSet {
        let mut units: Vec<usize> = atoms.iter().map(|atom| self.of_atom[atom]).collect();
        units.sort_unstable();
        units.dedup();
        units
            .iter()
            .flat_map(|&unit| self.sets[unit].iter())
            .collect()
    }

    /// The bonds from these atoms to others, as pairs of the atom inside and the one outside, in
    /// ascending order.
    pub fn cuts(&self, atoms: &AtomSet) -> Vec<(usize, usize)> {
        let mut cuts: Vec<(usize, usize)> = self
            .between
            .iter()
            .flat_map(|&(i, j)| [(i, j), (j, i)])
            .filter(|&(kept, removed)| atoms.contains(kept) && !atoms.contains(removed))
            .collect();
        cuts.sort_unstable();
        cuts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{GLYCINE_ZWITTERION, benchmark, xyz};

    fn sizes(units: &Units) -> (usize, usize) {
        let largest = units.iter().map(AtomSet::len).max().unwrap();
        (units.iter().count(), largest)
    }

    #[test]
    fn units_of_known_molecules() {
        for (name, count, largest) in [
            ("alpha-tocopherol", 22, None),
            ("taxol", 25, Some(30)),
            ("cholesterol", 12, Some(39)),
            ("alpha-cyclodextrin", 36, None),
        ] {
            let m = benchmark(name);
            let units = Units::new(&m);
            let (found, size) = sizes(&units);
            assert_eq!((found, size), (count, largest.unwrap_or(size)), "{name}");
            // Every atom is in exactly the unit it is said to be in.
            for atom in 0..m.atoms().len() {
                let holding: Vec<_> = units.iter().filter(|u| u.contains(atom)).collect();
                assert_eq!(holding, [units.of(atom)]);
            }
        }
    }

    #[test]
    fn cuts_are_the_bonds_that_leave() {
        // Propane: three units.
        let m = xyz(
            "11\n\nC 0 0 0\nC 1.53 0 0\nC 2.04 1.44 0\nH -0.36 -1.03 0\nH -0.36 0.51 0.89\n\
             H -0.36 0.51 -0.89\nH 1.89 -0.53 0.88\nH 1.89 -0.53 -0.88\nH 3.13 1.44 0\n\
             H 1.68 1.96 0.89\nH 1.68 1.96 -0.89\n",
        );
        let units = Units::new(&m);
        assert_eq!(sizes(&units), (3, 4));
        let middle = units.of(1).clone();
        assert_eq!(middle, [1, 6, 7].into_iter().collect());
        assert_eq!(units.cuts(&middle), [(1, 0), (1, 2)]);
        let end = units.whole(&[8].into_iter().collect());
        assert_eq!(end, [2, 8, 9, 10].into_iter().collect());
        assert_eq!(units.cuts(&end), [(2, 1)]);
        assert_eq!(units.cuts(&end.union(&middle)), [(1, 0)]);
        assert_eq!(units.cuts(&(0..11).collect()), []);
    }

    /// The oxygens of carboxylate, nitro and sulfone groups stay, although files may give them
    /// single bonds. With a cap in place of the rest they would be another group.
    #[test]
    fn oxygen_with_one_neighbour_is_not_cut_off() {
        let glycine = xyz(GLYCINE_ZWITTERION);
        assert_eq!(*Units::new(&glycine).of(9), [7, 8, 9].into_iter().collect());

        let nitromethane = xyz(
            "7\n\nC 0 0 0\nN 1.49 0 0\nO 2.06 1.08 0\nO 2.06 -1.08 0\nH -0.35 1.03 0\n\
             H -0.35 -0.51 0.89\nH -0.35 -0.51 -0.89\n",
        );
        assert_eq!(
            *Units::new(&nitromethane).of(1),
            [1, 2, 3].into_iter().collect()
        );
        assert_eq!(sizes(&Units::new(&nitromethane)), (2, 4));

        let sulfone = xyz(
            "11\n\nS 0 0 0\nO 0 1.24 0.72\nO 0 -1.24 0.72\nC 1.38 0 -1.12\nC -1.38 0 -1.12\n\
             H 2.29 0 -0.52\nH 1.35 0.9 -1.74\nH 1.35 -0.9 -1.74\nH -2.29 0 -0.52\n\
             H -1.35 0.9 -1.74\nH -1.35 -0.9 -1.74\n",
        );
        assert_eq!(sizes(&Units::new(&sulfone)), (3, 4));
    }
}
