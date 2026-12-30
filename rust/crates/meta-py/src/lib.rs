//! The `metastudio` Python package.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use meta_basis::AngularKind;
use meta_mol::{
    BOHR_IN_ANGSTROM, EnergyModel, Evaluation, ModelError, Need, read_file, write_file,
};
use meta_mta::{
    FragmentLimits, FragmentSet, Fragmenter, MakeModel, MtaModel, MtaOptions, SphereFragmenter,
};
use meta_opt::{Header, History, OptOptions, Optimized, Progress, optimize, optimize_with_history};
use meta_scf::{GridSpec, QmEngine, ScfOptions, Theory};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;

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

fn from_json<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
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
        check_resume(history.as_ref(), resume)?;
        let m = &molecule.0;
        let header = Header::new(m, &self.0.label(m).map_err(failure)?);
        let engine = self.0.clone().reusing_density();
        let interrupt = Interrupt::default();
        let result = search(
            py, m, &engine, &header, history, resume, max_steps, &interrupt,
        )?;
        let mut record = py
            .detach(|| engine.record_at(&result.molecule))
            .map_err(failure)?;
        add_warnings(&mut record.warnings, &result.warnings);
        Ok(Optimization {
            title: format!("{}/{}", record.method, record.basis),
            energy: record.energy,
            record: serde_json::to_string(&record).map_err(failure)?,
            molecule: result.molecule,
            steps: result.steps,
        })
    }
}

impl Qm {
    fn run(&self, py: Python, molecule: &Molecule, need: Need) -> PyResult<Calculation> {
        // Other Python threads can run meanwhile.
        py.detach(|| self.0.run(&molecule.0, need))
            .map_err(failure)
            .and_then(|record| {
                let title = format!("{}/{}", record.method, record.basis);
                let text = serde_json::to_string(&record).map_err(failure)?;
                Ok(Calculation {
                    title,
                    energy: record.energy,
                    gradient: record.gradient,
                    record: text,
                })
            })
    }
}

/// The exception of Ctrl-C, once it has been pressed.
#[derive(Clone, Default)]
struct Interrupt(Arc<Mutex<Option<PyErr>>>);

impl Interrupt {
    /// Stops the run if Ctrl-C was pressed, also before.
    fn check(&self) -> ControlFlow<String> {
        let mut found = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if found.is_none() {
            *found = Python::attach(|py| py.check_signals()).err();
        }
        match *found {
            Some(_) => ControlFlow::Break("interrupted".to_string()),
            None => ControlFlow::Continue(()),
        }
    }

    /// Prefers the exception to the result.
    fn or<T>(&self, result: Result<T, PyErr>) -> PyResult<T> {
        let mut found = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        found.take().map_or(result, Err)
    }
}

/// Fails at once after Ctrl-C. Otherwise the optimizer would try shorter steps, each up to the end
/// of its first fragment.
struct Stoppable<'a>(&'a MtaModel, &'a Interrupt);

impl EnergyModel for Stoppable<'_> {
    fn evaluate(&self, m: &meta_mol::Molecule, need: Need) -> Result<Evaluation, ModelError> {
        match self.1.check() {
            ControlFlow::Break(message) => Err(ModelError {
                message,
                source: None,
            }),
            ControlFlow::Continue(()) => self.0.evaluate(m, need),
        }
    }
}

fn check_resume(history: Option<&PathBuf>, resume: bool) -> PyResult<()> {
    if resume && history.is_none() {
        return Err(PyValueError::new_err(
            "resume needs the history file of the earlier run",
        ));
    }
    Ok(())
}

/// Runs an optimization. Ctrl-C stops it after the present step.
#[allow(clippy::too_many_arguments)]
fn search(
    py: Python,
    m: &meta_mol::Molecule,
    model: &dyn EnergyModel,
    header: &Header,
    history: Option<PathBuf>,
    resume: bool,
    max_steps: Option<usize>,
    interrupt: &Interrupt,
) -> PyResult<Optimized> {
    let mut o = OptOptions::default();
    o.max_steps = max_steps.unwrap_or(o.max_steps);
    let watch = &mut |_: &Progress| interrupt.check();
    let result = py.detach(|| match &history {
        Some(path) => optimize_with_history(m, model, header, &o, path, resume, watch),
        None => optimize(m, model, &o, Vec::new(), watch),
    });
    interrupt.or(result.map_err(failure))
}

fn add_warnings(warnings: &mut Vec<String>, more: &[String]) {
    for warning in more {
        if !warnings.contains(warning) {
            warnings.push(warning.clone());
        }
    }
}

/// The molecular tailoring approach: a large molecule from overlapping fragments, each computed
/// with the QM engine given.
///
/// goodness is how far around every atom some fragment reaches, in ångström, by default 4.
/// max_atoms limits the size of a fragment. fragments uses those of fragment() instead, as its
/// dictionary or the path of a file. workers fragments are computed at the same time.
/// published_gradient leaves out the caps, as in 2006. radical_atoms, counted from 1, carry the
/// unpaired electrons.
#[pyclass(name = "MTA", frozen, module = "metastudio")]
struct Mta {
    engine: QmEngine,
    limits: FragmentLimits,
    /// The text of a file of fragments.
    fragments: Option<String>,
    options: MtaOptions,
}

const DEFAULT_GOODNESS: f64 = 4.0;

#[pymethods]
impl Mta {
    #[new]
    #[pyo3(signature = (engine, *, goodness=None, max_atoms=None, fragments=None, workers=1, published_gradient=false, radical_atoms=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        engine: &Qm,
        goodness: Option<f64>,
        max_atoms: Option<usize>,
        fragments: Option<&Bound<PyAny>>,
        workers: usize,
        published_gradient: bool,
        radical_atoms: Option<Vec<usize>>,
    ) -> PyResult<Self> {
        if fragments.is_some() && (goodness.is_some() || max_atoms.is_some()) {
            return Err(PyValueError::new_err(
                "give either fragments, or goodness and max_atoms to choose them",
            ));
        }
        let radical_atoms = radical_atoms.unwrap_or_default();
        if radical_atoms.contains(&0) {
            return Err(PyValueError::new_err("radical_atoms count from 1"));
        }
        Ok(Self {
            engine: engine.0.clone(),
            limits: limits(goodness.unwrap_or(DEFAULT_GOODNESS), max_atoms),
            fragments: fragments.map(fragments_text).transpose()?,
            options: MtaOptions {
                workers,
                published_gradient,
                radical_atoms: radical_atoms.iter().map(|atom| atom - 1).collect(),
                model: String::new(),
            },
        })
    }

    /// Computes the energy.
    fn energy(&self, py: Python, molecule: &Molecule) -> PyResult<Calculation> {
        self.run(py, molecule, Need::Energy)
    }

    /// Computes the energy and its derivative with respect to the positions of the atoms.
    fn gradient(&self, py: Python, molecule: &Molecule) -> PyResult<Calculation> {
        self.run(py, molecule, Need::Gradient)
    }

    /// Finds the geometry of lowest energy near the given one, as QM.optimize does.
    ///
    /// The fragments stay as they are until a new geometry needs others.
    #[pyo3(signature = (molecule, *, history=None, resume=false, max_steps=None))]
    fn optimize(
        &self,
        py: Python,
        molecule: &Molecule,
        history: Option<PathBuf>,
        resume: bool,
        max_steps: Option<usize>,
    ) -> PyResult<Optimization> {
        check_resume(history.as_ref(), resume)?;
        let interrupt = Interrupt::default();
        let (m, model) = self.model(molecule, Need::Gradient, &interrupt)?;
        let header = Header::new(&m, &model.label());
        if let Some(path) = history.as_ref().filter(|_| resume) {
            // The same fragments as in the earlier run, which depend on the way it took.
            let (_, steps) = History::resume(path, &header).map_err(failure)?;
            let earlier: Vec<_> = steps.into_iter().map(|step| step.positions).collect();
            py.detach(|| model.follow(&m, &earlier)).map_err(failure)?;
        }
        let stoppable = Stoppable(&model, &interrupt);
        let result = search(
            py, &m, &stoppable, &header, history, resume, max_steps, &interrupt,
        )?;
        let record = py.detach(|| model.record_at(&result.molecule));
        let mut record = interrupt.or(record.map_err(failure))?;
        add_warnings(&mut record.warnings, &result.warnings);
        Ok(Optimization {
            title: self.title(),
            energy: record.energy,
            record: serde_json::to_string(&record).map_err(failure)?,
            molecule: result.molecule,
            steps: result.steps,
        })
    }
}

impl Mta {
    fn title(&self) -> String {
        format!("MTA {}/{}", self.engine.theory.name(), self.engine.basis)
    }

    fn run(&self, py: Python, molecule: &Molecule, need: Need) -> PyResult<Calculation> {
        let interrupt = Interrupt::default();
        let (m, model) = self.model(molecule, need, &interrupt)?;
        let result = py.detach(|| model.run(&m, need));
        let record = interrupt.or(result.map_err(failure))?;
        Ok(Calculation {
            title: self.title(),
            energy: record.energy,
            record: serde_json::to_string(&record).map_err(failure)?,
            gradient: record.gradient,
        })
    }

    /// The molecule with its bonds, and a model that Ctrl-C stops after the present fragment.
    fn model(
        &self,
        molecule: &Molecule,
        need: Need,
        interrupt: &Interrupt,
    ) -> PyResult<(meta_mol::Molecule, MtaModel)> {
        if self.engine.options.density_fitting && need == Need::Gradient {
            return Err(failure(
                "there are no gradients with density fitting; turn it off",
            ));
        }
        let m = molecule.0.clone().with_connectivity().map_err(failure)?;
        let options = MtaOptions {
            model: self.engine.label(&m).map_err(failure)?,
            ..self.options.clone()
        };
        let engine = self.engine.clone();
        let make: MakeModel = Box::new(move |careful| {
            let engine = engine.clone();
            if careful {
                Box::new(engine.careful())
            } else {
                Box::new(engine.reusing_density())
            }
        });
        let model = match &self.fragments {
            Some(text) => {
                let set = FragmentSet::from_json(text, &m).map_err(failure)?;
                MtaModel::with_fragments(set, options, make)
            }
            None => {
                let fragmenter = Box::new(SphereFragmenter);
                MtaModel::new(fragmenter, self.limits.clone(), options, make)
            }
        };
        let interrupt = interrupt.clone();
        Ok((m, model.watched_by(Box::new(move |_| interrupt.check()))))
    }
}

fn limits(goodness: f64, most_atoms: Option<usize>) -> FragmentLimits {
    FragmentLimits {
        goodness: goodness / BOHR_IN_ANGSTROM,
        most_atoms,
    }
}

/// From the dictionary of [`fragment`] or a path.
fn fragments_text(fragments: &Bound<PyAny>) -> PyResult<String> {
    if fragments.is_instance_of::<PyDict>() {
        let json = fragments.py().import("json")?;
        return json.call_method1("dumps", (fragments,))?.extract();
    }
    let path: PathBuf = fragments.extract()?;
    std::fs::read_to_string(&path)
        .map_err(|e| failure(format!("cannot read {}: {e}", path.display())))
}

/// Divides a molecule into overlapping fragments, for MTA. The dictionary has the fragments, their
/// overlaps with signs, the R-goodness reached and the estimated cost. Atoms count from 1.
#[pyfunction]
#[pyo3(signature = (molecule, goodness=DEFAULT_GOODNESS, max_atoms=None))]
fn fragment<'py>(
    py: Python<'py>,
    molecule: &Molecule,
    goodness: f64,
    max_atoms: Option<usize>,
) -> PyResult<Bound<'py, PyAny>> {
    let m = molecule.0.clone().with_connectivity().map_err(failure)?;
    let limits = limits(goodness, max_atoms);
    let set = py.detach(|| SphereFragmenter.fragment(&m, &limits));
    from_json(py, &set.map_err(failure)?.to_json(&m))
}

/// What a calculation found.
#[pyclass(name = "Result", frozen, module = "metastudio")]
struct Calculation {
    title: String,
    energy: f64,
    gradient: Option<Vec<[f64; 3]>>,
    /// As JSON.
    record: String,
}

#[pymethods]
impl Calculation {
    /// In hartree.
    #[getter]
    fn energy(&self) -> f64 {
        self.energy
    }

    /// NumPy array of one row per atom in hartree/bohr, or None if it was not asked for.
    #[getter]
    fn gradient<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let Some(gradient) = &self.gradient else {
            return Ok(None);
        };
        array(py, gradient).map(Some)
    }

    /// Dictionary of all settings and results, in atomic units.
    #[getter]
    fn record<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        from_json(py, &self.record)
    }

    fn __repr__(&self) -> String {
        format!("<Result of {}: {:.8} hartree>", self.title, self.energy)
    }
}

/// What an optimization found.
#[pyclass(frozen, module = "metastudio")]
struct Optimization {
    molecule: meta_mol::Molecule,
    /// Energies computed, with those of an earlier run.
    #[pyo3(get)]
    steps: usize,
    title: String,
    energy: f64,
    /// As JSON.
    record: String,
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
        self.energy
    }

    /// Dictionary of all settings and results for the final geometry, in atomic units.
    #[getter]
    fn record<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        from_json(py, &self.record)
    }

    fn __repr__(&self) -> String {
        format!(
            "<Optimization with {} in {} steps: {:.8} hartree>",
            self.title, self.steps, self.energy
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
    m.add_class::<Mta>()?;
    m.add_function(wrap_pyfunction!(fragment, m)?)?;
    m.add_class::<Calculation>()?;
    m.add_class::<Optimization>()
}
