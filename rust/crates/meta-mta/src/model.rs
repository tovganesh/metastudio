//! Energies and gradients of a molecule from those of its fragments.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use meta_mol::{BOHR_IN_ANGSTROM, EnergyModel, Evaluation, ModelError, Molecule, Need};

use crate::fragmenter::size;
use crate::hessian::{Columns, both_ways, moved};
use crate::parts::{Part, check_atoms, parts};
use crate::run::{Sum, run_jobs};
use crate::{
    AtomRecord, AtomSet, FragmentLimits, FragmentSet, Fragmenter, MtaError, MtaRecord,
    SecondDerivatives, TermDone, TermRecord, Units, relative_cost,
};

/// Below this R-goodness, in ångström, errors of many millihartree are common.
const LOW_GOODNESS: f64 = 3.0;
/// Given fragments get a warning below this share of their first R-goodness.
const LOST_GOODNESS: f64 = 0.9;

/// Makes the model for one term, which may remember its last calculation. `true` asks for more
/// careful settings after a failure.
pub type MakeModel = Box<dyn Fn(bool) -> Box<dyn EnergyModel> + Send + Sync>;

/// Is told of each term when it is done, and can end the run by returning the reason. It
/// must not call the model.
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

/// Fragments in use.
struct Chosen {
    set: FragmentSet,
    /// What they were made for. Only the positions may change.
    molecule: Molecule,
    /// The lowest R-goodness at the first geometry, in bohr.
    first_goodness: f64,
}

/// What stays from one geometry to the next.
#[derive(Default)]
struct Memory {
    chosen: Option<Chosen>,
    /// Those of the last calculation.
    models: HashMap<AtomSet, Box<dyn EnergyModel>>,
    last: Option<(Molecule, MtaRecord)>,
}

/// The molecular tailoring approach as an energy model, on top of any other.
///
/// The fragments of one geometry are used for the next one as long as they meet the request and
/// no caps clash, so that energies along a path can be compared.
pub struct MtaModel {
    source: Source,
    options: MtaOptions,
    make: MakeModel,
    watch: Option<Watch>,
    memory: Mutex<Memory>,
}

impl MtaModel {
    /// Chooses the fragments itself, and again when a new geometry needs others.
    pub fn new(
        fragmenter: Box<dyn Fragmenter>,
        limits: FragmentLimits,
        options: MtaOptions,
        make: MakeModel,
    ) -> Self {
        Self::from_source(Source::Automatic(fragmenter, limits), options, make)
    }

    /// Uses these fragments. They only grow, where caps would clash at a new geometry.
    pub fn with_fragments(set: FragmentSet, options: MtaOptions, make: MakeModel) -> Self {
        Self::from_source(Source::Given(set), options, make)
    }

    fn from_source(source: Source, options: MtaOptions, make: MakeModel) -> Self {
        Self {
            source,
            options,
            make,
            watch: None,
            memory: Mutex::default(),
        }
    }

    /// Calls `watch` after each term, on the thread that asked for the calculation.
    #[must_use]
    pub fn watched_by(mut self, watch: Watch) -> Self {
        self.watch = Some(watch);
        self
    }

    /// Every setting that changes the energy, separated by "; ".
    pub fn label(&self) -> String {
        let mut parts = vec!["MTA".to_string()];
        match &self.source {
            Source::Automatic(_, limits) => {
                // Without the last digits, which come from the conversion.
                let goodness = (limits.goodness * BOHR_IN_ANGSTROM * 1e6).round() / 1e6;
                parts.push(format!("R-goodness {goodness} Å"));
                parts.push(match limits.most_atoms {
                    Some(most) => format!("size limit {most}"),
                    None => "size limit automatic".to_string(),
                });
            }
            Source::Given(set) => parts.push(format!("given fragments {:016x}", set.id())),
        }
        if self.options.published_gradient {
            parts.push("published gradient".to_string());
        }
        if !self.options.radical_atoms.is_empty() {
            let mut atoms = self.options.radical_atoms.clone();
            atoms.sort_unstable();
            let atoms: Vec<String> = atoms.iter().map(|atom| (atom + 1).to_string()).collect();
            parts.push(format!("radical atoms {}", atoms.join(",")));
        }
        parts.push(self.options.model.clone());
        parts.join("; ")
    }

    /// The fragments in use, once there has been a calculation or [`follow`](Self::follow).
    pub fn fragments(&self) -> Option<FragmentSet> {
        self.lock().chosen.as_ref().map(|chosen| chosen.set.clone())
    }

    /// Chooses fragments as calculations at these positions, one after the other, would have, so
    /// that an earlier run can be continued. What was in use before is forgotten.
    pub fn follow(&self, m: &Molecule, earlier: &[Vec<[f64; 3]>]) -> Result<(), MtaError> {
        let mut memory = self.lock();
        *memory = Memory::default();
        for positions in earlier {
            let m = m.with_positions(positions)?.with_connectivity()?;
            memory.chosen = Some(self.choose(&m, memory.chosen.as_ref())?);
        }
        Ok(())
    }

    /// The fragments for a geometry: those in use, if they still will do.
    fn choose(&self, m: &Molecule, before: Option<&Chosen>) -> Result<Chosen, MtaError> {
        let before = before.filter(|chosen| same_kind(&chosen.molecule, m));
        let new = |set: FragmentSet| Chosen {
            first_goodness: before.map_or_else(|| set.goodness(m).lowest, |c| c.first_goodness),
            molecule: m.clone(),
            set,
        };
        match &self.source {
            Source::Automatic(fragmenter, limits) => {
                let good = |set: &FragmentSet| {
                    set.goodness(m).lowest >= limits.goodness && !set.has_clash(m)
                };
                match before.filter(|chosen| good(&chosen.set)) {
                    Some(chosen) => Ok(new(chosen.set.clone())),
                    None => fragmenter.fragment(m, limits).map(new),
                }
            }
            Source::Given(given) => {
                let set = before.map_or(given, |chosen| &chosen.set);
                check_atoms(m, set)?;
                if set.has_clash(m) {
                    let mains = set.mains().to_vec();
                    FragmentSet::new(m, &Units::new(m), mains, None).map(new)
                } else {
                    Ok(new(set.clone()))
                }
            }
        }
    }

    /// Computes all terms and adds them up. Runs on the threads of the current rayon pool.
    pub fn run(&self, m: &Molecule, need: Need) -> Result<MtaRecord, MtaError> {
        self.compute(m, need).map(|(record, _)| record)
    }

    /// The energy and gradient of a geometry, without a calculation if it was the last one.
    pub fn record_at(&self, m: &Molecule) -> Result<MtaRecord, MtaError> {
        let known = self.lock().last.as_ref().and_then(|(last, record)| {
            (last == m && record.gradient.is_some()).then(|| record.clone())
        });
        known.map_or_else(|| self.run(m, Need::Gradient), Ok)
    }

    /// Also returns the [`FragmentSet::id`].
    fn compute(&self, m: &Molecule, need: Need) -> Result<(MtaRecord, u64), MtaError> {
        let start = Instant::now();
        let asked = m;
        let m = &m.clone().with_connectivity()?;
        let memory = &mut *self.lock();
        let chosen = self.choose(m, memory.chosen.as_ref())?;
        let set = &chosen.set;
        let (parts, pairs) = parts(m, &Units::new(m), set, &self.options.radical_atoms)?;
        let terms = self.terms(&parts, need, &mut memory.models)?;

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
        let first = chosen.first_goodness;
        if matches!(self.source, Source::Given(_)) && goodness.lowest < LOST_GOODNESS * first {
            warnings.push(format!(
                "the R-goodness of the given fragments has fallen from {:.2} to {:.2} Å",
                first * BOHR_IN_ANGSTROM,
                goodness.lowest * BOHR_IN_ANGSTROM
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
            relative_cost: relative_cost(m, set),
            pairs_apart: pairs_apart(m.atoms().len(), &parts),
            charge_corrections: pairs,
            fragments: set.mains().iter().map(from_one).collect(),
            terms,
            energy: energy.value(),
            gradient,
            warnings,
            wall_seconds: start.elapsed().as_secs_f64(),
        };
        // Only now, since a failed calculation leaves no trace in the steps of an optimization,
        // which `follow` goes by.
        let id = set.id();
        memory.chosen = Some(chosen);
        memory.last = Some((asked.clone(), record.clone()));
        Ok((record, id))
    }

    /// The exact second derivatives of the MTA energy, apart from the finite steps of 0.005 bohr.
    /// Each term is differentiated on its own, and needs 6 gradients for each of its atoms and for
    /// each atom that a cap of it replaces. As in [`hessian`](crate::hessian()), the gradients
    /// should be accurate. The watcher of [`watched_by`](Self::watched_by) is not called.
    ///
    /// `watch` is told the number of gradients done and of all, and can end the run by returning
    /// the reason. It must not call the model.
    pub fn hessian(
        &self,
        m: &Molecule,
        watch: &mut dyn FnMut(usize, usize) -> ControlFlow<String>,
    ) -> Result<SecondDerivatives, MtaError> {
        let m = &m.clone().with_connectivity()?;
        let memory = &mut *self.lock();
        let chosen = self.choose(m, memory.chosen.as_ref())?;
        let (parts, _) = parts(m, &Units::new(m), &chosen.set, &self.options.radical_atoms)?;

        let mut jobs = Vec::new();
        for k in largest_first(&parts) {
            // The atoms that caps replace move the caps.
            let replaced = parts[k].caps.iter().map(|cap| cap.removed);
            let atoms: AtomSet = parts[k].atoms.iter().chain(replaced).collect();
            jobs.extend(
                atoms
                    .iter()
                    .flat_map(|atom| [0, 1, 2].map(|axis| (k, atom, axis))),
            );
        }
        // Several workers can be at the same term, each with a model of its own.
        let models: Vec<Mutex<Vec<Box<dyn EnergyModel>>>> = parts
            .iter()
            .map(|part| Mutex::new(memory.models.remove(&part.atoms).into_iter().collect()))
            .collect();
        let idle = |k: usize| models[k].lock().unwrap_or_else(PoisonError::into_inner);
        let work = |job: usize| {
            let (k, atom, axis) = jobs[job];
            let known = idle(k).pop();
            let mut model = known.unwrap_or_else(|| (self.make)(false));
            let mut column = vec![[0.0; 3]; m.atoms().len()];
            let mut warnings = Vec::new();
            for (by, weight) in both_ways() {
                let m = moved(m, atom, axis, by)?;
                let molecule = parts[k].at(&m)?;
                let (found, _) = self
                    .attempt(&mut model, &molecule, Need::Gradient)
                    .map_err(|reason| MtaError::Term {
                        number: k + 1,
                        atoms: parts[k].atoms.iter().collect(),
                        reason: format!("with atom {} moved, {reason}", atom + 1),
                    })?;
                let rows = found.gradient.iter().flatten();
                self.add_gradient(&m, &parts[k], weight, rows, &mut column);
                warnings.extend(found.warnings);
            }
            idle(k).push(model);
            Ok((column, warnings))
        };
        let order: Vec<usize> = (0..jobs.len()).collect();
        let mut done = 0;
        let results = run_jobs(&order, self.options.workers, &work, &mut |_, _| {
            done += 2;
            watch(done, 2 * jobs.len())
        });
        memory.models.clear();
        for (part, models) in parts.iter().zip(models) {
            let models = models.into_inner().unwrap_or_else(PoisonError::into_inner);
            let one = models.into_iter().next();
            memory
                .models
                .extend(one.map(|model| (part.atoms.clone(), model)));
        }
        let mut results = results?;

        // Always in the same order, so that the last digits do not depend on the workers.
        results.sort_by_key(|&(job, _)| job);
        let mut columns = Columns::new(m.atoms().len());
        for (job, (column, warnings)) in results {
            let (_, atom, axis) = jobs[job];
            for (row, slope) in column.as_flattened().iter().enumerate() {
                columns.sum[(row, 3 * atom + axis)] += slope;
            }
            columns.warn(warnings);
        }
        memory.chosen = Some(chosen);
        Ok(columns.finish())
    }

    /// The results, in the order of the parts.
    fn terms(
        &self,
        parts: &[Part],
        need: Need,
        kept: &mut HashMap<AtomSet, Box<dyn EnergyModel>>,
    ) -> Result<Vec<TermRecord>, MtaError> {
        let models: Vec<Mutex<Box<dyn EnergyModel>>> = parts
            .iter()
            .map(|part| kept.remove(&part.atoms))
            .map(|model| Mutex::new(model.unwrap_or_else(|| (self.make)(false))))
            .collect();
        let work = |k: usize| {
            let mut model = models[k].lock().unwrap_or_else(PoisonError::into_inner);
            self.term(k, &parts[k], &mut model, need)
        };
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
        let results = run_jobs(&largest_first(parts), self.options.workers, &work, seen);

        kept.clear();
        for (part, model) in parts.iter().zip(models) {
            let model = model.into_inner().unwrap_or_else(PoisonError::into_inner);
            kept.insert(part.atoms.clone(), model);
        }
        let mut results = results?;
        results.sort_by_key(|&(k, _)| k);
        Ok(results.into_iter().map(|(_, term)| term).collect())
    }

    /// Computes a term. If that fails, a careful model tries again and takes the place of the
    /// first. Also returns whether that was so.
    fn attempt(
        &self,
        model: &mut Box<dyn EnergyModel>,
        m: &Molecule,
        need: Need,
    ) -> Result<(Evaluation, bool), String> {
        match evaluate(model.as_ref(), m, need) {
            Ok(evaluation) => Ok((evaluation, false)),
            Err(_) => {
                *model = (self.make)(true);
                evaluate(model.as_ref(), m, need).map(|evaluation| (evaluation, true))
            }
        }
    }

    fn term(
        &self,
        k: usize,
        part: &Part,
        model: &mut Box<dyn EnergyModel>,
        need: Need,
    ) -> Result<TermRecord, MtaError> {
        let start = Instant::now();
        let result = self.attempt(model, &part.molecule, need);
        let (evaluation, repeated) = result.map_err(|reason| MtaError::Term {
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
            self.add_gradient(m, part, 1.0, term.gradient.iter().flatten(), &mut total);
        }
        total
    }

    /// Adds the gradient of a term with its sign and this weight.
    fn add_gradient<'a>(
        &self,
        m: &Molecule,
        part: &Part,
        weight: f64,
        rows: impl Iterator<Item = &'a [f64; 3]>,
        total: &mut [[f64; 3]],
    ) {
        let weight = weight * f64::from(part.coefficient);
        let mut rows = rows.map(|row| row.map(|g| weight * g));
        for (atom, row) in part.atoms.iter().zip(&mut rows) {
            for k in 0..3 {
                total[atom][k] += row[k];
            }
        }
        if !self.options.published_gradient {
            for (cap, row) in part.caps.iter().zip(rows) {
                cap.pass_back(m, row, total);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Memory> {
        // After a panic elsewhere some models are missing, and are then made anew.
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EnergyModel for MtaModel {
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        let (record, surface) = self.compute(m, need).map_err(|error| ModelError {
            message: error.to_string(),
            source: Some(Box::new(error)),
        })?;
        Ok(Evaluation {
            energy: record.energy,
            gradient: record.gradient,
            warnings: record.warnings,
            surface,
        })
    }
}

/// Whether the molecules differ in nothing but the positions of the atoms.
fn same_kind(a: &Molecule, b: &Molecule) -> bool {
    let elements = |m: &Molecule| m.atoms().iter().map(|a| a.element).collect::<Vec<_>>();
    (a.charge(), a.multiplicity()) == (b.charge(), b.multiplicity())
        && a.bonds() == b.bonds()
        && a.formal_charges() == b.formal_charges()
        && elements(a) == elements(b)
}

/// The parts by size, so that the last ones to finish are short.
fn largest_first(parts: &[Part]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..parts.len()).collect();
    let sizes: Vec<f64> = parts.iter().map(|part| size(&part.molecule)).collect();
    order.sort_by(|&i, &j| sizes[j].total_cmp(&sizes[i]));
    order
}

/// Results that cannot be used are failures.
pub(crate) fn evaluate(
    model: &dyn EnergyModel,
    m: &Molecule,
    need: Need,
) -> Result<Evaluation, String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::{carbons, octane};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Counts its calculations, and fails while told to.
    struct Counting(Arc<AtomicUsize>, Arc<Mutex<bool>>);

    impl EnergyModel for Counting {
        fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            if *self.1.lock().unwrap() {
                return Err(ModelError {
                    message: "no luck".to_string(),
                    source: None,
                });
            }
            Ok(Evaluation {
                energy: 1.0,
                gradient: (need == Need::Gradient).then(|| vec![[0.0; 3]; m.atoms().len()]),
                warnings: Vec::new(),
                surface: 0,
            })
        }
    }

    fn counting() -> (MakeModel, Arc<AtomicUsize>, Arc<Mutex<bool>>) {
        let (count, fails) = (Arc::default(), Arc::default());
        let (a, b) = (Arc::clone(&count), Arc::clone(&fails));
        let make = Box::new(move |_| {
            Box::new(Counting(Arc::clone(&a), Arc::clone(&b))) as Box<dyn EnergyModel>
        });
        (make, count, fails)
    }

    fn scaled(m: &Molecule, by: f64) -> Molecule {
        let positions = m.atoms().iter().map(|a| a.position.map(|x| by * x));
        m.with_positions(&positions.collect::<Vec<_>>()).unwrap()
    }

    /// Two fragments of octane that share its middle.
    fn halves(m: &Molecule) -> FragmentSet {
        let units = Units::new(m);
        let part = |range: std::ops::Range<usize>| units.whole(&range.collect());
        FragmentSet::new(m, &units, vec![part(0..5), part(3..8)], None).unwrap()
    }

    #[test]
    fn given_fragments_stay_with_a_warning() {
        let m = octane();
        let (make, ..) = counting();
        let model = MtaModel::with_fragments(halves(&m), MtaOptions::default(), make);
        let fallen = |by: f64| {
            let record = model.run(&scaled(&m, by), Need::Energy).unwrap();
            assert_eq!(model.fragments().unwrap(), halves(&m));
            record
                .warnings
                .iter()
                .any(|w| w.contains("has fallen from"))
        };
        // The first geometry counts, not the one before.
        assert_eq!(
            [1.0, 0.95, 0.88, 0.95].map(fallen),
            [false, false, true, false]
        );

        let positions = |by: f64| {
            let atoms = scaled(&m, by);
            atoms.atoms().iter().map(|a| a.position).collect()
        };
        model
            .follow(&m, &[positions(0.95), positions(1.0)])
            .unwrap();
        assert!(!fallen(0.88));
        assert!(fallen(0.84));
    }

    #[test]
    fn given_fragments_grow_where_caps_clash() {
        // Atoms 0 and 4 end a horseshoe and nearly touch when it is closed.
        let bent = |open: f64| {
            carbons(
                &[
                    [0.7 - open, 1.33, 0.0],
                    [0.0, 0.0, 0.0],
                    [1.0, -1.1, 0.0],
                    [2.0, 0.0, 0.0],
                    [1.3 + open, 1.33, 0.0],
                    [1.0, -2.6, 0.0],
                    [1.0, -4.1, 0.0],
                ],
                &[(0, 1), (1, 2), (2, 3), (3, 4), (2, 5), (5, 6)],
            )
        };
        let mains = [vec![0, 1, 2, 3], vec![1, 2, 3, 4], vec![2, 5, 6]];
        let mains = mains.map(|atoms| atoms.into_iter().collect()).to_vec();
        let (open, closed) = (bent(2.5), bent(0.0));
        let set = FragmentSet::new(&open, &Units::new(&open), mains, None).unwrap();
        let (make, ..) = counting();
        let model = MtaModel::with_fragments(set.clone(), MtaOptions::default(), make);
        // Bare carbon atoms cannot be computed.
        let first = model.choose(&open, None).unwrap();
        assert_eq!(first.set, set);
        let grown = model.choose(&closed, Some(&first)).unwrap();
        assert_ne!(grown.set, set);
        assert!(!grown.set.has_clash(&closed));
        // They do not go back.
        assert_eq!(model.choose(&open, Some(&grown)).unwrap().set, grown.set);
    }

    #[test]
    fn failures_leave_the_fragments_alone() {
        let m = octane();
        let (make, _, fails) = counting();
        let limits = FragmentLimits {
            goodness: 2.9 / BOHR_IN_ANGSTROM,
            most_atoms: None,
        };
        let fragmenter = Box::new(crate::SphereFragmenter);
        let model = MtaModel::new(fragmenter, limits, MtaOptions::default(), make);
        let first = model.evaluate(&m, Need::Energy).unwrap().surface;
        // So much smaller that other fragments are needed.
        let small = scaled(&m, 0.6);
        *fails.lock().unwrap() = true;
        assert!(model.evaluate(&small, Need::Energy).is_err());
        assert_eq!(model.fragments().unwrap().id(), first);
        *fails.lock().unwrap() = false;
        assert_eq!(model.evaluate(&m, Need::Energy).unwrap().surface, first);
        assert_ne!(model.evaluate(&small, Need::Energy).unwrap().surface, first);
        // Nor does another molecule get these fragments.
        let other = carbons(&[[0.0; 3], [1.5, 0.0, 0.0]], &[(0, 1)]);
        model.run(&other, Need::Energy).unwrap();
        assert_eq!(model.fragments().unwrap().mains().len(), 1);
    }

    #[test]
    fn the_last_geometry_is_not_computed_again() {
        let m = octane();
        let (make, count, _) = counting();
        let model = MtaModel::with_fragments(halves(&m), MtaOptions::default(), make);
        let computed = |m: &Molecule, need: Option<Need>| {
            count.store(0, Ordering::Relaxed);
            let record = need.map_or_else(|| model.record_at(m), |need| model.run(m, need));
            assert_eq!(
                record.unwrap().gradient.is_some(),
                need != Some(Need::Energy)
            );
            count.load(Ordering::Relaxed)
        };
        assert_eq!(computed(&m, Some(Need::Energy)), 3);
        assert_eq!(computed(&m, None), 3);
        assert_eq!(computed(&m, None), 0);
        assert_eq!(computed(&scaled(&m, 1.01), None), 3);
    }

    #[test]
    fn labels_have_every_setting() {
        let m = octane();
        let options = MtaOptions {
            published_gradient: true,
            radical_atoms: vec![6, 2],
            workers: 3,
            model: "method HF; basis STO-3G".to_string(),
        };
        let limits = |most_atoms| FragmentLimits {
            goodness: 4.0 / BOHR_IN_ANGSTROM,
            most_atoms,
        };
        let automatic = |most, options: &MtaOptions| {
            let fragmenter = Box::new(crate::SphereFragmenter);
            MtaModel::new(fragmenter, limits(most), options.clone(), counting().0).label()
        };
        assert_eq!(
            automatic(Some(40), &options),
            "MTA; R-goodness 4 Å; size limit 40; published gradient; radical atoms 3,7; \
             method HF; basis STO-3G"
        );
        let plain = MtaOptions {
            model: "HF".to_string(),
            ..MtaOptions::default()
        };
        assert_eq!(
            automatic(None, &plain),
            "MTA; R-goodness 4 Å; size limit automatic; HF"
        );
        let given = MtaModel::with_fragments(halves(&m), plain, counting().0).label();
        let id = halves(&m).id();
        assert_eq!(given, format!("MTA; given fragments {id:016x}; HF"));
    }
}
