//! Hydrogen atoms that take the place of what a cut removes.

use meta_mol::{Element, Molecule};

/// A hydrogen atom on a cut bond, in place of the atom that is not in the fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    /// The atom of the fragment that holds the cap.
    pub kept: usize,
    /// The atom outside, towards which the cap points.
    pub removed: usize,
}

impl Cap {
    /// On the bond, at the sum of the covalent radii of the kept atom and hydrogen.
    pub fn position(&self, m: &Molecule) -> [f64; 3] {
        let (start, direction, _) = self.bond(m);
        let reach = self.reach(m);
        std::array::from_fn(|k| start[k] + reach * direction[k])
    }

    /// Adds the derivative with respect to the position of the cap to those of the two atoms that
    /// determine it.
    pub fn pass_back(&self, m: &Molecule, g: [f64; 3], total: &mut [[f64; 3]]) {
        let (_, direction, length) = self.bond(m);
        let along: f64 = (0..3).map(|k| g[k] * direction[k]).sum();
        let share = self.reach(m) / length;
        for k in 0..3 {
            let to_removed = share * (g[k] - along * direction[k]);
            total[self.removed][k] += to_removed;
            total[self.kept][k] += g[k] - to_removed;
        }
    }

    /// Where the bond starts, its direction and its length.
    fn bond(&self, m: &Molecule) -> ([f64; 3], [f64; 3], f64) {
        let start = m.atoms()[self.kept].position;
        let end = m.atoms()[self.removed].position;
        let length = distance(start, end);
        let direction = std::array::from_fn(|k| (end[k] - start[k]) / length);
        (start, direction, length)
    }

    fn reach(&self, m: &Molecule) -> f64 {
        m.atoms()[self.kept].element.covalent_radius() + hydrogen().covalent_radius()
    }
}

pub(crate) fn hydrogen() -> Element {
    Element::from_symbol("H").expect("hydrogen is an element")
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let square: f64 = (0..3).map(|k| (a[k] - b[k]).powi(2)).sum();
    square.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::xyz;
    use approx::assert_abs_diff_eq;
    use meta_mol::BOHR_IN_ANGSTROM;

    /// Methanol, with its carbon at 0 and its oxygen on the x axis.
    fn methanol() -> Molecule {
        xyz(
            "6\n\nC 0 0 0\nO 1.42 0 0\nH 1.74 0.9 0\nH -0.36 1.03 0\nH -0.36 -0.51 0.89\n\
             H -0.36 -0.51 -0.89\n",
        )
    }

    #[test]
    fn caps_are_on_the_bond() {
        let m = methanol();
        // Covalent radii in ångström: C 0.75, O 0.63, H 0.32.
        for (kept, removed, x) in [(0, 1, 0.75 + 0.32), (1, 0, 1.42 - 0.63 - 0.32)] {
            let position = Cap { kept, removed }.position(&m);
            assert_abs_diff_eq!(position[0] * BOHR_IN_ANGSTROM, x, epsilon = 1e-12);
            assert_abs_diff_eq!(position[1], 0.0);
            assert_abs_diff_eq!(position[2], 0.0);
        }
        let ethane = xyz(
            "8\n\nC 1 1 1\nC 1 1 2.53\nH 2.03 1 0.64\nH 0.49 1.89 0.64\nH 0.49 0.11 0.64\n\
             H -0.03 1 2.89\nH 1.51 1.89 2.89\nH 1.51 0.11 2.89\n",
        );
        for (kept, removed, z) in [(0, 1, 2.07), (1, 0, 1.46)] {
            let position = Cap { kept, removed }.position(&ethane);
            for (found, expected) in position.into_iter().zip([1.0, 1.0, z]) {
                assert_abs_diff_eq!(found * BOHR_IN_ANGSTROM, expected, epsilon = 1e-12);
            }
        }
    }

    /// For an energy that changes linearly with the position of the cap.
    #[test]
    fn passed_back_gradient_is_the_derivative() {
        let start: Vec<[f64; 3]> = methanol().atoms().iter().map(|a| a.position).collect();
        let mut turned = start.clone();
        turned[1] = [1.3, -1.9, 0.8];
        let m = methanol().with_positions(&turned).unwrap();
        let slope = [0.31, -0.74, 0.52];
        for cap in [
            Cap {
                kept: 0,
                removed: 1,
            },
            Cap {
                kept: 1,
                removed: 0,
            },
        ] {
            let mut gradient = vec![[0.0; 3]; 6];
            gradient[1][2] = 5.0;
            cap.pass_back(&m, slope, &mut gradient);
            // It adds to what is there.
            gradient[1][2] -= 5.0;
            for atom in 0..6 {
                for axis in 0..3 {
                    let energy = |by: f64| -> f64 {
                        let mut moved = turned.clone();
                        moved[atom][axis] += by;
                        let position = cap.position(&m.with_positions(&moved).unwrap());
                        (0..3).map(|k| slope[k] * position[k]).sum()
                    };
                    let numeric = (energy(1e-4) - energy(-1e-4)) / 2e-4;
                    assert_abs_diff_eq!(gradient[atom][axis], numeric, epsilon = 1e-8);
                }
            }
        }
    }
}
