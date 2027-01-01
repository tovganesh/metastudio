//! What has to be computed: fragments, overlaps, and corrections for charged groups.

use std::collections::BTreeMap;

use meta_mol::{Atom, Molecule};

use crate::caps::hydrogen;
use crate::set::clash;
use crate::{AtomSet, Cap, FragmentSet, MtaError, TermKind, Units};

/// One calculation of the sum.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub kind: TermKind,
    pub atoms: AtomSet,
    pub coefficient: i32,
    pub caps: Vec<Cap>,
    /// The atoms in ascending order, then the caps.
    pub molecule: Molecule,
}

impl Part {
    /// The same calculation with the atoms of the whole molecule at these positions.
    pub fn at(&self, m: &Molecule) -> Result<Molecule, MtaError> {
        let atoms = self.atoms.iter().map(|i| m.atoms()[i].position);
        let caps = self.caps.iter().map(|cap| cap.position(m));
        let positions: Vec<[f64; 3]> = atoms.chain(caps).collect();
        Ok(self.molecule.with_positions(&positions)?)
    }
}

/// All calculations for a molecule, and the number of pairs of charged groups among them.
///
/// Groups that carry a charge and share no fragment do not feel each other in the sum over
/// fragments, so E(ij) - E(i) - E(j) is added for every two of them.
pub(crate) fn parts(
    m: &Molecule,
    units: &Units,
    set: &FragmentSet,
    radical_atoms: &[usize],
) -> Result<(Vec<Part>, usize), MtaError> {
    check_atoms(m, set)?;
    let radical = radical_unit(m, units, radical_atoms)?;

    let mut terms: BTreeMap<AtomSet, (TermKind, i32)> = BTreeMap::new();
    for term in set.terms() {
        let kind = if set.mains().contains(&term.atoms) {
            TermKind::Fragment
        } else {
            TermKind::Overlap
        };
        terms.insert(term.atoms.clone(), (kind, term.coefficient));
    }
    let charge = |set: &AtomSet| set.iter().map(|i| m.formal_charges()[i]).sum::<i32>();
    let charged: Vec<&AtomSet> = units.iter().filter(|unit| charge(unit) != 0).collect();
    let mut pairs = 0;
    for (k, &second) in charged.iter().enumerate() {
        for &first in &charged[..k] {
            let both = first.union(second);
            if set.mains().iter().any(|main| main.contains_all(&both)) {
                continue;
            }
            if clash(m, &caps(units, &both)).next().is_some() {
                let lowest = |set: &AtomSet| set.iter().next().unwrap_or(0);
                return Err(MtaError::ChargesTooClose {
                    first: lowest(first),
                    second: lowest(second),
                });
            }
            pairs += 1;
            for (atoms, by) in [(&both, 1), (first, -1), (second, -1)] {
                terms
                    .entry(atoms.clone())
                    .or_insert((TermKind::Charges, 0))
                    .1 += by;
            }
        }
    }
    terms.retain(|_, (_, coefficient)| *coefficient != 0);

    let parts = terms.into_iter().enumerate();
    let parts = parts.map(|(k, (atoms, (kind, coefficient)))| {
        let caps = caps(units, &atoms);
        let kept = atoms.iter().map(|i| m.atoms()[i]);
        let added = caps.iter().map(|cap| Atom {
            element: hydrogen(),
            position: cap.position(m),
        });
        let multiplicity = match radical {
            Some(unit) if atoms.contains_all(unit) => m.multiplicity(),
            _ => 1,
        };
        let molecule = Molecule::new(kept.chain(added).collect(), charge(&atoms), multiplicity);
        let molecule = molecule.map_err(|error| MtaError::UnfitTerm {
            number: k + 1,
            atoms: atoms.iter().collect(),
            reason: error.to_string(),
        })?;
        Ok(Part {
            kind,
            atoms,
            coefficient,
            caps,
            molecule,
        })
    });
    Ok((parts.collect::<Result<_, MtaError>>()?, pairs))
}

/// Refuses fragments of a molecule with another number of atoms.
pub(crate) fn check_atoms(m: &Molecule, set: &FragmentSet) -> Result<(), MtaError> {
    let atoms = m.atoms().len();
    let all = |main: &AtomSet| main.iter().all(|atom| atom < atoms);
    let covered = set.mains().iter().flat_map(AtomSet::iter);
    if !set.mains().iter().all(all) || covered.collect::<AtomSet>().len() != atoms {
        return Err(MtaError::OtherMolecule);
    }
    Ok(())
}

fn caps(units: &Units, atoms: &AtomSet) -> Vec<Cap> {
    let cuts = units.cuts(atoms).into_iter();
    cuts.map(|(kept, removed)| Cap { kept, removed }).collect()
}

/// The unit with the unpaired electrons.
fn radical_unit<'a>(
    m: &Molecule,
    units: &'a Units,
    radical_atoms: &[usize],
) -> Result<Option<&'a AtomSet>, MtaError> {
    let atoms = m.atoms().len();
    if let Some(&atom) = radical_atoms.iter().find(|&&atom| atom >= atoms) {
        return Err(MtaError::NoSuchAtom { atom, atoms });
    }
    let multiplicity = m.multiplicity();
    let Some(&first) = radical_atoms.first() else {
        return if multiplicity == 1 {
            Ok(None)
        } else {
            Err(MtaError::RadicalAtomsNeeded { multiplicity })
        };
    };
    if multiplicity == 1 {
        return Err(MtaError::NoUnpairedElectrons);
    }
    let unit = units.of(first);
    match radical_atoms.iter().find(|&&atom| !unit.contains(atom)) {
        Some(&second) => Err(MtaError::RadicalAtomsApart { first, second }),
        None => Ok(Some(unit)),
    }
}
