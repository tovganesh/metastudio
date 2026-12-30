//! Energies and gradients of a molecule from those of its fragments.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use meta_mol::{BOHR_IN_ANGSTROM, EnergyModel, Evaluation, ModelError, Molecule, Need};

use crate::fragmenter::size;
use crate::parts::{Part, parts};
use crate::run::{Sum, run_jobs};
use crate::{
    AtomRecord, AtomSet, FragmentLimits, FragmentSet, Fragmenter, MtaError, MtaRecord, TermDone,
    TermRecord, Units, relative_cost,
};

/// Below this R-goodness, in ångström, errors of many millihartree are common.
const LOW_GOODNESS: f64 = 3.0;

/// Makes the model for one term, which may remember its last calculation. `true` asks for more
/// careful settings after a failure.
pub type MakeModel = Box<dyn Fn(bool) -> Box<dyn EnergyModel> + Send + Sync>;

/// Is told of each term when it is done, and can end the run by returning the reason.
pub type Watch = Box<dyn Fn(&TermDone) -> ControlFlow<String> + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub struct MtaOptions {
    /// Terms computed at the same time. They divide the threads.
    pub workers: usize,
    /// Leaves out what the caps contribute to the gradient, as in the article of 2006. This is not
    /// exactly the derivative of the energy.
    pub published_gradient: bool,
    /// Atoms with the unpaired electrons, all in one unit; needed for a multiplicity above 1.
    pub radical_atoms: Vec<usize>,
    /// What the model of the terms is, for the record.
    pub model: String,
}

impl Default for MtaOptions {
    fn default() -> Self {
        Self {
            workers: 1,
            published_gradient: false,
            radical_atoms: Vec::new(),
            model: String::new(),
        }
    }
}

enum Source {
    Automatic(Box<dyn Fragmenter>, FragmentLimits),
    Given(FragmentSet),
}

/// The molecular tailoring approach as an energy model, on top of any other.
pub struct MtaModel {
    source: Source,
    options: MtaOptions,
    make: MakeModel,
    watch: Option<Watch>,
    /// Those of the last calculation, for the next geometry.
    models: Mutex<HashMap<AtomSet, Box<dyn EnergyModel>>>,
}

impl MtaModel {
    /// Chooses the fragments itself, for every geometry.
    pub fn new(
        fragmenter: Box<dyn Fragmenter>,
        limits: FragmentLimits,
        options: MtaOptions,
        make: MakeModel,
    ) -> Self {
        Self::from_source(Source::Automatic(fragmenter, limits), options, make)
    }

    /// Always uses these fragments.
    pub fn with_fragments(set: FragmentSet, options: MtaOptions, make: MakeModel) -> Self {
        Self::from_source(Source::Given(set), options, make)
    }

    fn from_source(source: Source, options: MtaOptions, make: MakeModel) -> Self {
        Self {
            source,
            options,
            make,
            watch: None,
            models: Mutex::new(HashMap::new()),
        }
    }

    /// Calls `watch` after each term, on the thread that asked for the calculation.
    #[must_use]
    pub fn watched_by(mut self, watch: Watch) -> Self {
        self.watch = Some(watch);
        self
    }

    /// Computes all terms and adds them up. Runs on the threads of the current rayon pool.
    pub fn run(&self, m: &Molecule, need: Need) -> Result<MtaRecord, MtaError> {
        self.compute(m, need).map(|(record, _)| record)
    }

    /// Also returns the fragments.
    fn compute(&self, m: &Molecule, need: Need) -> Result<(MtaRecord, FragmentSet), MtaError> {
        let start = Instant::now();
        let m = &m.clone().with_connectivity()?;
        let set = match &self.source {
            Source::Automatic(fragmenter, limits) => fragmenter.fragment(m, limits)?,
            Source::Given(set) => set.clone(),
        };
        let (parts, pairs) = parts(m, &Units::new(m), &set, &self.options.radical_atoms)?;
        let terms = self.terms(&parts, need)?;

        let mut energy = Sum::default();
        for term in &terms {
            energy.add(f64::from(term.coefficient) * term.energy);
        }
        let gradient = (need == Need::Gradient).then(|| self.gradient(m, &parts, &terms));
        let goodness = set.goodness(m);
        let angstrom = |r: f64| r.is_finite().then_some(r * BOHR_IN_ANGSTROM);
        let lowest = angstrom(goodness.lowest);
        let mut warnings = Vec::new();
        if let Some(lowest) = lowest.filter(|&r| r < LOW_GOODNESS) {
            warnings.push(format!(
                "with an R-goodness of only {lowest:.2} Å the error can be many millihartree"
            ));
        }
        warnings.extend(collected(&terms));
        let limits = match &self.source {
            Source::Automatic(_, limits) => Some(limits),
            Source::Given(_) => None,
        };
        let options = &self.options;
        let record = MtaRecord {
            program: "MeTA Studio".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            units: "bohr, hartree; atoms count from 1".to_string(),
            approximation: "molecular tailoring approach, with hydrogen caps".to_string(),
            model: options.model.clone(),
            atoms: m
                .atoms()
                .iter()
                .map(|atom| AtomRecord {
                    symbol: atom.element.symbol().to_string(),
                    position: atom.position,
                })
                .collect(),
            charge: m.charge(),
            multiplicity: m.multiplicity(),
            radical_atoms: options.radical_atoms.iter().map(|atom| atom + 1).collect(),
            requested_goodness_angstrom: limits.map(|l| l.goodness * BOHR_IN_ANGSTROM),
            requested_most_atoms: limits.and_then(|l| l.most_atoms),
            published_gradient: options.published_gradient,
            workers: options.workers,
            threads: rayon::current_num_threads(),
            goodness_angstrom: lowest,
            goodness_without_pendant_angstrom: angstrom(goodness.lowest_without_pendant),
            relative_cost: relative_cost(m, &set),
            pairs_apart: pairs_apart(m.atoms().len(), &parts),
            charge_corrections: pairs,
            fragments: set.mains().iter().map(from_one).collect(),
            terms,
            energy: energy.value(),
            gradient,
            warnings,
            wall_seconds: start.elapsed().as_secs_f64(),
        };
        Ok((record, set))
    }

    /// The results, in the order of the parts.
    fn terms(&self, parts: &[Part], need: Need) -> Result<Vec<TermRecord>, MtaError> {
        let mut kept = self.lock();
        let models: Vec<Mutex<Box<dyn EnergyModel>>> = parts
            .iter()
            .map(|part| kept.remove(&part.atoms))
            .map(|model| Mutex::new(model.unwrap_or_else(|| (self.make)(false))))
            .collect();
        let work = |k: usize| {
            let mut model = models[k].lock().unwrap_or_else(PoisonError::into_inner);
            self.term(k, &parts[k], &mut model, need)
        };
        // The largest first, so that the last ones to finish are short.
        let mut order: Vec<usize> = (0..parts.len()).collect();
        let sizes: Vec<f64> = parts.iter().map(|part| size(&part.molecule)).collect();
        order.sort_by(|&i, &j| sizes[j].total_cmp(&sizes[i]));
        let mut done = 0;
        let seen = &mut |k: usize, term: &TermRecord| {
            done += 1;
            let news = TermDone {
                number: k + 1,
                done,
                of: parts.len(),
                term,
            };
            let watch = self.watch.as_ref();
            watch.map_or(ControlFlow::Continue(()), |watch| watch(&news))
        };
        let results = run_jobs(&order, self.options.workers, &work, seen);

        kept.clear();
        for (part, model) in parts.iter().zip(models) {
            let model = model.into_inner().unwrap_or_else(PoisonError::into_inner);
            kept.insert(part.atoms.clone(), model);
        }
        let mut results = results?;
        results.sort_by_key(|&(k, _)| k);
        Ok(results.into_iter().map(|(_, term)| term).collect())
    }

    /// Computes one term. If that fails, a careful model tries again and takes the place of the
    /// first.
    fn term(
        &self,
        k: usize,
        part: &Part,
        model: &mut Box<dyn EnergyModel>,
        need: Need,
    ) -> Result<TermRecord, MtaError> {
        let start = Instant::now();
        let mut repeated = false;
        let evaluation = evaluate(model.as_ref(), &part.molecule, need).or_else(|_| {
            repeated = true;
            *model = (self.make)(true);
            evaluate(model.as_ref(), &part.molecule, need)
        });
        let evaluation = evaluation.map_err(|reason| MtaError::Term {
            number: k + 1,
            atoms: part.atoms.iter().collect(),
            reason,
        })?;
        let caps = part.caps.iter();
        Ok(TermRecord {
            kind: part.kind,
            coefficient: part.coefficient,
            atoms: from_one(&part.atoms),
            caps: caps.map(|cap| [cap.kept + 1, cap.removed + 1]).collect(),
            charge: part.molecule.charge(),
            multiplicity: part.molecule.multiplicity(),
            energy: evaluation.energy,
            gradient: evaluation.gradient,
            repeated,
            warnings: evaluation.warnings,
            seconds: start.elapsed().as_secs_f64(),
        })
    }

    fn gradient(&self, m: &Molecule, parts: &[Part], terms: &[TermRecord]) -> Vec<[f64; 3]> {
        let mut total = vec![[0.0; 3]; m.atoms().len()];
        for (part, term) in parts.iter().zip(terms) {
            let weight = f64::from(part.coefficient);
            let rows = term.gradient.iter().flatten();
            let mut rows = rows.map(|row| row.map(|g| weight * g));
            for (atom, row) in part.atoms.iter().zip(&mut rows) {
                for k in 0..3 {
                    total[atom][k] += row[k];
                }
            }
            if !self.options.published_gradient {
                for (cap, row) in part.caps.iter().zip(rows) {
                    cap.pass_back(m, row, &mut total);
                }
            }
        }
        total
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<AtomSet, Box<dyn EnergyModel>>> {
        // After a panic elsewhere some models are missing, and are then made anew.
        self.models.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EnergyModel for MtaModel {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        let (record, set) = self.compute(m, need).map_err(|error| ModelError {
            message: error.to_string(),
            source: Some(Box::new(error)),
        })?;
        Ok(Evaluation {
            energy: record.energy,
            gradient: record.gradient,
            warnings: record.warnings,
            surface: set.id(),
        })
    }
}

/// Results that cannot be used are failures.
fn evaluate(model: &dyn EnergyModel, m: &Molecule, need: Need) -> Result<Evaluation, String> {
    let evaluation = model.evaluate(m, need).map_err(|e| e.message)?;
    let usable = evaluation.energy.is_finite()
        && match (&evaluation.gradient, need) {
            (_, Need::Energy) => true,
            (None, Need::Gradient) => false,
            (Some(gradient), Need::Gradient) => {
                gradient.len() == m.atoms().len()
                    && gradient.as_flattened().iter().all(|g| g.is_finite())
            }
        };
    if usable {
        Ok(evaluation)
    } else {
        Err("the energy or gradient is missing or not a finite number".to_string())
    }
}

/// Warnings of the terms. One that several have appears once.
fn collected(terms: &[TermRecord]) -> Vec<String> {
    let mut found: Vec<(&str, Vec<usize>)> = Vec::new();
    for (k, term) in terms.iter().enumerate() {
        for warning in &term.warnings {
            match found.iter_mut().find(|(text, _)| text == warning) {
                Some((_, numbers)) => numbers.push(k + 1),
                None => found.push((warning, vec![k + 1])),
            }
        }
    }
    let texts = found.into_iter().map(|(text, numbers)| match numbers[..] {
        [number] => format!("term {number}: {text}"),
        _ => format!("{} of {} terms: {text}", numbers.len(), terms.len()),
    });
    texts.collect()
}

/// The share of pairs of atoms that no term has together.
fn pairs_apart(atoms: usize, parts: &[Part]) -> f64 {
    if atoms < 2 {
        return 0.0;
    }
    let together = |i: usize| {
        let holding = parts.iter().filter(|part| part.atoms.contains(i));
        let around: AtomSet = holding.flat_map(|part| part.atoms.iter()).collect();
        around.len() - 1
    };
    let met: usize = (0..atoms).map(together).sum();
    1.0 - met as f64 / (atoms * (atoms - 1)) as f64
}

fn from_one(set: &AtomSet) -> Vec<usize> {
    set.iter().map(|atom| atom + 1).collect()
}
