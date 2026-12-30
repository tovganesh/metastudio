//! Choosing fragments.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::rc::Rc;

use meta_mol::Molecule;

use crate::caps::distance;
use crate::set::without_contained;
use crate::{AtomSet, FragmentSet, MtaError, Units};

/// The smallest limit tried when none is given, and the step to the next, in atoms.
const FIRST_LIMIT: usize = 20;
const LIMIT_STEP: usize = 10;

/// How the time of a calculation grows with the size of the molecule, from timings of
/// Hartree-Fock gradients.
const COST_EXPONENT: f64 = 2.2;
/// The weight of a hydrogen atom or cap in the size, where other atoms count 1.
const HYDROGEN_WEIGHT: f64 = 1.0 / 6.0;

/// What is asked of the fragments.
#[derive(Clone, Debug, PartialEq)]
pub struct FragmentLimits {
    /// The lowest R-goodness allowed, in bohr.
    pub goodness: f64,
    /// The most atoms in a main fragment, without caps. If not given, the limit with the lowest
    /// [`relative_cost`] is found.
    pub most_atoms: Option<usize>,
}

/// Something that divides molecules.
pub trait Fragmenter: Send + Sync {
    fn fragment(&self, m: &Molecule, limits: &FragmentLimits) -> Result<FragmentSet, MtaError>;
}

/// Takes the surroundings of every atom up to the R-goodness asked for, then merges those that
/// share the most atoms.
#[derive(Clone, Copy, Debug, Default)]
pub struct SphereFragmenter;

impl Fragmenter for SphereFragmenter {
    fn fragment(&self, m: &Molecule, limits: &FragmentLimits) -> Result<FragmentSet, MtaError> {
        if !(limits.goodness.is_finite() && limits.goodness > 0.0) {
            return Err(MtaError::BadGoodness);
        }
        let m = &m.clone().with_connectivity()?;
        let units = &Units::new(m);
        let spheres = spheres(m, units, limits.goodness);
        match limits.most_atoms {
            Some(most) => limited(m, units, spheres, most),
            None => cheapest(m, units, spheres),
        }
    }
}

/// The estimated time to compute all terms, over that of the whole molecule.
pub fn relative_cost(m: &Molecule, set: &FragmentSet) -> f64 {
    let is_hydrogen = |atom: usize| m.atoms()[atom].element.z() == 1;
    let cost = |atoms: usize, hydrogens: usize| weight(atoms, hydrogens).powf(COST_EXPONENT);
    let atoms = m.atoms().len();
    let whole = cost(atoms, (0..atoms).filter(|&a| is_hydrogen(a)).count());
    let terms = set.terms().iter().zip(set.caps());
    let sum: f64 = terms
        .map(|(term, caps)| {
            let hydrogens = term.atoms.iter().filter(|&a| is_hydrogen(a)).count();
            cost(term.atoms.len() + caps.len(), hydrogens + caps.len())
        })
        .sum();
    sum / whole
}

/// The size of a molecule as far as it decides the time of a calculation.
pub(crate) fn size(m: &Molecule) -> f64 {
    let hydrogens = m.atoms().iter().filter(|a| a.element.z() == 1).count();
    weight(m.atoms().len(), hydrogens)
}

fn weight(atoms: usize, hydrogens: usize) -> f64 {
    (atoms - hydrogens) as f64 + HYDROGEN_WEIGHT * hydrogens as f64
}

/// The units within reach of each atom.
fn spheres(m: &Molecule, units: &Units, radius: f64) -> Vec<AtomSet> {
    let atoms = m.atoms();
    let around = |centre: usize| {
        let near = |&i: &usize| distance(atoms[centre].position, atoms[i].position) <= radius;
        units.whole(&(0..atoms.len()).filter(near).collect())
    };
    (0..atoms.len()).map(around).collect()
}

/// Fragments of at most `most` atoms, or an error that names a limit that works.
fn limited(
    m: &Molecule,
    units: &Units,
    spheres: Vec<AtomSet>,
    most: usize,
) -> Result<FragmentSet, MtaError> {
    let sizes = spheres.iter().map(AtomSet::len).enumerate();
    // The first of the largest.
    let (centre, size) = sizes.rev().max_by_key(|&(_, size)| size).unwrap_or((0, 0));
    let spheres = without_contained(spheres);
    let with_limit =
        |most: usize| FragmentSet::new(m, units, merged(m, spheres.clone(), most), Some(most));
    let (what, size) = if size > most {
        (format!("the fragment around atom {}", centre + 1), size)
    } else {
        match with_limit(most) {
            Err(MtaError::TooLarge { what, size, .. }) => (what, size),
            other => return other,
        }
    };
    // Each attempt allows more than the one before, and one fragment for everything always works.
    let mut enough = size;
    while let Err(MtaError::TooLarge { size, .. }) = with_limit(enough) {
        enough = size;
    }
    Err(MtaError::TooLarge {
        what,
        size,
        most,
        enough,
    })
}

/// The cheapest fragments of all size limits. Spheres above a limit stay as they are.
fn cheapest(m: &Molecule, units: &Units, spheres: Vec<AtomSet>) -> Result<FragmentSet, MtaError> {
    let atoms = m.atoms().len();
    let spheres = without_contained(spheres);
    let mut best: Option<(f64, FragmentSet)> = None;
    let mut last = Vec::new();
    // A limit that allows the whole molecule would always lead to it.
    let first = FIRST_LIMIT.min(atoms - 1);
    for most in (first..atoms).step_by(LIMIT_STEP) {
        let mains = merged(m, spheres.clone(), most);
        if last == mains {
            continue;
        }
        last.clone_from(&mains);
        let set = FragmentSet::new(m, units, mains, None)?;
        let cost = relative_cost(m, &set);
        if best.as_ref().is_none_or(|(least, _)| cost < *least) {
            best = Some((cost, set));
        }
    }
    let (_, set) = best.expect("a molecule has an atom, so at least one limit is tried");
    Ok(set)
}

/// Merges the two fragments that share the most atoms, as long as any two fit into the limit.
/// Of equal pairs, the one with the closest centres is taken, then the first.
fn merged(m: &Molecule, fragments: Vec<AtomSet>, most: usize) -> Vec<AtomSet> {
    let mut left: Vec<Rc<Placed>> = fragments.into_iter().map(|f| Placed::new(m, f)).collect();
    // Pairs stay in the queue when one of their fragments is gone, and are then passed over.
    let mut queue = BinaryHeap::new();
    for (k, second) in left.iter().enumerate() {
        queue.extend(left[..k].iter().filter_map(|f| Pair::new(f, second, most)));
    }
    while let Some(pair) = queue.pop() {
        if pair.first.gone.get() || pair.second.gone.get() {
            continue;
        }
        let union = Placed::new(m, pair.first.atoms.union(&pair.second.atoms));
        left.retain(|f| {
            f.gone.set(union.atoms.contains_all(&f.atoms));
            !f.gone.get()
        });
        queue.extend(left.iter().filter_map(|f| Pair::new(f, &union, most)));
        left.push(union);
    }
    left.iter().map(|f| f.atoms.clone()).collect()
}

/// A fragment with the centre of its atoms.
struct Placed {
    atoms: AtomSet,
    centre: [f64; 3],
    /// Whether it has become part of another.
    gone: Cell<bool>,
}

impl Placed {
    fn new(m: &Molecule, atoms: AtomSet) -> Rc<Self> {
        let mut sum = [0.0; 3];
        for atom in atoms.iter() {
            for k in 0..3 {
                sum[k] += m.atoms()[atom].position[k];
            }
        }
        Rc::new(Self {
            centre: sum.map(|x| x / atoms.len() as f64),
            atoms,
            gone: Cell::new(false),
        })
    }
}

/// Two fragments that may be merged. The greatest pair is merged first.
struct Pair {
    shared: usize,
    apart: f64,
    /// The one whose atoms come first.
    first: Rc<Placed>,
    second: Rc<Placed>,
}

impl Pair {
    /// None if they do not fit into the limit.
    fn new(a: &Rc<Placed>, b: &Rc<Placed>, most: usize) -> Option<Self> {
        let shared = a.atoms.shared(&b.atoms);
        if a.atoms.len() + b.atoms.len() - shared > most {
            return None;
        }
        let (first, second) = if a.atoms < b.atoms { (a, b) } else { (b, a) };
        Some(Self {
            shared,
            apart: distance(a.centre, b.centre),
            first: Rc::clone(first),
            second: Rc::clone(second),
        })
    }
}

impl Ord for Pair {
    fn cmp(&self, other: &Self) -> Ordering {
        let earlier = || other.first.atoms.cmp(&self.first.atoms);
        self.shared
            .cmp(&other.shared)
            .then_with(|| other.apart.total_cmp(&self.apart))
            .then_with(earlier)
            .then_with(|| other.second.atoms.cmp(&self.second.atoms))
    }
}

impl PartialOrd for Pair {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Pair {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Pair {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{Random, carbons};

    /// The rule of [`merged`] written plainly: all pairs are compared before each merge.
    fn merged_slowly(m: &Molecule, mut sets: Vec<AtomSet>, most: usize) -> Vec<AtomSet> {
        loop {
            sets = without_contained(sets);
            let mut best: Option<(usize, f64, AtomSet)> = None;
            for (k, a) in sets.iter().enumerate() {
                for b in &sets[k + 1..] {
                    let union = a.union(b);
                    let shared = a.intersection(b).len();
                    let centre = |set: &AtomSet| Placed::new(m, set.clone()).centre;
                    let apart = distance(centre(a), centre(b));
                    let better = |(s, d, _): &(usize, f64, AtomSet)| {
                        shared > *s || (shared == *s && apart < *d)
                    };
                    if union.len() <= most && best.as_ref().is_none_or(better) {
                        best = Some((shared, apart, union));
                    }
                }
            }
            match best {
                Some((_, _, union)) => sets.push(union),
                None => return sets,
            }
        }
    }

    #[test]
    fn merging_follows_the_rule() {
        // Atoms on a grid, so that many distances are equal.
        let grid = |k: usize| [k % 4, k / 4 % 4, k / 16].map(|x| 2.0 * x as f64);
        let m = carbons(&(0..32).map(grid).collect::<Vec<_>>(), &[]);
        let mut random = Random(5);
        for round in 0..400 {
            // Every other time single atoms and small limits, where the order of ties matters.
            let (count, largest, limits) = if round % 2 == 0 {
                (9, 7, 20)
            } else {
                (20, 1, 3)
            };
            let sets = (0..2 + random.below(count))
                .map(|_| {
                    let size = 1 + random.below(largest);
                    (0..size).map(|_| random.below(32)).collect()
                })
                .collect();
            let sets = without_contained(sets);
            let most = largest + 1 + random.below(limits);
            let mut found = merged(&m, sets.clone(), most);
            found.sort();
            assert_eq!(found, merged_slowly(&m, sets, most));
        }
    }
}
