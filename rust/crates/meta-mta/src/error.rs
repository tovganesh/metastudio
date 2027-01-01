use meta_mol::MolError;
use thiserror::Error;

/// Why a molecule cannot be divided as asked.
///
/// Atom indices in the fields count from 0. Messages count from 1, as files and viewers do.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum MtaError {
    #[error(
        "{what} is counted {count} times instead of once; the fragments together must hold every \
         atom and every bond, which a higher R-goodness ensures"
    )]
    WrongCount { what: String, count: i32 },
    #[error(
        "{what} has {size} atoms, more than the limit of {most}; allow at least {enough} atoms, or \
         ask for a lower R-goodness"
    )]
    TooLarge {
        what: String,
        size: usize,
        most: usize,
        /// A limit that is expected to do.
        enough: usize,
    },
    #[error(
        "a fragment separates atoms {} and {}, which belong together; put both into the same \
         fragments", kept + 1, removed + 1
    )]
    SplitUnit { kept: usize, removed: usize },
    #[error("a fragment has atom {}, but the molecule has only {atoms}", atom + 1)]
    NoSuchAtom { atom: usize, atoms: usize },
    #[error("R-goodness must be a positive number, such as 4 Å")]
    BadGoodness,
    /// A calculation failed, also with more careful settings.
    #[error(
        "the calculation of term {number}, with atoms {}, failed: {reason}",
        ranges(atoms)
    )]
    Term {
        /// Counted from 1.
        number: usize,
        atoms: Vec<usize>,
        reason: String,
    },
    #[error(
        "term {number}, with atoms {}, cannot be computed: {reason}; a charge or unpaired electron \
         may be on the wrong atom",
        ranges(atoms)
    )]
    UnfitTerm {
        /// Counted from 1.
        number: usize,
        atoms: Vec<usize>,
        reason: String,
    },
    /// A calculation for second derivatives.
    #[error("the calculation with atom {} moved failed: {reason}", atom + 1)]
    Moved { atom: usize, reason: String },
    #[error(
        "second derivatives need the same model at all geometries, but it changed in between, for \
         example its fragments"
    )]
    SurfaceChanged,
    #[error("cannot find vibrations from these second derivatives: {0}")]
    SecondDerivatives(String),
    #[error("a multiplicity of {multiplicity} needs the atoms that carry the unpaired electrons")]
    RadicalAtomsNeeded { multiplicity: u32 },
    #[error("the atoms that carry unpaired electrons need a multiplicity above 1")]
    NoUnpairedElectrons,
    #[error(
        "the unpaired electrons are on atoms {} and {}, which can end up in different fragments; \
         this is not supported, so compute the whole molecule instead", first + 1, second + 1
    )]
    RadicalAtomsApart { first: usize, second: usize },
    #[error(
        "the charged groups at atoms {} and {} are too close for a correction, but share no \
         fragment; ask for a higher R-goodness", first + 1, second + 1
    )]
    ChargesTooClose { first: usize, second: usize },
    #[error("the fragments are for another molecule")]
    OtherMolecule,
    #[error("{workers} workers cannot share {threads} threads; use 1 to {threads} workers")]
    Workers { workers: usize, threads: usize },
    #[error("cannot start threads: {0}")]
    Threads(String),
    /// The caller ended the run.
    #[error("stopped: {reason}")]
    Stopped { reason: String },
    #[error("cannot use the fragments in the file: {0}")]
    File(String),
    #[error(transparent)]
    Molecule(#[from] MolError),
}

/// Atoms as people write them, counted from 1, such as "1-3, 7".
fn ranges(atoms: &[usize]) -> String {
    let runs = atoms.chunk_by(|a, b| a + 1 == *b);
    let texts: Vec<String> = runs
        .map(|run| match run {
            [atom] => (atom + 1).to_string(),
            _ => format!("{}-{}", run[0] + 1, run[run.len() - 1] + 1),
        })
        .collect();
    texts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoms_are_written_as_ranges() {
        assert_eq!(ranges(&[0, 1, 2, 6, 8, 9]), "1-3, 7, 9-10");
        assert_eq!(ranges(&[4]), "5");
    }
}
