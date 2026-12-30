use crate::{Element, MolError};

/// Atoms closer than this, in bohr, are taken to be an error in the input.
const COINCIDENT: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atom {
    pub element: Element,
    /// In bohr.
    pub position: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BondOrder {
    Single,
    Double,
    Triple,
    Aromatic,
}

/// A bond between two atoms, counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bond {
    pub i: usize,
    pub j: usize,
    pub order: BondOrder,
}

/// A set of atoms with a charge and spin that can exist.
#[derive(Clone, Debug, PartialEq)]
pub struct Molecule {
    atoms: Vec<Atom>,
    charge: i32,
    multiplicity: u32,
    bonds: Vec<Bond>,
    formal_charges: Vec<i32>,
}

impl Molecule {
    pub fn new(atoms: Vec<Atom>, charge: i32, multiplicity: u32) -> Result<Self, MolError> {
        if atoms.is_empty() {
            return Err(MolError::Empty);
        }
        check_positions(&atoms)?;
        let molecule = Self {
            atoms,
            charge,
            multiplicity,
            bonds: Vec::new(),
            formal_charges: Vec::new(),
        };
        let electrons = molecule.electron_count();
        if electrons <= 0 {
            return Err(MolError::NoElectrons);
        }
        let unpaired = i64::from(multiplicity) - 1;
        if unpaired < 0 || unpaired > electrons || (electrons - unpaired) % 2 != 0 {
            return Err(MolError::BadMultiplicity {
                electrons: electrons as usize,
                multiplicity,
            });
        }
        Ok(molecule)
    }

    /// Attaches bonds read from a file. The reader has checked the indices.
    pub(crate) fn with_bonds(mut self, bonds: Vec<Bond>) -> Self {
        self.bonds = bonds;
        self
    }

    /// Attaches the charge of every atom.
    pub(crate) fn with_formal_charges(mut self, charges: Vec<i32>) -> Self {
        self.formal_charges = charges;
        self
    }

    pub fn atoms(&self) -> &[Atom] {
        &self.atoms
    }

    pub fn charge(&self) -> i32 {
        self.charge
    }

    pub fn multiplicity(&self) -> u32 {
        self.multiplicity
    }

    /// Numbers of alpha and beta electrons.
    pub fn electrons(&self) -> (usize, usize) {
        let total = self.electron_count() as usize;
        let unpaired = self.multiplicity as usize - 1;
        let beta = (total - unpaired) / 2;
        (beta + unpaired, beta)
    }

    /// Bonds given by the file the molecule came from or found by
    /// [`with_connectivity`](Self::with_connectivity), else empty.
    pub fn bonds(&self) -> &[Bond] {
        &self.bonds
    }

    /// The charge assigned to each atom, from the same sources as the bonds; empty if unknown.
    pub fn formal_charges(&self) -> &[i32] {
        &self.formal_charges
    }

    pub fn nuclear_repulsion(&self) -> f64 {
        let mut energy = 0.0;
        for (i, a) in self.atoms.iter().enumerate() {
            for b in &self.atoms[..i] {
                energy += charge_product(a, b) / distance(a.position, b.position);
            }
        }
        energy
    }

    /// Derivative of the nuclear repulsion with respect to each position.
    pub fn nuclear_repulsion_gradient(&self) -> Vec<[f64; 3]> {
        let mut gradient = vec![[0.0; 3]; self.atoms.len()];
        for (i, a) in self.atoms.iter().enumerate() {
            for (j, b) in self.atoms[..i].iter().enumerate() {
                let r = distance(a.position, b.position);
                let factor = -charge_product(a, b) / (r * r * r);
                for axis in 0..3 {
                    let g = factor * (a.position[axis] - b.position[axis]);
                    gradient[i][axis] += g;
                    gradient[j][axis] -= g;
                }
            }
        }
        gradient
    }

    /// The same molecule with its atoms moved.
    pub fn with_positions(&self, p: &[[f64; 3]]) -> Result<Self, MolError> {
        if p.len() != self.atoms.len() {
            return Err(MolError::AtomCount {
                expected: self.atoms.len(),
                found: p.len(),
            });
        }
        let mut moved = self.clone();
        for (atom, &position) in moved.atoms.iter_mut().zip(p) {
            atom.position = position;
        }
        check_positions(&moved.atoms)?;
        Ok(moved)
    }

    fn electron_count(&self) -> i64 {
        let protons: i64 = self.atoms.iter().map(|a| i64::from(a.element.z())).sum();
        protons - i64::from(self.charge)
    }
}

fn check_positions(atoms: &[Atom]) -> Result<(), MolError> {
    for (j, b) in atoms.iter().enumerate() {
        if !b.position.iter().all(|x| x.is_finite()) {
            return Err(MolError::NotFinite { atom: j });
        }
        for (i, a) in atoms[..j].iter().enumerate() {
            let distance = distance(a.position, b.position);
            if distance < COINCIDENT {
                return Err(MolError::CoincidentAtoms { i, j, distance });
            }
        }
    }
    Ok(())
}

fn charge_product(a: &Atom, b: &Atom) -> f64 {
    f64::from(a.element.z()) * f64::from(b.element.z())
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let square: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
    square.sqrt()
}
