use super::{atom, number, parse_error};
use crate::{Bond, BondOrder, MolError, Molecule};

const COUNTS_LINE: usize = 3;

/// Reads the first record of a V2000 SDF or MOL file, with its bonds and charge.
///
/// Fields have fixed widths: with 100 or more atoms, neighbouring numbers touch.
pub fn read_sdf(text: &str, multiplicity: u32) -> Result<Molecule, MolError> {
    read_sdf_with_charge(text, None, multiplicity)
}

/// As [`read_sdf`], with a charge that replaces the one in the file.
pub(super) fn read_sdf_with_charge(
    text: &str,
    charge: Option<i32>,
    multiplicity: u32,
) -> Result<Molecule, MolError> {
    let lines: Vec<&str> = text.lines().collect();
    let line = |index: usize, what: &str| {
        lines
            .get(index)
            .copied()
            .ok_or_else(|| parse_error(index, format!("the file ends before {what}")))
    };

    let counts = line(COUNTS_LINE, "its counts line")?;
    if counts.contains("V3000") {
        return Err(parse_error(
            COUNTS_LINE,
            "V3000 files are not supported; save the molecule as V2000",
        ));
    }
    let atom_count: usize = number(COUNTS_LINE, counts.get(0..3), "the number of atoms")?;
    let bond_count: usize = number(COUNTS_LINE, counts.get(3..6), "the number of bonds")?;
    let first_atom = COUNTS_LINE + 1;
    let first_bond = first_atom + atom_count;
    let first_property = first_bond + bond_count;

    let mut atoms = Vec::new();
    let mut atom_block_charges = Vec::new();
    for index in first_atom..first_bond {
        let text = line(index, "its last atom")?;
        let symbol = text.get(31..34).or(text.get(31..)).unwrap_or("").trim();
        let xyz = [text.get(0..10), text.get(10..20), text.get(20..30)];
        atoms.push(atom(index, symbol, xyz)?);
        atom_block_charges.push(match text.get(36..39).map_or("", str::trim) {
            // 4 marks a radical, which has no charge.
            "" | "0" | "4" => 0,
            "1" => 3,
            "2" => 2,
            "3" => 1,
            "5" => -1,
            "6" => -2,
            "7" => -3,
            other => {
                let message = format!("unknown charge code \"{other}\"");
                return Err(parse_error(index, message));
            }
        });
    }

    let mut bonds = Vec::new();
    for index in first_bond..first_property {
        let text = line(index, "its last bond")?;
        let i = atom_index(index, text.get(0..3), atom_count)?;
        let j = atom_index(index, text.get(3..6), atom_count)?;
        if i == j {
            let message = format!("atom {} is bonded to itself", i + 1);
            return Err(parse_error(index, message));
        }
        let order = match text.get(6..9).or(text.get(6..)).map_or("", str::trim) {
            "1" => BondOrder::Single,
            "2" => BondOrder::Double,
            "3" => BondOrder::Triple,
            "4" => BondOrder::Aromatic,
            other => {
                let message = format!("bond type \"{other}\" is not supported; use 1 to 4");
                return Err(parse_error(index, message));
            }
        };
        bonds.push(Bond { i, j, order });
    }

    // Any charge or radical line replaces every charge in the atom block.
    let mut listed_charges = None;
    for index in first_property.. {
        let text = line(index, "its M  END line")?;
        if text.starts_with("M  END") {
            break;
        }
        if text.starts_with("M  RAD") {
            listed_charges.get_or_insert_with(|| vec![0; atom_count]);
        } else if let Some(entries) = text.strip_prefix("M  CHG") {
            let charges = listed_charges.get_or_insert_with(|| vec![0; atom_count]);
            charge_line(index, entries, charges)?;
        }
    }

    let charges: Vec<i32> = listed_charges.unwrap_or(atom_block_charges);
    let charge = charge.unwrap_or_else(|| charges.iter().sum());
    let molecule = Molecule::new(atoms, charge, multiplicity)?;
    Ok(molecule.with_bonds(bonds).with_formal_charges(charges))
}

/// Reads a charge line: a count, then pairs of atom number and charge.
fn charge_line(index: usize, entries: &str, charges: &mut [i32]) -> Result<(), MolError> {
    let mut fields = entries.split_whitespace();
    let count: usize = number(index, fields.next(), "the number of charges")?;
    for _ in 0..count {
        let atom = atom_index(index, fields.next(), charges.len())?;
        // The format allows -15 to 15.
        let charge: i8 = number(index, fields.next(), "a charge")?;
        charges[atom] += i32::from(charge);
    }
    Ok(())
}

/// Reads an atom number, counted from 1 in the file and from 0 here.
fn atom_index(index: usize, text: Option<&str>, atom_count: usize) -> Result<usize, MolError> {
    let atom: usize = number(index, text, "an atom number")?;
    if atom == 0 || atom > atom_count {
        let message = format!("atom {atom} does not exist; the file has {atom_count}");
        return Err(parse_error(index, message));
    }
    Ok(atom - 1)
}
