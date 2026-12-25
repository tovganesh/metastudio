use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum BasisError {
    #[error("unknown basis set \"{name}\"; choose one of: {}", available.join(", "))]
    UnknownBasis {
        name: String,
        available: &'static [&'static str],
    },
    #[error(
        "{basis} has no functions for {symbol}; choose another basis set \
         (the built-in ones cover at most H to Kr)"
    )]
    MissingElement {
        basis: &'static str,
        symbol: &'static str,
    },
}
