//! The `metastudio` Python package.

use std::ops::ControlFlow;
use std::path::PathBuf;

use meta_basis::AngularKind;
use meta_mol::{BOHR_IN_ANGSTROM, Need, read_file, write_file};
use meta_opt::{Header, OptOptions, Progress, optimize, optimize_with_history};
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

fn array<'py>(py: Python<'py>, rows: &[[f64; 3]]) -> PyResult<Bound<'py, PyAny>> {
    let rows: Vec<Vec<f64>> = rows.iter().map(|row| row.to_vec()).collect();
    py.import("numpy")?.call_method1("array", (rows,))
}

fn dictionary<'py>(py: Python<'py>, record: &RunRecord) -> PyResult<Bound<'py, PyAny>> {
    let text = serde_json::to_string(record).map_err(failure)?;
    py.import("json")?.call_method1("loads", (text,))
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

    /// Writes an .xyz file, replacing one that exists.
    fn to_file(&self, path: PathBuf) -> PyResult<()> {
        let m = &self.0;
        let comment = format!("charge {}, multiplicity {}", m.charge(), m.multiplicity());
        write_file(&path, m, &comment).map_err(failure)
    }

    /// Chemical symbols of the atoms.
    #[getter]
    fn symbols(&self) -> Vec<&'static str> {
        let atoms = self.0.atoms().iter();
        atoms.map(|a| a.element.symbol()).collect()
    }

    /// NumPy array of one row per atom in ångström.
    #[getter]
    fn positions<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let atoms = self.0.atoms().iter();
        let rows: Vec<[f64; 3]> = atoms
            .map(|a| a.position.map(|v| v * BOHR_IN_ANGSTROM))
            .collect();
        array(py, &rows)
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

    /// Finds the geometry of lowest energy near the given one.
    ///
    /// history is a file for every step, such as "ethanol.jsonl". With resume=True the run in
    /// that file is continued. max_steps includes the steps made before.
    #[pyo3(signature = (molecule, *, history=None, resume=false, max_steps=None))]
    fn optimize(
        &self,
        py: Python,
        molecule: &Molecule,
        history: Option<PathBuf>,
        resume: bool,
        max_steps: Option<usize>,
    ) -> PyResult<Optimization> {
        if resume && history.is_none() {
            return Err(PyValueError::new_err(
                "resume needs the history file of the earlier run",
            ));
        }
        let m = &molecule.0;
        let header = Header::new(m, &self.0.label(m).map_err(failure)?);
        let engine = self.0.clone().reusing_density();
        let mut o = OptOptions::default();
        o.max_steps = max_steps.unwrap_or(o.max_steps);
        let mut interrupt = None;
        // Ctrl-C stops the run after the present step.
        let watch = &mut |_: &Progress| match Python::attach(|py| py.check_signals()) {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                interrupt = Some(error);
                ControlFlow::Break(String::new())
            }
        };
        let result = py.detach(|| match &history {
            Some(path) => optimize_with_history(m, &engine, &header, &o, path, resume, watch),
            None => optimize(m, &engine, &o, Vec::new(), watch),
        });
        if let Some(error) = interrupt {
            return Err(error);
        }
        let result = result.map_err(failure)?;
        let mut record = py
            .detach(|| engine.record_at(&result.molecule))
            .map_err(failure)?;
        for warning in result.warnings {
            if !record.warnings.contains(&warning) {
                record.warnings.push(warning);
            }
        }
        Ok(Optimization {
            molecule: result.molecule,
            steps: result.steps,
            record,
        })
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
        array(py, gradient).map(Some)
    }

    /// Dictionary of all settings and results, in atomic units.
    #[getter]
    fn record<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dictionary(py, &self.0)
    }

    fn __repr__(&self) -> String {
        format!(
            "<Result of {}/{}: {:.8} hartree>",
            self.0.method, self.0.basis, self.0.energy
        )
    }
}

/// What an optimization found.
#[pyclass(frozen, module = "metastudio")]
struct Optimization {
    molecule: meta_mol::Molecule,
    /// Energies computed, with those of an earlier run.
    #[pyo3(get)]
    steps: usize,
    record: RunRecord,
}

#[pymethods]
impl Optimization {
    /// The final geometry.
    #[getter]
    fn molecule(&self) -> Molecule {
        Molecule(self.molecule.clone())
    }

    /// Of the final geometry, in hartree.
    #[getter]
    fn energy(&self) -> f64 {
        self.record.energy
    }

    /// Dictionary of all settings and results for the final geometry, in atomic units.
    #[getter]
    fn record<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        dictionary(py, &self.record)
    }

    fn __repr__(&self) -> String {
        format!(
            "<Optimization with {}/{} in {} steps: {:.8} hartree>",
            self.record.method, self.record.basis, self.steps, self.record.energy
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
    m.add_class::<Calculation>()?;
    m.add_class::<Optimization>()
}
