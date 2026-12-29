use thiserror::Error;

/// What is wrong with a molecule or a molecule file.
///
/// Atom indices in the fields count from 0. Messages count from 1, as files and viewers do.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum MolError {
    #[error("unknown element \"{0}\"; use a chemical symbol such as C or Cl")]
    UnknownElement(String),
    #[error("cannot read {path}: {message}")]
    Unreadable { path: String, message: String },
    #[error("cannot tell the format of {path}; name the file .xyz, .sdf or .mol")]
    UnknownFormat { path: String },
    #[error("cannot write {path}: {message}")]
    Unwritable { path: String, message: String },
    #[error("line {line}: {message}")]
    Parse { line: usize, message: String },
    #[error(
        "atoms {} and {} are only {distance:.4} bohr apart; remove one or correct its coordinates",
        i + 1, j + 1
    )]
    CoincidentAtoms { i: usize, j: usize, distance: f64 },
    #[error("atom {} has a coordinate that is not a finite number", atom + 1)]
    NotFinite { atom: usize },
    #[error(
        "multiplicity {multiplicity} is impossible with {electrons} electrons; \
         change the charge or the multiplicity"
    )]
    BadMultiplicity { electrons: usize, multiplicity: u32 },
    #[error("the molecule has no electrons; lower its charge")]
    NoElectrons,
    #[error("the molecule has no atoms")]
    Empty,
    #[error("expected positions for {expected} atoms, found {found}")]
    AtomCount { expected: usize, found: usize },
    #[error(
        "the charges of the atoms add up to {found}, but the molecule's charge is {expected}; \
         correct the charge, or give an SDF file with the charge of each atom"
    )]
    UnclearCharges { found: i32, expected: i32 },
}
