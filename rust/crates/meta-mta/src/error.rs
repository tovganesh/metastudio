use meta_mol::MolError;
use thiserror::Error;

/// Why a molecule cannot be divided as asked.
///
/// Atom indices in the fields count from 0. Messages count from 1, as files and viewers do.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum MtaError {
    #[error(
        "{what} is counted {count} times instead of once; the fragments together must hold every \
         atom and every bond"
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
    #[error("cannot use the fragments in the file: {0}")]
    File(String),
    #[error(transparent)]
    Molecule(#[from] MolError),
}
