//! Molecules and random numbers for tests.

use std::path::PathBuf;

use meta_mol::{Molecule, read_file, read_xyz};

pub(crate) const GLYCINE_ZWITTERION: &str = "10

N 2.1052 -1.1999 0.0000
H 1.7164 -1.6424 0.8327
H 1.8671 -0.2081 0.0000
H 1.7164 -1.6424 -0.8327
C 3.5572 -1.3525 0.0000
H 3.9728 -0.8796 -0.8898
H 3.9728 -0.8796 0.8898
C 3.9519 -2.8255 0.0000
O 3.0230 -3.6620 0.0000
O 5.1746 -3.0854 0.0000
";

pub(crate) fn benchmark(name: &str) -> Molecule {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../metastudio/benchmarks/molecules")
        .join(format!("{name}.sdf"));
    read_file(&path, None, 1).unwrap()
}

/// A neutral singlet in ångström, with bonds from distances.
pub(crate) fn xyz(text: &str) -> Molecule {
    read_xyz(text, 0, 1).unwrap().with_connectivity().unwrap()
}

/// Numbers that are the same in every run.
pub(crate) struct Random(pub u64);

impl Random {
    pub fn bits(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, limit: usize) -> usize {
        ((self.bits() >> 11) % limit as u64) as usize
    }
}

/// Carbon atoms at these positions in ångström, with exactly these single bonds.
pub(crate) fn carbons(positions: &[[f64; 3]], bonds: &[(usize, usize)]) -> Molecule {
    let mut text = format!(
        "\n\n\n{:3}{:3}  0  0  0  0  0  0  0  0999 V2000\n",
        positions.len(),
        bonds.len()
    );
    for [x, y, z] in positions {
        text += &format!("{x:10.4}{y:10.4}{z:10.4} C   0  0\n");
    }
    for (i, j) in bonds {
        text += &format!("{:3}{:3}  1\n", i + 1, j + 1);
    }
    meta_mol::read_sdf(&(text + "M  END\n"), 1).unwrap()
}

/// Octane, straightened: carbon atoms 1.5 Å apart on a line, then two hydrogens beside each of
/// them, then one at each end.
pub(crate) fn octane() -> Molecule {
    let mut text = String::from("26\n\n");
    for k in 0..8 {
        text += &format!("C {} 0 0\n", 1.5 * f64::from(k));
    }
    for k in 0..8 {
        let x = 1.5 * f64::from(k);
        text += &format!("H {x} 1.1 0\nH {x} -1.1 0\n");
    }
    xyz(&(text + "H -1.1 0 0\nH 11.6 0 0\n"))
}
