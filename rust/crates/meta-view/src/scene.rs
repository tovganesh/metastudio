//! What is drawn of a molecule: balls for atoms and sticks for bonds.

use glam::Vec3;
use meta_mol::{BOHR_IN_ANGSTROM, Bond, BondOrder, Molecule};

const HYDROGEN_RADIUS: f32 = 0.23;
const ATOM_RADIUS: f32 = 0.36;
const SINGLE_RADIUS: f32 = 0.13;
/// Each stick of a multiple bond.
const MULTIPLE_RADIUS: f32 = 0.07;
/// Between the middles of the sticks of a multiple bond.
const APART: f32 = 0.2;
const DASHES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub centre: Vec3,
    pub radius: f32,
    pub colour: [f32; 3],
    pub outlined: bool,
}

/// A stick whose two halves have the colours of their atoms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stick {
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
    pub colours: [[f32; 3]; 2],
}

/// What is shown, one entry for each atom. Atoms without an entry are visible and not picked.
#[derive(Clone, Copy, Debug)]
pub struct Look<'a> {
    pub visible: &'a [bool],
    pub picked: &'a [bool],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub balls: Vec<Ball>,
    pub sticks: Vec<Stick>,
    /// The atom of every ball.
    atoms: Vec<usize>,
}

impl Scene {
    /// A bond is shown if both of its atoms are visible.
    pub fn new(m: &Molecule, look: &Look) -> Self {
        let visible = |i: usize| look.visible.get(i).copied().unwrap_or(true);
        let centres: Vec<Vec3> = m
            .atoms()
            .iter()
            .map(|a| Vec3::from(a.position.map(|x| (x * BOHR_IN_ANGSTROM) as f32)))
            .collect();
        let atoms: Vec<usize> = (0..centres.len()).filter(|&i| visible(i)).collect();
        let ball = |&i: &usize| {
            let z = m.atoms()[i].element.z();
            Ball {
                centre: centres[i],
                radius: if z == 1 { HYDROGEN_RADIUS } else { ATOM_RADIUS },
                colour: colour(z),
                outlined: look.picked.get(i).copied().unwrap_or(false),
            }
        };
        let mut sticks = Vec::new();
        let around = neighbours(m);
        for bond in m.bonds().iter().filter(|b| visible(b.i) && visible(b.j)) {
            let colours = [bond.i, bond.j].map(|i| colour(m.atoms()[i].element.z()));
            add_bond(&mut sticks, bond, &centres, &around, colours);
        }
        Self {
            balls: atoms.iter().map(ball).collect(),
            sticks,
            atoms,
        }
    }

    /// The atom that a ball stands for.
    pub fn atom_of(&self, ball: usize) -> usize {
        self.atoms[ball]
    }

    /// The middle of all balls, and how far they reach from it.
    pub fn extent(&self) -> (Vec3, f32) {
        let Some(first) = self.balls.first() else {
            return (Vec3::ZERO, 1.0);
        };
        let (mut low, mut high) = (first.centre, first.centre);
        for ball in &self.balls {
            low = low.min(ball.centre);
            high = high.max(ball.centre);
        }
        let middle = (low + high) / 2.0;
        let reach = |ball: &Ball| ball.centre.distance(middle) + ball.radius;
        (middle, self.balls.iter().map(reach).fold(0.0, f32::max))
    }
}

/// Bonded atoms of every atom, those with a multiple bond to it first.
fn neighbours(m: &Molecule) -> Vec<Vec<usize>> {
    let mut around = vec![Vec::new(); m.atoms().len()];
    for multiple in [true, false] {
        for bond in m.bonds() {
            if (bond.order != BondOrder::Single) == multiple {
                around[bond.i].push(bond.j);
                around[bond.j].push(bond.i);
            }
        }
    }
    around
}

fn add_bond(
    sticks: &mut Vec<Stick>,
    bond: &Bond,
    centres: &[Vec3],
    around: &[Vec<usize>],
    colours: [[f32; 3]; 2],
) {
    let (from, to) = (centres[bond.i], centres[bond.j]);
    let side = match bond.order {
        BondOrder::Single => Vec3::ZERO,
        _ => APART * side_of(bond, centres, around),
    };
    let mut add = |shift: Vec3, radius: f32| {
        sticks.push(Stick {
            from: from + shift,
            to: to + shift,
            radius,
            colours,
        });
    };
    match bond.order {
        BondOrder::Single => add(Vec3::ZERO, SINGLE_RADIUS),
        BondOrder::Double => {
            add(side / 2.0, MULTIPLE_RADIUS);
            add(-side / 2.0, MULTIPLE_RADIUS);
        }
        BondOrder::Triple => {
            for shift in [side, Vec3::ZERO, -side] {
                add(shift, MULTIPLE_RADIUS);
            }
        }
        BondOrder::Aromatic => {
            add(-side / 2.0, MULTIPLE_RADIUS);
            // The dashes lie towards the neighbours in the ring.
            let at = |part: f32| from.lerp(to, part) + side / 2.0;
            for dash in 0..DASHES {
                let start = (dash as f32 + 0.2) / DASHES as f32;
                let end = (dash as f32 + 0.8) / DASHES as f32;
                sticks.push(Stick {
                    from: at(start),
                    to: at(end),
                    radius: MULTIPLE_RADIUS,
                    colours: [colours[usize::from(2 * dash >= DASHES)]; 2],
                });
            }
        }
    }
}

/// The direction across a bond, in the plane of its neighbours and towards the first of them.
fn side_of(bond: &Bond, centres: &[Vec3], around: &[Vec<usize>]) -> Vec3 {
    let (i, j) = (bond.i, bond.j);
    let along = (centres[j] - centres[i]).normalize_or(Vec3::X);
    for (end, other) in [(i, j), (j, i)] {
        for &k in around[end].iter().filter(|&&k| k != other) {
            let to = (centres[k] - centres[end]).normalize_or_zero();
            let across = to.reject_from_normalized(along);
            // Nearly in line with the bond gives no plane.
            if across.length() > 0.1 {
                return across.normalize();
            }
        }
    }
    // Side by side as first seen, before the molecule is turned.
    let across = along.cross(Vec3::Z);
    across.try_normalize().unwrap_or(Vec3::X)
}

fn colour(z: u8) -> [f32; 3] {
    match z {
        1 => [0.90, 0.90, 0.90],
        2 | 10 | 18 | 36 | 54 | 86 => [0.55, 0.85, 0.88],
        3 | 11 | 19 | 37 | 55 | 87 => [0.62, 0.42, 0.88],
        4 | 12 | 20 | 38 | 56 | 88 => [0.33, 0.62, 0.30],
        5 => [0.95, 0.70, 0.62],
        6 => [0.48, 0.53, 0.58],
        7 => [0.28, 0.46, 0.95],
        8 => [0.90, 0.27, 0.25],
        9 => [0.60, 0.88, 0.45],
        14 => [0.85, 0.72, 0.55],
        15 => [0.95, 0.55, 0.18],
        16 => [0.93, 0.80, 0.25],
        17 => [0.30, 0.80, 0.35],
        26 => [0.82, 0.45, 0.25],
        29 => [0.80, 0.52, 0.28],
        30 => [0.52, 0.52, 0.70],
        35 => [0.65, 0.25, 0.18],
        53 => [0.55, 0.22, 0.62],
        _ => [0.80, 0.50, 0.72],
    }
}
