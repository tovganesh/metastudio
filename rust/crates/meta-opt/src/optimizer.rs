//! The search for the geometry of lowest energy.

use std::ops::ControlFlow;

use faer::Mat;
use meta_mol::{EnergyModel, ModelError, Molecule, Need};
use serde::{Deserialize, Serialize};

use crate::OptError;
use crate::coords::{Coordinates, rms};
use crate::hessian::{model_hessian, update};
use crate::step::{NOISE, next_trust, propose};

/// An optimization has converged when the gradient, in hartree per bohr, and the next step, in
/// bohr, are below these: the largest component and the root mean square over all of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub max_gradient: f64,
    pub rms_gradient: f64,
    pub max_step: f64,
    pub rms_step: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_gradient: 4.5e-4,
            rms_gradient: 3e-4,
            max_step: 1.8e-3,
            rms_step: 1.2e-3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OptOptions {
    pub limits: Limits,
    /// Length of the longest first step, in bohr and radian.
    pub trust: f64,
    /// Length of the longest step of all.
    pub largest_trust: f64,
    /// Most energies computed, with those of an earlier run.
    pub max_steps: usize,
}

impl Default for OptOptions {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            trust: 0.3,
            largest_trust: 1.0,
            max_steps: 100,
        }
    }
}

/// A geometry with its energy and gradient, in atomic units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub positions: Vec<[f64; 3]>,
    pub energy: f64,
    pub gradient: Vec<[f64; 3]>,
    /// See [`Evaluation`](meta_mol::Evaluation).
    pub surface: u64,
}

/// What is known after a step.
#[derive(Clone, Copy, Debug)]
pub struct Progress<'a> {
    /// Counted from 1, which is the starting geometry.
    pub number: usize,
    pub step: &'a Step,
    /// Of the energy since the step before.
    pub change: Option<f64>,
    /// Of this step.
    pub max_gradient: f64,
    pub rms_gradient: f64,
    /// Of the way from the best geometry so far to the next one; infinite if none was found.
    pub max_step: f64,
    pub rms_step: f64,
    /// Whether the best geometry so far is the result.
    pub converged: bool,
}

#[derive(Clone, Debug)]
pub struct Optimized {
    pub molecule: Molecule,
    /// In hartree.
    pub energy: f64,
    /// In hartree per bohr.
    pub gradient: Vec<[f64; 3]>,
    /// Energies computed, with those of an earlier run.
    pub steps: usize,
    pub warnings: Vec<String>,
}

/// Finds a geometry of lowest energy near the given one.
///
/// `earlier` are the steps of a run to continue. `watch` sees every new step and can stop the
/// run by returning the reason.
pub fn optimize(
    m: &Molecule,
    model: &dyn EnergyModel,
    o: &OptOptions,
    earlier: Vec<Step>,
    watch: &mut dyn FnMut(&Progress) -> ControlFlow<String>,
) -> Result<Optimized, OptError> {
    check_options(o)?;
    check_earlier(m, &earlier)?;
    let known = earlier.len();
    let mut earlier = earlier.into_iter();
    let (first, warnings) = match earlier.next() {
        Some(step) => (step, Vec::new()),
        None => evaluate(model, m, 1)?,
    };
    let mut search = Search::new(m, *o, first, warnings);
    loop {
        let trial = search.trial();
        // The steps of the earlier run have been seen, and it did not end with them.
        if let Some(step) = earlier.next() {
            search.learn(step, Vec::new(), trial.as_ref());
            continue;
        }
        let converged = search.has_converged(trial.as_ref());
        let number = search.steps.len();
        let step = &search.steps[number - 1];
        let gradient = step.gradient.as_flattened();
        if number > known {
            let progress = Progress {
                number,
                step,
                change: (number > 1).then(|| step.energy - search.steps[number - 2].energy),
                max_gradient: largest(gradient),
                rms_gradient: rms(gradient),
                max_step: trial.as_ref().map_or(f64::INFINITY, |t| t.max_step),
                rms_step: trial.as_ref().map_or(f64::INFINITY, |t| t.rms_step),
                converged,
            };
            if let ControlFlow::Break(reason) = watch(&progress) {
                return Err(OptError::Stopped {
                    step: number,
                    reason,
                });
            }
        }
        if converged {
            return Ok(search.finish());
        }
        let Some(mut trial) = trial.filter(|_| number < o.max_steps) else {
            return Err(OptError::NotConverged {
                steps: number,
                max_gradient: largest(search.best().gradient.as_flattened()),
            });
        };
        let mut failures = 0;
        let (step, warnings) = loop {
            match evaluate(model, &trial.molecule, number + 1) {
                Err(OptError::Energy { .. }) if failures < RETRIES => {
                    failures += 1;
                    search.trust = 0.5 * trial.length;
                    trial = search.trial().ok_or(OptError::NotConverged {
                        steps: number,
                        max_gradient: largest(search.best().gradient.as_flattened()),
                    })?;
                }
                other => break other?,
            }
        };
        search.learn(step, warnings, Some(&trial));
    }
}

/// Shorter steps tried after the energy model has failed.
const RETRIES: usize = 3;
/// Steps that cannot be converted to positions, before the coordinates are changed.
const REFUSALS: usize = 5;
/// Largest difference, in bohr, between the start of a run and the molecule it is continued with.
const SAME: f64 = 1e-6;

/// A geometry worth computing.
struct Trial {
    molecule: Molecule,
    /// In the coordinates used.
    length: f64,
    /// Expected change of the energy.
    predicted: f64,
    /// In bohr.
    max_step: f64,
    rms_step: f64,
}

/// Everything known during a search. It follows from the steps alone, apart from failures of the
/// energy model.
struct Search {
    options: OptOptions,
    /// For everything but the positions.
    molecule: Molecule,
    steps: Vec<Step>,
    best: usize,
    /// About the best geometry, from the energy model.
    best_warnings: Vec<String>,
    /// From the search itself.
    warnings: Vec<String>,
    coordinates: Coordinates,
    hessian: Mat<f64>,
    trust: f64,
}

impl Search {
    fn new(m: &Molecule, options: OptOptions, first: Step, best_warnings: Vec<String>) -> Self {
        let coordinates = suitable(m);
        Self {
            options,
            hessian: model_hessian(m, &coordinates),
            coordinates,
            molecule: m.clone(),
            steps: vec![first],
            best: 0,
            best_warnings,
            warnings: Vec::new(),
            trust: options.trust,
        }
    }

    fn best(&self) -> &Step {
        &self.steps[self.best]
    }

    /// The best geometry so far.
    fn best_molecule(&self) -> Molecule {
        self.molecule
            .with_positions(&self.best().positions)
            .expect("an energy was computed for these positions")
    }

    /// Changes to other coordinates, and tells them all that was learned.
    fn change_to(&mut self, coordinates: Coordinates) {
        self.hessian = model_hessian(&self.best_molecule(), &coordinates);
        self.coordinates = coordinates;
        for pair in self.steps.windows(2) {
            if let Some((dq, dg)) = self.changes(&pair[0], &pair[1]) {
                update(&mut self.hessian, &dq, &dg);
            }
        }
    }

    /// Changes of the coordinates and of the gradient between two steps.
    /// `None` if the steps cannot be compared.
    fn changes(&self, from: &Step, to: &Step) -> Option<(Vec<f64>, Vec<f64>)> {
        if from.surface != to.surface {
            return None;
        }
        let c = &self.coordinates;
        let gradient = |step: &Step| {
            let b = c.decompose(&step.positions)?;
            Some(b.internal_gradient(&step.gradient))
        };
        let (before, after) = (gradient(from)?, gradient(to)?);
        let dq = c.difference(&c.values(&to.positions), &c.values(&from.positions));
        let dg = after.iter().zip(&before).map(|(a, b)| a - b).collect();
        Some((dq, dg))
    }

    /// Where to go from the best geometry. `None` if no way was found.
    fn trial(&mut self) -> Option<Trial> {
        if self.coordinates.is_stale(&self.best().positions) {
            self.change_to(suitable(&self.best_molecule()));
        }
        let trust = self.trust;
        for attempt in 0..3 * REFUSALS {
            if attempt == REFUSALS && !self.coordinates.is_cartesian() {
                self.change_to(suitable(&self.best_molecule()));
                self.trust = trust;
            }
            if attempt == 2 * REFUSALS && !self.coordinates.is_cartesian() {
                self.change_to(Coordinates::cartesian(&self.molecule));
                self.trust = trust;
                self.warnings.push(
                    "the internal coordinates failed, so the search went on in Cartesian ones"
                        .to_string(),
                );
            }
            let length = match self.attempt() {
                Ok(trial) => return Some(trial),
                Err(length) => length,
            };
            self.trust = 0.5 * length;
        }
        None
    }

    /// One proposal, or the length of the step that could not be made.
    fn attempt(&self) -> Result<Trial, f64> {
        let best = self.best();
        let x = &best.positions;
        let b = self.coordinates.decompose(x).ok_or(self.trust)?;
        let gradient = b.internal_gradient(&best.gradient);
        let proposal =
            propose(&self.hessian, &b.possible, &gradient, self.trust).ok_or(self.trust)?;
        let moved = self.coordinates.move_by(x, &proposal.dq);
        let moved = moved.ok_or(proposal.length)?;
        let molecule = self.molecule.with_positions(&moved);
        let molecule = molecule.map_err(|_| proposal.length)?;
        let pairs = moved.as_flattened().iter().zip(x.as_flattened());
        let change: Vec<f64> = pairs.map(|(a, b)| a - b).collect();
        Ok(Trial {
            molecule,
            length: proposal.length,
            predicted: proposal.predicted,
            max_step: largest(&change),
            rms_step: rms(&change),
        })
    }

    fn has_converged(&self, trial: Option<&Trial>) -> bool {
        let gradient = self.best().gradient.as_flattened();
        let limits = &self.options.limits;
        trial.is_some_and(|t| t.max_step < limits.max_step && t.rms_step < limits.rms_step)
            && largest(gradient) < limits.max_gradient
            && rms(gradient) < limits.rms_gradient
    }

    /// Takes in the step made by a trial.
    fn learn(&mut self, step: Step, warnings: Vec<String>, trial: Option<&Trial>) {
        let best = self.best();
        let change = step.energy - best.energy;
        let new_surface = step.surface != best.surface;
        if let Some((dq, dg)) = self.changes(best, &step) {
            update(&mut self.hessian, &dq, &dg);
        }
        if let Some(trial) = trial.filter(|_| !new_surface) {
            self.trust = next_trust(
                self.trust,
                trial.length,
                change,
                trial.predicted,
                self.options.largest_trust,
            );
        }
        self.steps.push(step);
        if new_surface || change <= NOISE {
            self.best = self.steps.len() - 1;
            self.best_warnings = warnings;
        }
    }

    fn finish(self) -> Optimized {
        let molecule = self.best_molecule();
        let best = &self.steps[self.best];
        Optimized {
            molecule,
            energy: best.energy,
            gradient: best.gradient.clone(),
            steps: self.steps.len(),
            warnings: [self.warnings, self.best_warnings].concat(),
        }
    }
}

/// Internal coordinates, or Cartesian ones where these miss something.
fn suitable(m: &Molecule) -> Coordinates {
    let internal = Coordinates::new(m);
    let x: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    if internal.is_complete(&x) {
        internal
    } else {
        Coordinates::cartesian(m)
    }
}

/// Computes a step. Numbers that cannot be used are failures of the model.
fn evaluate(
    model: &dyn EnergyModel,
    m: &Molecule,
    step: usize,
) -> Result<(Step, Vec<String>), OptError> {
    let failed = |source| OptError::Energy { step, source };
    let evaluation = model.evaluate(m, Need::Gradient).map_err(failed)?;
    let gradient = evaluation.gradient.ok_or(OptError::NoGradient)?;
    let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
    let finite = evaluation.energy.is_finite() && all_finite(&gradient);
    if gradient.len() != positions.len() || !finite {
        return Err(failed(ModelError {
            message: "the energy model returned numbers that are missing or not finite".to_string(),
            source: None,
        }));
    }
    let step = Step {
        positions,
        energy: evaluation.energy,
        gradient,
        surface: evaluation.surface,
    };
    Ok((step, evaluation.warnings))
}

fn check_options(o: &OptOptions) -> Result<(), OptError> {
    let Limits {
        max_gradient,
        rms_gradient,
        max_step,
        rms_step,
    } = o.limits;
    for (name, value) in [
        ("limit of the largest gradient", max_gradient),
        ("limit of the RMS gradient", rms_gradient),
        ("limit of the largest step", max_step),
        ("limit of the RMS step", rms_step),
        ("trust radius", o.trust),
        ("largest trust radius", o.largest_trust),
    ] {
        if !(value > 0.0 && value.is_finite()) {
            return Err(OptError::BadOptions(format!(
                "the {name} must be a positive number, not {value}"
            )));
        }
    }
    if o.trust > o.largest_trust {
        return Err(OptError::BadOptions(format!(
            "the trust radius {} must not be above the largest one, {}",
            o.trust, o.largest_trust
        )));
    }
    if o.max_steps == 0 {
        return Err(OptError::BadOptions(
            "at least one step must be allowed".to_string(),
        ));
    }
    Ok(())
}

fn check_earlier(m: &Molecule, earlier: &[Step]) -> Result<(), OptError> {
    let count = m.atoms().len();
    for (i, step) in earlier.iter().enumerate() {
        let number = i + 1;
        if step.positions.len() != count || step.gradient.len() != count {
            return Err(OptError::Mismatch(format!(
                "its step {number} is not for {count} atoms"
            )));
        }
        let finite = all_finite(&step.positions) && all_finite(&step.gradient);
        if !finite || !step.energy.is_finite() || m.with_positions(&step.positions).is_err() {
            return Err(OptError::Mismatch(format!(
                "its step {number} has numbers that cannot be right"
            )));
        }
    }
    if let Some(first) = earlier.first() {
        let start = m.atoms().iter().map(|a| a.position);
        let same = |(a, b): ([f64; 3], &[f64; 3])| (0..3).all(|k| (a[k] - b[k]).abs() < SAME);
        if !start.zip(&first.positions).all(same) {
            return Err(OptError::Mismatch(
                "it started from another geometry".to_string(),
            ));
        }
    }
    Ok(())
}

fn all_finite(v: &[[f64; 3]]) -> bool {
    v.as_flattened().iter().all(|v| v.is_finite())
}

fn largest(v: &[f64]) -> f64 {
    v.iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[cfg(test)]
mod tests {
    use meta_mol::read_xyz;

    use super::*;

    /// A search that has made one step, and the step it is to learn next.
    fn search() -> (Search, Step) {
        let text = include_str!("../tests/geometries/water.xyz");
        let m = read_xyz(text, 0, 1).unwrap();
        let positions: Vec<[f64; 3]> = m.atoms().iter().map(|a| a.position).collect();
        let mut first = Step {
            gradient: vec![[0.0; 3]; 3],
            positions,
            energy: -1.0,
            surface: 0,
        };
        first.gradient[1] = [0.02, 0.01, 0.0];
        let mut next = first.clone();
        next.positions[1][0] += 0.05;
        next.gradient[1] = [-0.03, 0.02, 0.0];
        (
            Search::new(&m, OptOptions::default(), first, Vec::new()),
            next,
        )
    }

    #[test]
    fn only_lower_energies_become_the_best() {
        for (energy, best) in [(-1.001, 1), (-1.0 + 5e-8, 1), (-0.999, 0)] {
            let (mut search, mut next) = search();
            let before = search.hessian.clone();
            next.energy = energy;
            search.learn(next, vec!["new".to_string()], None);
            assert_eq!(search.best, best);
            assert_eq!(search.best_warnings.len(), best);
            // Also a bad step teaches something.
            assert_ne!(search.hessian, before);
        }
    }

    #[test]
    fn nothing_is_learned_from_a_step_to_another_surface() {
        let (mut search, mut next) = search();
        let trial = search.trial();
        let (hessian, trust) = (search.hessian.clone(), search.trust);
        next.surface = 1;
        next.energy = -0.9;
        search.learn(next, Vec::new(), trial.as_ref());
        assert_eq!((search.best, search.trust), (1, trust));
        assert_eq!(search.hessian, hessian);
        // Nor when the steps are gone through again.
        search.change_to(suitable(&search.best_molecule()));
        let m = search.best_molecule();
        assert_eq!(
            search.hessian,
            model_hessian(&m, &Coordinates::new(&m)),
            "learned from two surfaces"
        );
    }
}
