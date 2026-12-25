//! The `metastudio` Python package.

use std::path::PathBuf;

use meta_basis::AngularKind;
use meta_mol::{Need, read_file};
use meta_scf::{GridSpec, QmEngine, RunRecord, ScfOptions, Theory};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;

create_exception!(
    metastudio,
    CalculationError,
    PyException,
    "A calculation or its input failed; the message says what to change."
);

fn failure(error: impl std::fmt::Display) -> PyErr {
    CalculationError::new_err(error.to_string())
}

/// Atoms with a charge and multiplicity.
#[pyclass(frozen, module = "metastudio")]
struct Molecule(meta_mol::Molecule);

#[pymethods]
impl Molecule {
    /// Reads an .xyz, .sdf or .mol file. A charge given here replaces the one in the file.
    #[staticmethod]
    #[pyo3(signature = (path, charge=None, multiplicity=1))]
    fn from_file(path: PathBuf, charge: Option<i32>, multiplicity: u32) -> PyResult<Self> {
        read_file(&path, charge, multiplicity)
            .map(Self)
            .map_err(failure)
    }

    #[getter]
    fn charge(&self) -> i32 {
        self.0.charge()
    }

    #[getter]
    fn multiplicity(&self) -> u32 {
        self.0.multiplicity()
    }

    /// Number of atoms.
    fn __len__(&self) -> usize {
        self.0.atoms().len()
    }

    fn __repr__(&self) -> String {
        format!(
            "<Molecule of {} atoms, charge {}, multiplicity {}>",
            self.__len__(),
            self.charge(),
            self.multiplicity()
        )
    }
}

/// Hartree-Fock ("hf") or a density functional ("svwn5", "pbe", "pbe0", "b3lyp5", "b3lyp-rpa")
/// with a basis set.
///
/// kind is "cartesian" or "spherical"; without it, the basis set's own convention is used.
/// fine_grid uses up to 99 radial by 590 angular points per atom instead of 75 by 302.
/// density_fitting approximates the Coulomb energy, for energies only.
#[pyclass(name = "QM", frozen, module = "metastudio")]
struct Qm(QmEngine);

#[pymethods]
impl Qm {
    #[new]
    #[pyo3(signature = (method, basis, *, kind=None, fine_grid=false, density_fitting=false, max_iter=None))]
    fn new(
        method: &str,
        basis: &str,
        kind: Option<&str>,
        fine_grid: bool,
        density_fitting: bool,
        max_iter: Option<usize>,
    ) -> PyResult<Self> {
        let grid = if fine_grid {
            GridSpec::FINE
        } else {
            GridSpec::DEFAULT
        };
        let kind = match kind {
            None => None,
            Some("cartesian") => Some(AngularKind::Cartesian),
            Some("spherical") => Some(AngularKind::Spherical),
            Some(other) => {
                return Err(PyValueError::new_err(format!(
                    "kind must be \"cartesian\" or \"spherical\", not \"{other}\""
                )));
            }
        };
        let defaults = ScfOptions::default();
        Ok(Self(QmEngine {
            kind,
            options: ScfOptions {
                density_fitting,
                max_iter: max_iter.unwrap_or(defaults.max_iter),
                ..defaults
            },
            ..QmEngine::new(Theory::parse(method, grid).map_err(failure)?, basis)
        }))
    }

    /// Computes the energy.
    fn energy(&self, py: Python, molecule: &Molecule) -> PyResult<Calculation> {
        self.run(py, molecule, Need::Energy)
    }

    /// Computes the energy and its derivative with respect to the positions of the atoms.
    fn gradient(&self, py: Python, molecule: &Molecule) -> PyResult<Calculation> {
        self.run(py, molecule, Need::Gradient)
    }
}

impl Qm {
    fn run(&self, py: Python, molecule: &Molecule, need: Need) -> PyResult<Calculation> {
        // Other Python threads can run meanwhile.
        py.detach(|| self.0.run(&molecule.0, need))
            .map(Calculation)
            .map_err(failure)
    }
}

/// What a calculation found.
#[pyclass(name = "Result", frozen, module = "metastudio")]
struct Calculation(RunRecord);

#[pymethods]
impl Calculation {
    /// In hartree.
    #[getter]
    fn energy(&self) -> f64 {
        self.0.energy
    }

    /// NumPy array of one row per atom in hartree/bohr, or None if it was not asked for.
    #[getter]
    fn gradient<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let Some(gradient) = &self.0.gradient else {
            return Ok(None);
        };
        let rows: Vec<Vec<f64>> = gradient.iter().map(|row| row.to_vec()).collect();
        let array = py.import("numpy")?.call_method1("array", (rows,))?;
        Ok(Some(array))
    }

    /// Dictionary of all settings and results, in atomic units.
    #[getter]
    fn record<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let text = serde_json::to_string(&self.0).map_err(failure)?;
        py.import("json")?.call_method1("loads", (text,))
    }

    fn __repr__(&self) -> String {
        format!(
            "<Result of {}/{}: {:.8} hartree>",
            self.0.method, self.0.basis, self.0.energy
        )
    }
}

/// Hartree-Fock and density functional calculations.
#[pymodule]
fn metastudio(m: &Bound<PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("CalculationError", m.py().get_type::<CalculationError>())?;
    m.add_class::<Molecule>()?;
    m.add_class::<Qm>()?;
    m.add_class::<Calculation>()
}
