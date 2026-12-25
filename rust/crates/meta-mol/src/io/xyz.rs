use std::fmt::Write;

use super::{atom, number, parse_error};
use crate::{BOHR_IN_ANGSTROM, MolError, Molecule};

/// Reads the first frame of an XYZ file. Columns after the coordinates are ignored.
pub fn read_xyz(text: &str, charge: i32, multiplicity: u32) -> Result<Molecule, MolError> {
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().collect();
    let count: usize = number(0, lines.first().copied(), "the number of atoms")?;

    let mut atoms = Vec::new();
    for k in 0..count {
        let index = k + 2;
        let line = lines.get(index).ok_or_else(|| {
            parse_error(index, format!("the file ends after {k} of {count} atoms"))
        })?;
        let mut fields = line.split_whitespace();
        let symbol = fields.next().unwrap_or("");
        let xyz = [fields.next(), fields.next(), fields.next()];
        atoms.push(atom(index, symbol, xyz)?);
    }

    // Only another frame, which starts with its own count, may follow.
    let rest = lines.iter().enumerate().skip(atoms.len() + 2);
    if let Some((index, line)) = rest.into_iter().find(|(_, line)| !line.trim().is_empty())
        && line.trim().parse::<usize>().is_err()
    {
        return Err(parse_error(
            index,
            format!("unexpected text after the {count} atoms given by line 1"),
        ));
    }
    Molecule::new(atoms, charge, multiplicity)
}

/// Writes an XYZ file. Line breaks in the comment become spaces.
pub fn write_xyz(m: &Molecule, comment: &str) -> String {
    let comment = comment.replace(['\r', '\n'], " ");
    let mut text = format!("{}\n{comment}\n", m.atoms().len());
    for atom in m.atoms() {
        let [x, y, z] = atom.position.map(|c| c * BOHR_IN_ANGSTROM);
        let symbol = atom.element.symbol();
        writeln!(text, "{symbol:<2} {x:17.12} {y:17.12} {z:17.12}")
            .expect("writing to a String cannot fail");
    }
    text
}
