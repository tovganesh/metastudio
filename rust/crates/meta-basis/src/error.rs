use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum BasisError {
    #[error("unknown basis set \"{name}\"; choose one of: {}", available.join(", "))]
    UnknownBasis {
        name: String,
        available: &'static [&'static str],
    },
    #[error("{basis} has no functions for {symbol}; choose a basis set that includes it")]
    MissingElement {
        basis: &'static str,
        symbol: &'static str,
    },
}
