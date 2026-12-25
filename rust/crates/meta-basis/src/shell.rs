use meta_mol::Molecule;

use crate::{BasisError, library, n_cart, n_sph};

/// Whether d and higher shells use all Cartesian products or only the spherical ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AngularKind {
    Cartesian,
    Spherical,
}

/// One contracted shell on one atom.
#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    pub atom: usize,
    pub l: u8,
    /// In bohr.
    pub center: [f64; 3],
    pub exps: Vec<f64>,
    /// Include primitive and contraction normalization, for the function xˡ.
    /// [`cart_scale`](crate::cart_scale) gives the factors for the others.
    pub coefs: Vec<f64>,
    /// Index of the shell's first basis function.
    pub offset: usize,
}

/// The shells of a molecule, in the order of its atoms.
#[derive(Clone, Debug, PartialEq)]
pub struct BasisSet {
    name: String,
    kind: AngularKind,
    shells: Vec<Shell>,
    len: usize,
}

impl BasisSet {
    /// Places a built-in basis set on a molecule. `None` uses the set's own convention:
    /// Cartesian for 3-21G and the 6-31G family, spherical for the rest.
    pub fn load(name: &str, m: &Molecule, kind: Option<AngularKind>) -> Result<Self, BasisError> {
        let entry = library::find(name)?;
        let mut shells = Vec::new();
        for (index, atom) in m.atoms().iter().enumerate() {
            for (l, exps, coefs) in entry.element(atom.element)? {
                shells.push(Shell {
                    atom: index,
                    l: *l,
                    center: atom.position,
                    exps: exps.clone(),
                    coefs: coefs.clone(),
                    offset: 0,
                });
            }
        }
        let mut basis = Self::from_shells(shells, kind.unwrap_or(entry.kind));
        basis.name = entry.name.to_string();
        Ok(basis)
    }

    /// A basis from normalized shells. Their offsets are recomputed.
    pub fn from_shells(mut shells: Vec<Shell>, kind: AngularKind) -> Self {
        let mut len = 0;
        for shell in &mut shells {
            shell.offset = len;
            len += match kind {
                AngularKind::Cartesian => n_cart(shell.l),
                AngularKind::Spherical => n_sph(shell.l),
            };
        }
        Self {
            name: "custom".to_string(),
            kind,
            shells,
            len,
        }
    }

    pub fn shells(&self) -> &[Shell] {
        &self.shells
    }

    pub fn kind(&self) -> AngularKind {
        self.kind
    }

    /// Number of basis functions.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The set's usual name, or "custom".
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The same shells on the same atoms at new positions.
    ///
    /// # Panics
    /// If `m` has fewer atoms than the molecule the basis was made for.
    pub fn at(&self, m: &Molecule) -> Self {
        let mut moved = self.clone();
        for shell in &mut moved.shells {
            shell.center = m.atoms()[shell.atom].position;
        }
        moved
    }
}
