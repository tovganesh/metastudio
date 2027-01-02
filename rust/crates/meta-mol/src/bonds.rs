//! Bonds and charges of atoms from the distances between them, and small rings.

use crate::molecule::distance;
use crate::near::near_pairs;
use crate::{Atom, Bond, BondOrder, MolError, Molecule};

/// Atoms are bonded if closer than this times the sum of their covalent radii.
const BONDED: f64 = 1.3;

/// A bond may be multiple if shorter than this times the sum of the covalent radii.
const MULTIPLE: f64 = 0.945;

const HYDROGEN: u8 = 1;
const CARBON: u8 = 6;
const NITROGEN: u8 = 7;
const OXYGEN: u8 = 8;

impl Molecule {
    /// Finds the bonds and the charge of every atom from distances, where the file gave none.
    ///
    /// All multiple bonds found this way are given as [`BondOrder::Double`], also triple and
    /// aromatic ones. It is an error if the charges do not add up to that of the molecule.
    pub fn with_connectivity(self) -> Result<Self, MolError> {
        match self.with_likely_connectivity() {
            (molecule, None) => Ok(molecule),
            (_, Some(reason)) => Err(reason),
        }
    }

    /// Like [`with_connectivity`](Self::with_connectivity), but keeps the bonds if the charges do
    /// not add up to that of the molecule. Then the atoms get none, and the reason comes along.
    pub fn with_likely_connectivity(mut self) -> (Self, Option<MolError>) {
        if self.bonds().is_empty() {
            let bonds = find_bonds(self.atoms());
            self = self.with_bonds(bonds);
        }
        if self.formal_charges().is_empty() {
            let charges = find_charges(&self);
            self = self.with_formal_charges(charges);
        }
        let found = self.formal_charges().iter().sum();
        let expected = self.charge();
        if found == expected {
            return (self, None);
        }
        let reason = MolError::UnclearCharges { found, expected };
        (self.with_formal_charges(Vec::new()), Some(reason))
    }

    /// Whether the bond belongs to a ring of at most `largest` atoms.
    pub fn in_small_ring(&self, bond: &Bond, largest: usize) -> bool {
        // Walks from one end to the other without using the bond itself.
        let mut reached = vec![false; self.atoms().len()];
        reached[bond.i] = true;
        for _ in 1..largest {
            let mut next = Vec::new();
            for other in self.bonds() {
                let is_bond = (other.i, other.j) == (bond.i, bond.j)
                    || (other.i, other.j) == (bond.j, bond.i);
                if !is_bond && reached[other.i] != reached[other.j] {
                    next.push(if reached[other.i] { other.j } else { other.i });
                }
            }
            if next.contains(&bond.j) {
                return true;
            }
            if next.is_empty() {
                return false;
            }
            for atom in next {
                reached[atom] = true;
            }
        }
        false
    }
}

fn find_bonds(atoms: &[Atom]) -> Vec<Bond> {
    let is_hydrogen = |i: usize| atoms[i].element.z() == HYDROGEN;
    // The distance over the sum of the covalent radii.
    let ratio = |i: usize, j: usize| {
        let radii = atoms[i].element.covalent_radius() + atoms[j].element.covalent_radius();
        distance(atoms[i].position, atoms[j].position) / radii
    };
    let mut pairs = Vec::new();
    let mut between_hydrogens = Vec::new();
    let mut neighbours = vec![0; atoms.len()];
    let points: Vec<[f64; 3]> = atoms.iter().map(|a| a.position).collect();
    let radii = atoms.iter().map(|a| a.element.covalent_radius());
    let furthest = 2.0 * BONDED * radii.fold(0.0, f64::max);
    for (i, j) in near_pairs(&points, furthest) {
        if ratio(i, j) >= BONDED {
            continue;
        }
        if is_hydrogen(i) && is_hydrogen(j) {
            between_hydrogens.push((i, j));
        } else {
            pairs.push((i, j));
            neighbours[i] += 1;
            neighbours[j] += 1;
        }
    }
    between_hydrogens.retain(|&(i, j)| neighbours[i] == 0 && neighbours[j] == 0);
    pairs.extend(between_hydrogens);

    let lacks_neighbours = |i: usize| neighbours[i] < usual_neighbours(atoms[i].element.z());
    let order = |i, j| {
        if lacks_neighbours(i) && lacks_neighbours(j) && ratio(i, j) < MULTIPLE {
            BondOrder::Double
        } else {
            BondOrder::Single
        }
    };
    let bond = |(i, j)| Bond {
        i,
        j,
        order: order(i, j),
    };
    pairs.into_iter().map(bond).collect()
}

/// The number of neighbours without multiple bonds, for elements that form them.
fn usual_neighbours(z: u8) -> usize {
    match z {
        6 | 14 => 4,
        5 | 7 => 3,
        8 | 16 => 2,
        15 => 5,
        _ => 0,
    }
}

/// Charges of ammonium and carboxylate groups. Others need a file that gives them.
fn find_charges(m: &Molecule) -> Vec<i32> {
    let mut neighbours = vec![Vec::new(); m.atoms().len()];
    for bond in m.bonds() {
        neighbours[bond.i].push(bond.j);
        neighbours[bond.j].push(bond.i);
    }
    let z = |i: usize| m.atoms()[i].element.z();
    let mut charges = vec![0; m.atoms().len()];
    for (i, around) in neighbours.iter().enumerate() {
        if z(i) == NITROGEN && around.len() == 4 {
            charges[i] = 1;
        }
        // Carbon dioxide has only the two oxygens.
        if z(i) == CARBON && around.len() == 3 {
            let bare = |&&o: &&usize| z(o) == OXYGEN && neighbours[o].len() == 1;
            let oxygens: Vec<usize> = around.iter().filter(bare).copied().collect();
            if let [_, last] = oxygens[..] {
                charges[last] = -1;
            }
        }
    }
    charges
}
