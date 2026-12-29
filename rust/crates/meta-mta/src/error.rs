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
}
