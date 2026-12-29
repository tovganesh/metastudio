//! How far every atom's surroundings reach inside its fragment.

use meta_mol::Molecule;

use crate::AtomSet;
use crate::caps::distance;

/// R-goodness, in bohr.
///
/// For an atom in a fragment it is the distance to the nearest atom outside that fragment, and
/// infinite if the fragment holds the whole molecule. The best fragment counts for each atom.
#[derive(Clone, Debug, PartialEq)]
pub struct Goodness {
    pub each: Vec<f64>,
    /// Of all atoms.
    pub lowest: f64,
    /// Of the atoms that do not have exactly one bond, or of all atoms if there are no others.
    pub lowest_without_pendant: f64,
}

impl Goodness {
    pub(crate) fn new(m: &Molecule, mains: &[AtomSet]) -> Self {
        let atoms = m.atoms();
        let mut each = vec![0.0_f64; atoms.len()];
        for main in mains {
            let outside: Vec<[f64; 3]> = (0..atoms.len())
                .filter(|&i| !main.contains(i))
                .map(|i| atoms[i].position)
                .collect();
            for i in main.iter() {
                let nearest = outside
                    .iter()
                    .map(|&p| distance(atoms[i].position, p))
                    .fold(f64::INFINITY, f64::min);
                each[i] = each[i].max(nearest);
            }
        }

        let mut bonds = vec![0; atoms.len()];
        for bond in m.bonds() {
            bonds[bond.i] += 1;
            bonds[bond.j] += 1;
        }
        let lowest = each.iter().copied().fold(f64::INFINITY, f64::min);
        let others = each.iter().zip(&bonds).filter(|&(_, &bonds)| bonds != 1);
        let lowest_without_pendant = others.map(|(&r, _)| r).reduce(f64::min).unwrap_or(lowest);
        Self {
            each,
            lowest,
            lowest_without_pendant,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Units;
    use crate::samples::{octane, xyz};
    use approx::assert_abs_diff_eq;
    use meta_mol::BOHR_IN_ANGSTROM;

    #[test]
    fn goodness_of_a_chain() {
        let m = octane();
        let units = Units::new(&m);
        let carbons = |range: std::ops::Range<usize>| units.whole(&range.collect());
        let g = Goodness::new(&m, &[carbons(0..4), carbons(2..6), carbons(4..8)]);
        // In ångström: carbon atoms, the first hydrogen beside each, and those at the ends.
        let expected = [6.0, 4.5, 3.0, 3.0, 3.0, 3.0, 4.5, 6.0];
        for (k, r) in expected.into_iter().enumerate() {
            assert_abs_diff_eq!(g.each[k] * BOHR_IN_ANGSTROM, r, epsilon = 1e-9);
            assert_abs_diff_eq!(g.each[8 + 2 * k] * BOHR_IN_ANGSTROM, r, epsilon = 1e-9);
        }
        assert_abs_diff_eq!(g.each[24] * BOHR_IN_ANGSTROM, 7.1, epsilon = 1e-9);
        assert_abs_diff_eq!(g.lowest * BOHR_IN_ANGSTROM, 3.0, epsilon = 1e-9);

        let whole = Goodness::new(&m, &[(0..26).collect()]);
        assert_eq!(whole.lowest, f64::INFINITY);
        assert_eq!(whole.lowest_without_pendant, f64::INFINITY);
    }

    #[test]
    fn pendant_atoms_can_be_left_out() {
        // Two water molecules; hydrogens 2 and 5 are 3 Å apart.
        let m = xyz(
            "6\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\nO 4.92 0 0\nH 3.96 0 0\nH 5.16 0.93 0\n",
        );
        let g = Goodness::new(&m, &[(0..3).collect(), (3..6).collect()]);
        assert_abs_diff_eq!(g.lowest * BOHR_IN_ANGSTROM, 3.0, epsilon = 1e-9);
        assert_abs_diff_eq!(
            g.lowest_without_pendant * BOHR_IN_ANGSTROM,
            3.96,
            epsilon = 1e-9
        );
    }
}
