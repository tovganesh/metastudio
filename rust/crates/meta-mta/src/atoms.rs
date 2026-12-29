use std::cmp::Ordering;

/// A set of atoms, counted from 0. Sets are ordered as the lists of their atoms.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AtomSet {
    /// One bit for each atom. The last word is never zero, so that equal sets are equal here.
    words: Vec<u64>,
}

impl AtomSet {
    pub fn len(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn contains(&self, atom: usize) -> bool {
        let word = self.words.get(atom / 64).copied().unwrap_or(0);
        word >> (atom % 64) & 1 == 1
    }

    /// Whether every atom of `other` is here too.
    pub fn contains_all(&self, other: &Self) -> bool {
        self.words.len() >= other.words.len() && self.zip(other).all(|(a, b)| b & !a == 0)
    }

    pub fn union(&self, other: &Self) -> Self {
        let (long, short) = if self.words.len() < other.words.len() {
            (other, self)
        } else {
            (self, other)
        };
        let mut words = long.words.clone();
        for (word, more) in words.iter_mut().zip(&short.words) {
            *word |= more;
        }
        Self { words }
    }

    pub fn intersection(&self, other: &Self) -> Self {
        let mut words: Vec<u64> = self.zip(other).map(|(a, b)| a & b).collect();
        while words.last() == Some(&0) {
            words.pop();
        }
        Self { words }
    }

    /// The number of atoms in both.
    pub fn shared(&self, other: &Self) -> usize {
        self.zip(other)
            .map(|(a, b)| (a & b).count_ones() as usize)
            .sum()
    }

    /// The atoms in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(k, &word)| {
            let mut left = word;
            std::iter::from_fn(move || {
                let bit = left.trailing_zeros() as usize;
                // Clears the lowest bit; nothing is left after the last one.
                left &= left.checked_sub(1)?;
                Some(64 * k + bit)
            })
        })
    }

    fn zip(&self, other: &Self) -> impl Iterator<Item = (u64, u64)> {
        self.words.iter().copied().zip(other.words.iter().copied())
    }
}

impl FromIterator<usize> for AtomSet {
    fn from_iter<T: IntoIterator<Item = usize>>(atoms: T) -> Self {
        let mut words = Vec::new();
        for atom in atoms {
            let word = atom / 64;
            if word >= words.len() {
                words.resize(word + 1, 0);
            }
            words[word] |= 1 << (atom % 64);
        }
        Self { words }
    }
}

impl Ord for AtomSet {
    fn cmp(&self, other: &Self) -> Ordering {
        self.iter().cmp(other.iter())
    }
}

impl PartialOrd for AtomSet {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::Random;
    use std::collections::BTreeSet;

    #[test]
    fn behaves_like_a_set() {
        let mut random = Random(7);
        for _ in 0..500 {
            let mut draw = || -> BTreeSet<usize> {
                let highest = [5, 64, 65, 200][random.below(4)];
                (0..random.below(9))
                    .map(|_| random.below(highest))
                    .collect()
            };
            let (a, b) = (draw(), draw());
            let set = |s: &BTreeSet<usize>| s.iter().copied().collect::<AtomSet>();
            let (x, y) = (set(&a), set(&b));
            assert!(x.iter().eq(a.iter().copied()));
            assert_eq!((x.len(), x.is_empty()), (a.len(), a.is_empty()));
            assert_eq!(x.union(&y), set(&(&a | &b)));
            assert_eq!(x.intersection(&y), set(&(&a & &b)));
            assert_eq!(x.shared(&y), (&a & &b).len());
            assert_eq!(x.contains_all(&y), a.is_superset(&b));
            assert_eq!(x.cmp(&y), a.iter().cmp(b.iter()));
            for atom in [0, 4, 63, 64, 199, 9999] {
                assert_eq!(x.contains(atom), a.contains(&atom));
            }
        }
    }
}
