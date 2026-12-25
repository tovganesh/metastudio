//! A starting density made of atoms: "superposition of atomic densities", van Lenthe et al.,
//! J. Comput. Chem. 27, 926 (2006), doi:10.1002/jcc.20393.

use faer::{Mat, Scale};
use meta_basis::{AngularKind, BasisSet, Shell, cart_to_sph, n_cart, n_sph};
use meta_ints::{kinetic, nuclear, overlap};
use meta_mol::{Atom, Element, Molecule};

use crate::diis::Diis;
use crate::jk::{JkBuilder, JkThresholds};
use crate::method::ScfError;
use crate::orth::{largest, orbital_gradient, orbitals, orthonormal};

/// Subshells in the order they fill, as angular momentum.
const FILLING: [u8; 19] = [0, 0, 1, 0, 1, 0, 2, 1, 0, 2, 1, 0, 3, 2, 1, 0, 3, 2, 1];
const MAX_ITER: usize = 50;
const GRADIENT_TOL: f64 = 1e-6;
const OVERLAP_CUTOFF: f64 = 1e-7;

/// Total density of the neutral atoms of a molecule, each computed alone and made spherical.
/// It is not the density of the molecule, but a good start towards it.
pub fn sad_density(m: &Molecule, basis: &BasisSet) -> Result<Mat<f64>, ScfError> {
    atoms(m, basis, 1.0)
}

/// Like [`sad_density`], with more electrons along z than in the other directions.
///
/// A partly filled shell of a free atom has several solutions, microhartrees apart, and from a
/// spherical start rounding would choose between them.
pub(crate) fn axial_density(m: &Molecule, basis: &BasisSet) -> Result<Mat<f64>, ScfError> {
    atoms(m, basis, 1.5)
}

/// `axial` is the share of the functions with m = 0, relative to a spherical atom.
fn atoms(m: &Molecule, basis: &BasisSet, axial: f64) -> Result<Mat<f64>, ScfError> {
    check_centers(m, basis)?;
    let mut density = Mat::zeros(basis.len(), basis.len());
    let mut done: Vec<(Element, Vec<Shell>, Vec<Radial>)> = Vec::new();
    for (index, atom) in m.atoms().iter().enumerate() {
        let shells: Vec<&Shell> = basis.shells().iter().filter(|s| s.atom == index).collect();
        // The same for every atom of an element, unless the basis set was put together by hand.
        let alone: Vec<Shell> = shells
            .iter()
            .map(|&shell| Shell {
                atom: 0,
                center: [0.0; 3],
                offset: 0,
                ..shell.clone()
            })
            .collect();
        let known = done
            .iter()
            .position(|(element, shells, _)| *element == atom.element && *shells == alone);
        let known = match known {
            Some(known) => known,
            None => {
                let radial = atomic_density(atom.element, &alone)?;
                done.push((atom.element, alone, radial));
                done.len() - 1
            }
        };
        for radial in &done[known].2 {
            place(radial, &shells, basis.kind(), axial, &mut density);
        }
    }
    Ok(density)
}

/// Refuses a basis set made for another molecule or geometry, which would give a wrong energy.
pub(crate) fn check_centers(m: &Molecule, basis: &BasisSet) -> Result<(), ScfError> {
    let fits = |shell: &Shell| {
        let atom = m.atoms().get(shell.atom);
        atom.is_some_and(|atom| atom.position == shell.center)
    };
    if basis.shells().iter().all(fits) {
        return Ok(());
    }
    Err(ScfError::Unsupported {
        what: "the basis set was made for another molecule or geometry; load it again, or move \
               it with BasisSet::at"
            .to_string(),
    })
}

/// Density of the shells with one angular momentum: the same for each of its functions, and
/// nothing between different ones.
struct Radial {
    l: u8,
    /// Which of the atom's shells.
    shells: Vec<usize>,
    density: Mat<f64>,
}

/// Adds an atom's density to that of the molecule. For `axial` see [`atoms`].
fn place(
    radial: &Radial,
    shells: &[&Shell],
    kind: AngularKind,
    axial: f64,
    density: &mut Mat<f64>,
) {
    let (rows, columns) = (n_sph(radial.l), n_cart(radial.l));
    let to_spherical = cart_to_sph(radial.l);
    // Only the function with m = 0 contains zˡ, which is the last Cartesian one.
    let is_axial = |m: usize| to_spherical[(m + 1) * columns - 1] != 0.0;
    // The number of electrons stays the same.
    let others = (rows as f64 - axial) / (rows as f64 - 1.0);
    let share = |m| match (radial.l, is_axial(m)) {
        (0, _) => 1.0,
        (_, true) => axial,
        (_, false) => others,
    };
    let size = match kind {
        AngularKind::Spherical => rows,
        AngularKind::Cartesian => columns,
    };
    // Sum over the spherical functions, in terms of the basis functions of a shell.
    let angular = |p: usize, q: usize| match kind {
        AngularKind::Spherical => f64::from(u8::from(p == q)) * share(p),
        AngularKind::Cartesian => (0..rows)
            .map(|m| share(m) * to_spherical[m * columns + p] * to_spherical[m * columns + q])
            .sum(),
    };
    for (i, &a) in radial.shells.iter().enumerate() {
        for (j, &b) in radial.shells.iter().enumerate() {
            for p in 0..size {
                for q in 0..size {
                    density[(shells[a].offset + p, shells[b].offset + q)] +=
                        radial.density[(i, j)] * angular(p, q);
                }
            }
        }
    }
}

/// Solves for one atom with its electrons spread evenly over the directions.
fn atomic_density(element: Element, shells: &[Shell]) -> Result<Vec<Radial>, ScfError> {
    if shells.is_empty() {
        return Ok(Vec::new());
    }
    let atom = Atom {
        element,
        position: [0.0; 3],
    };
    let multiplicity = 1 + u32::from(element.z() % 2);
    let atom = Molecule::new(vec![atom], 0, multiplicity).map_err(|e| ScfError::Unsupported {
        what: format!("no starting guess for {}: {e}", element.symbol()),
    })?;
    let basis = BasisSet::from_shells(shells.to_vec(), AngularKind::Spherical);
    let core = kinetic(&basis) + nuclear(&basis, &atom);
    let overlap = overlap(&basis);
    let jk = JkBuilder::new(&basis, JkThresholds::default());

    let electrons = configuration(element.z());
    let mut blocks = Vec::new();
    for l in 0..=basis.shells().iter().map(|s| s.l).max().unwrap_or(0) {
        let members: Vec<usize> = (0..shells.len()).filter(|&i| shells[i].l == l).collect();
        if members.is_empty() {
            continue;
        }
        let overlap = average(&overlap, &basis, l, &members);
        blocks.push(Block {
            x: orthonormal(overlap.as_ref(), OVERLAP_CUTOFF)?,
            overlap,
            // Over the 2l + 1 directions. No atom has electrons with l above 3.
            electrons: electrons.get(usize::from(l)).unwrap_or(&0.0) / n_sph(l) as f64,
            radial: Radial {
                l,
                density: Mat::zeros(members.len(), members.len()),
                shells: members,
            },
        });
    }

    let shells: Vec<&Shell> = basis.shells().iter().collect();
    let mut diis = Diis::new(8);
    // A guess does not have to be converged, so running out of iterations is no error.
    for _ in 0..MAX_ITER {
        let mut density = Mat::zeros(basis.len(), basis.len());
        for block in &blocks {
            place(
                &block.radial,
                &shells,
                AngularKind::Spherical,
                1.0,
                &mut density,
            );
        }
        let (j, k) = jk.build(&[density.as_ref()], true).remove(0);
        let fock = &core + j - Scale(0.5) * k.expect("exchange was asked for");
        let (mut focks, mut gradients) = (Vec::new(), Vec::new());
        for block in &blocks {
            let fock = average(&fock, &basis, block.radial.l, &block.radial.shells);
            gradients.push(orbital_gradient(
                fock.as_ref(),
                block.radial.density.as_ref(),
                block.overlap.as_ref(),
                block.x.as_ref(),
            ));
            focks.push(fock);
        }
        let occupied = blocks.iter().any(|b| b.radial.density.norm_max() > 0.0);
        let largest = gradients.iter().map(|g| largest(g.as_ref()));
        if occupied && largest.fold(0.0, f64::max) < GRADIENT_TOL {
            break;
        }
        let focks = diis.extrapolate(focks, gradients);
        for (block, fock) in blocks.iter_mut().zip(&focks) {
            block.fill(fock)?;
        }
    }
    Ok(blocks.into_iter().map(|b| b.radial).collect())
}

struct Block {
    radial: Radial,
    overlap: Mat<f64>,
    x: Mat<f64>,
    /// In each direction.
    electrons: f64,
}

impl Block {
    /// Puts the electrons into the lowest orbitals, as many as fit.
    fn fill(&mut self, fock: &Mat<f64>) -> Result<(), ScfError> {
        let (_, coefficients) = orbitals(fock.as_ref(), self.x.as_ref())?;
        let n = self.overlap.nrows();
        let mut density = Mat::zeros(n, n);
        let mut left = self.electrons;
        for orbital in 0..coefficients.ncols() {
            let occupation = left.min(2.0);
            left -= occupation;
            let c = coefficients.col(orbital);
            density += Scale(occupation) * (c * c.transpose());
        }
        self.radial.density = density;
        Ok(())
    }
}

/// The part of a spherical atom's matrix between shells of angular momentum `l`.
fn average(matrix: &Mat<f64>, basis: &BasisSet, l: u8, members: &[usize]) -> Mat<f64> {
    let offset = |i: usize| basis.shells()[members[i]].offset;
    let size = n_sph(l);
    Mat::from_fn(members.len(), members.len(), |i, j| {
        let sum: f64 = (0..size)
            .map(|m| matrix[(offset(i) + m, offset(j) + m)])
            .sum();
        sum / size as f64
    })
}

/// Electrons of each angular momentum in the ground state of a neutral atom.
fn configuration(z: u8) -> [f64; 4] {
    let mut electrons = [0.0; 4];
    let mut left = f64::from(z);
    for l in FILLING {
        let here = left.min(f64::from(4 * l + 2));
        electrons[usize::from(l)] += here;
        left -= here;
    }
    // Chromium and copper move an s electron to the d shell.
    if matches!(z, 24 | 29) {
        electrons[0] -= 1.0;
        electrons[2] += 1.0;
    }
    electrons
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orth::trace_of_product;

    #[test]
    fn ground_state_configurations() {
        assert_eq!(configuration(1), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(configuration(8), [4.0, 4.0, 0.0, 0.0]);
        assert_eq!(configuration(19), [7.0, 12.0, 0.0, 0.0]);
        assert_eq!(configuration(24), [7.0, 12.0, 5.0, 0.0]);
        assert_eq!(configuration(26), [8.0, 12.0, 6.0, 0.0]);
        assert_eq!(configuration(29), [7.0, 12.0, 10.0, 0.0]);
        assert_eq!(configuration(35), [8.0, 17.0, 10.0, 0.0]);
        for z in 1..=118 {
            assert_eq!(configuration(z).iter().sum::<f64>(), f64::from(z));
        }
    }

    #[test]
    fn axial_atoms_have_as_many_electrons() {
        let iron = Atom {
            element: Element::from_symbol("Fe").unwrap(),
            position: [0.0; 3],
        };
        let iron = Molecule::new(vec![iron], 0, 5).unwrap();
        for kind in [AngularKind::Cartesian, AngularKind::Spherical] {
            let basis = BasisSet::load("3-21G", &iron, Some(kind)).unwrap();
            let electrons =
                |density: Mat<f64>| trace_of_product(density.as_ref(), overlap(&basis).as_ref());
            let axial = axial_density(&iron, &basis).unwrap();
            let round = sad_density(&iron, &basis).unwrap();
            assert!((&axial - &round).norm_max() > 0.01);
            assert!((electrons(axial) - 26.0).abs() < 1e-6);
            assert!((electrons(round) - 26.0).abs() < 1e-6);
        }
    }
}
