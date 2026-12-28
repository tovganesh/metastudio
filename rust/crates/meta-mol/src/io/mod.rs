mod sdf;
mod xyz;

pub use sdf::read_sdf;
pub use xyz::{read_xyz, write_xyz};

use std::path::Path;
use std::str::FromStr;

use crate::{Atom, BOHR_IN_ANGSTROM, Element, MolError, Molecule};

/// Reads a molecule from an XYZ, SDF or MOL file, told apart by the end of its name.
///
/// `charge` replaces the one in the file. Without it, an XYZ file is taken to be neutral.
pub fn read_file(
    path: &Path,
    charge: Option<i32>,
    multiplicity: u32,
) -> Result<Molecule, MolError> {
    let shown = path.display().to_string();
    let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
    let read = match extension.to_str() {
        Some("xyz") => |text: &str, charge: Option<i32>, multiplicity| {
            read_xyz(text, charge.unwrap_or(0), multiplicity)
        },
        Some("sdf" | "mol") => sdf::read_sdf_with_charge,
        _ => return Err(MolError::UnknownFormat { path: shown }),
    };
    let text = std::fs::read_to_string(path).map_err(|error| MolError::Unreadable {
        path: shown,
        message: error.to_string(),
    })?;
    read(&text, charge, multiplicity)
}

/// Writes an XYZ file, replacing one that exists. Its name must end in .xyz.
pub fn write_file(path: &Path, m: &Molecule, comment: &str) -> Result<(), MolError> {
    let failed = |message: String| MolError::Unwritable {
        path: path.display().to_string(),
        message,
    };
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xyz"))
    {
        return Err(failed("only .xyz files can be written".to_string()));
    }
    std::fs::write(path, write_xyz(m, comment)).map_err(|error| failed(error.to_string()))
}

/// An error at a line counted from 0, reported counted from 1.
fn parse_error(index: usize, message: impl Into<String>) -> MolError {
    MolError::Parse {
        line: index + 1,
        message: message.into(),
    }
}

/// Reads one number. `what` names it in the error message.
fn number<T: FromStr>(index: usize, text: Option<&str>, what: &str) -> Result<T, MolError> {
    let text = text.unwrap_or("").trim();
    text.parse()
        .map_err(|_| parse_error(index, format!("expected {what}, found \"{text}\"")))
}

/// Builds an atom from a symbol and three coordinates in ångström.
fn atom(index: usize, symbol: &str, xyz: [Option<&str>; 3]) -> Result<Atom, MolError> {
    let element =
        Element::from_symbol(symbol).map_err(|error| parse_error(index, error.to_string()))?;
    let mut position = [0.0; 3];
    for (slot, text) in position.iter_mut().zip(xyz) {
        let value: f64 = number(index, text, "a coordinate")?;
        if !value.is_finite() {
            return Err(parse_error(index, "a coordinate is not a finite number"));
        }
        *slot = value / BOHR_IN_ANGSTROM;
    }
    Ok(Atom { element, position })
}
