//! The optimizer on model potentials and on Hartree-Fock energies.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use meta_mol::{
    Atom, BOHR_IN_ANGSTROM, Element, EnergyModel, Evaluation, ModelError, Molecule, Need, read_xyz,
};
use meta_opt::{Limits, OptError, OptOptions, Optimized, Step, optimize};
use meta_scf::{QmEngine, Theory};

type Vector = [f64; 3];

macro_rules! read {
    ($name:literal) => {
        read_xyz(include_str!(concat!("geometries/", $name, ".xyz")), 0, 1).unwrap()
    };
}

/// Positions in ångström.
fn molecule(atoms: &[(&str, Vector)]) -> Molecule {
    let atoms = atoms.iter().map(|&(symbol, p)| Atom {
        element: Element::from_symbol(symbol).unwrap(),
        position: p.map(|v| v / BOHR_IN_ANGSTROM),
    });
    Molecule::new(atoms.collect(), 0, 1).unwrap()
}

fn positions(m: &Molecule) -> Vec<Vector> {
    m.atoms().iter().map(|a| a.position).collect()
}

fn distance(a: Vector, b: Vector) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

/// In degrees.
fn angle(m: &Molecule, [i, j, k]: [usize; 3]) -> f64 {
    let x = positions(m);
    let [a, b, c] = [
        distance(x[i], x[j]),
        distance(x[j], x[k]),
        distance(x[i], x[k]),
    ];
    let cosine = (a * a + b * b - c * c) / (2.0 * a * b);
    cosine.clamp(-1.0, 1.0).acos().to_degrees()
}

/// A model from a function that also gets the number of the call, from 1.
struct Model<F> {
    calls: AtomicUsize,
    f: F,
}

impl<F> Model<F>
where
    F: Fn(usize, &Molecule) -> Result<Evaluation, ModelError> + Send + Sync,
{
    fn new(f: F) -> Self {
        let calls = AtomicUsize::new(0);
        Self { calls, f }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

impl<F> EnergyModel for Model<F>
where
    F: Fn(usize, &Molecule) -> Result<Evaluation, ModelError> + Send + Sync,
{
    fn evaluate(&self, m: &Molecule, need: Need) -> Result<Evaluation, ModelError> {
        assert_eq!(need, Need::Gradient);
        (self.f)(self.calls.fetch_add(1, Ordering::Relaxed) + 1, m)
    }
}

fn failure() -> ModelError {
    ModelError {
        message: "the model gave up".to_string(),
        source: None,
    }
}

/// Springs between pairs of atoms: atoms, length at rest, and strength.
type Springs = Vec<(usize, usize, f64, f64)>;

fn stretched(springs: &Springs, m: &Molecule) -> Evaluation {
    let x = positions(m);
    let mut gradient = vec![[0.0; 3]; x.len()];
    let mut energy = 0.0;
    for &(i, j, rest, strength) in springs {
        let r = distance(x[i], x[j]);
        energy += 0.5 * strength * (r - rest).powi(2);
        for k in 0..3 {
            let g = strength * (r - rest) * (x[i][k] - x[j][k]) / r;
            gradient[i][k] += g;
            gradient[j][k] -= g;
        }
    }
    Evaluation {
        energy,
        gradient: Some(gradient),
        warnings: Vec::new(),
        surface: 0,
    }
}

/// Springs with their minimum at the geometry of ethanol, and a start some way from it.
fn ethanol_springs() -> (Springs, Molecule) {
    let m = read!("ethanol");
    let x = positions(&m);
    let mut springs = Vec::new();
    for i in 0..x.len() {
        for j in 0..i {
            let r = distance(x[i], x[j]);
            springs.push((i, j, r, if r < 3.0 { 0.4 } else { 0.02 }));
        }
    }
    let mut state = 17_u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
    };
    let start: Vec<Vector> = x.iter().map(|p| p.map(|v| v + 0.4 * random())).collect();
    (springs, m.with_positions(&start).unwrap())
}

fn hartree_fock() -> QmEngine {
    QmEngine::new(Theory::HartreeFock, "STO-3G")
}

fn run(m: &Molecule, model: &dyn EnergyModel) -> Result<Optimized, OptError> {
    with(m, model, &OptOptions::default())
}

fn with(m: &Molecule, model: &dyn EnergyModel, o: &OptOptions) -> Result<Optimized, OptError> {
    optimize(m, model, o, Vec::new(), &mut |_| ControlFlow::Continue(()))
}

#[test]
fn water_reaches_its_minimum() {
    let (s, c) = 95_f64.to_radians().sin_cos();
    let start = molecule(&[
        ("O", [0.0; 3]),
        ("H", [1.1, 0.0, 0.0]),
        ("H", [1.1 * c, 1.1 * s, 0.0]),
    ]);
    let mut numbers = Vec::new();
    let mut last = None;
    let o = OptOptions::default();
    let result = optimize(&start, &hartree_fock(), &o, Vec::new(), &mut |p| {
        numbers.push(p.number);
        last = Some((
            p.converged,
            p.max_gradient,
            p.rms_gradient,
            p.max_step,
            p.rms_step,
        ));
        ControlFlow::Continue(())
    })
    .unwrap();
    assert!((result.energy + 74.9659).abs() < 1e-4, "{}", result.energy);
    assert!(result.steps <= 8, "{} steps", result.steps);
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert_eq!(numbers, (1..=result.steps).collect::<Vec<_>>());
    let (converged, max_gradient, rms_gradient, max_step, rms_step) = last.unwrap();
    let limits = o.limits;
    assert!(converged && max_gradient < limits.max_gradient && max_step < limits.max_step);
    assert!(rms_gradient < limits.rms_gradient && rms_step < limits.rms_step);
    let largest = result.gradient.as_flattened().iter();
    assert_eq!(largest.fold(0.0, |m: f64, g| m.max(g.abs())), max_gradient);

    let again = run(&result.molecule, &hartree_fock()).unwrap();
    assert_eq!(again.steps, 1);
    assert_eq!(again.molecule, result.molecule);
}

#[test]
fn butyne_with_nearly_linear_bends_converges() {
    // Bends of 173.7° and 175.3° at the two middle atoms.
    let m = read!("2-butyne");
    let mut x = positions(&m);
    for (center, group, by) in [
        (2, [0, 4, 5, 6], 6.3_f64.to_radians()),
        (3, [1, 7, 8, 9], 4.7_f64.to_radians()),
    ] {
        let (s, c) = by.sin_cos();
        for atom in group {
            let d = [0, 1, 2].map(|k| x[atom][k] - x[center][k]);
            let turned = if center == 2 {
                [c * d[0] - s * d[1], s * d[0] + c * d[1], d[2]]
            } else {
                [c * d[0] - s * d[2], d[1], s * d[0] + c * d[2]]
            };
            x[atom] = [0, 1, 2].map(|k| x[center][k] + turned[k]);
        }
    }
    let start = m.with_positions(&x).unwrap();
    assert!((angle(&start, [0, 2, 3]) - 173.7).abs() < 0.1);
    assert!((angle(&start, [2, 3, 1]) - 175.3).abs() < 0.1);
    let result = run(&start, &hartree_fock()).unwrap();
    assert!(result.steps <= 14, "{} steps", result.steps);
    for atoms in [[0, 2, 3], [2, 3, 1]] {
        assert!(angle(&result.molecule, atoms) > 179.0);
    }
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
}

#[test]
fn bent_hcn_becomes_linear() {
    let (s, c) = 30_f64.to_radians().sin_cos();
    let start = molecule(&[
        ("H", [1.1 * c, 1.1 * s, 0.0]),
        ("C", [0.0; 3]),
        ("N", [-1.15, 0.0, 0.0]),
    ]);
    let result = run(&start, &hartree_fock()).unwrap();
    assert!(angle(&result.molecule, [0, 1, 2]) > 179.5);
    assert!(result.steps <= 14, "{} steps", result.steps);
}

#[test]
fn linear_chain_can_bend() {
    let (s, c) = 1_f64.to_radians().sin_cos();
    let start = molecule(&[
        ("O", [1.2 * c, 1.2 * s, 0.0]),
        ("C", [0.0; 3]),
        ("O", [-1.2, 0.0, 0.0]),
    ]);
    // Two sides of 2.3 bohr and a third that needs 120° between them.
    let springs = vec![
        (0, 1, 2.3, 0.6),
        (1, 2, 2.3, 0.6),
        (0, 2, 2.3 * 3_f64.sqrt(), 0.2),
    ];
    let model = Model::new(|_, m| Ok(stretched(&springs, m)));
    let result = run(&start, &model).unwrap();
    let found = angle(&result.molecule, [0, 1, 2]);
    assert!((found - 120.0).abs() < 0.1, "{found}");
    assert_eq!(result.steps, model.calls());
}

#[test]
fn separate_molecules_converge() {
    let water = [
        ("O", [0.0, 0.0, 0.0]),
        ("H", [0.96, 0.0, 0.0]),
        ("H", [-0.24, 0.93, 0.0]),
    ];
    let put = |shift: Vector| water.map(|(s, p)| (s, [0, 1, 2].map(|k| p[k] + shift[k])));
    let [o, h, k] = put([2.9, 0.2, 0.3]);
    let dimer = [water[0], water[1], water[2], o, h, k];
    let [o, h, k] = put([0.2, 2.9, 0.1]);
    let dioxide = [
        ("O", [-1.16, 0.0, 0.0]),
        ("C", [0.0; 3]),
        ("O", [1.16, 0.0, 0.0]),
        o,
        h,
        k,
    ];
    let neon = [("Ne", [0.0, 0.0, 3.2]), water[0], water[1], water[2]];
    std::thread::scope(|scope| {
        for (name, m) in [
            ("water dimer", molecule(&dimer)),
            ("CO2 with water", molecule(&dioxide)),
            ("neon with water", molecule(&neon)),
        ] {
            scope.spawn(move || {
                let result = run(&m, &hartree_fock()).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(result.warnings.is_empty(), "{name}: {:?}", result.warnings);
                assert!(result.steps <= 40, "{name}: {} steps", result.steps);
            });
        }
    });
}

#[test]
fn atom_is_done_at_once() {
    let result = run(&molecule(&[("He", [0.1, 0.2, 0.3])]), &hartree_fock()).unwrap();
    assert_eq!(result.steps, 1);
}

#[test]
fn diatomic_converges() {
    let start = molecule(&[("N", [0.0; 3]), ("N", [0.7, 0.7, 0.7])]);
    let result = run(&start, &hartree_fock()).unwrap();
    let x = positions(&result.molecule);
    let bond = distance(x[0], x[1]) * BOHR_IN_ANGSTROM;
    // Hartree-Fock with STO-3G: 1.134 Å.
    assert!((bond - 1.134).abs() < 0.002, "{bond}");
}

#[test]
fn failed_energies_shorten_the_step() {
    let (springs, start) = ethanol_springs();
    let steady = run(&start, &Model::new(|_, m| Ok(stretched(&springs, m)))).unwrap();

    let once = Model::new(|call, m| match call {
        3 => Err(failure()),
        _ => Ok(stretched(&springs, m)),
    });
    let result = run(&start, &once).unwrap();
    assert!((result.energy - steady.energy).abs() < 1e-5);
    assert_eq!(result.steps + 1, once.calls());

    let seen = std::sync::Mutex::new(Vec::new());
    let from_third = Model::new(|call, m| {
        seen.lock().unwrap().push(positions(m));
        match call {
            1 | 2 => Ok(stretched(&springs, m)),
            _ => Err(failure()),
        }
    });
    let error = run(&start, &from_third).unwrap_err();
    assert!(error.to_string().contains("the model gave up"), "{error}");
    assert!(matches!(error, OptError::Energy { step: 3, .. }));
    assert_eq!(from_third.calls(), 6);
    let seen = seen.lock().unwrap();
    let way = |to: usize| -> f64 {
        let atoms = seen[1].iter().zip(&seen[to]);
        atoms
            .map(|(a, b)| distance(*a, *b).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    for call in 3..6 {
        let ratio = way(call) / way(call - 1);
        assert!((ratio - 0.5).abs() < 0.2, "{ratio}");
    }

    let never = Model::new(|_, _| Err(failure()));
    let error = run(&start, &never).unwrap_err();
    assert!(matches!(error, OptError::Energy { step: 1, .. }));
    assert_eq!(never.calls(), 1);
}

#[test]
fn unusable_energies_are_failures() {
    let (springs, start) = ethanol_springs();
    for spoil in [
        |e: &mut Evaluation| e.energy = f64::NAN,
        |e: &mut Evaluation| e.gradient.as_mut().unwrap()[2][1] = f64::INFINITY,
        |e: &mut Evaluation| e.gradient.as_mut().unwrap().truncate(3),
    ] {
        let model = Model::new(move |_, m: &Molecule| {
            let mut e = stretched(&springs_of(m), m);
            spoil(&mut e);
            Ok(e)
        });
        let error = run(&start, &model).unwrap_err();
        assert!(matches!(error, OptError::Energy { step: 1, .. }), "{error}");
    }
    assert!(!springs.is_empty());
}

fn springs_of(m: &Molecule) -> Springs {
    (1..m.atoms().len()).map(|i| (i, 0, 2.0, 0.3)).collect()
}

#[test]
fn gradient_missing_is_an_error() {
    let (springs, start) = ethanol_springs();
    let model = Model::new(|_, m| {
        Ok(Evaluation {
            gradient: None,
            ..stretched(&springs, m)
        })
    });
    let error = run(&start, &model).unwrap_err();
    assert!(matches!(error, OptError::NoGradient), "{error}");
}

#[test]
fn surfaces_are_not_compared() {
    let (springs, start) = ethanol_springs();
    let plain = run(&start, &Model::new(|_, m| Ok(stretched(&springs, m)))).unwrap();
    assert!(plain.steps > 5);
    let jumping = Model::new(|call, m| {
        let mut e = stretched(&springs, m);
        if call >= 4 {
            e.energy += 1e-3;
            e.surface = 1;
        }
        Ok(e)
    });
    let result = run(&start, &jumping).unwrap();
    assert!(result.steps <= plain.steps + 2, "{}", result.steps);
    assert!((result.energy - 1e-3 - plain.energy).abs() < 1e-5);
}

#[test]
fn too_few_steps_is_an_error() {
    let (springs, start) = ethanol_springs();
    let model = Model::new(|_, m| Ok(stretched(&springs, m)));
    let o = OptOptions {
        max_steps: 2,
        ..OptOptions::default()
    };
    let error = with(&start, &model, &o).unwrap_err();
    assert!(
        matches!(error, OptError::NotConverged { steps: 2, .. }),
        "{error}"
    );
    assert_eq!(model.calls(), 2);
}

#[test]
fn watch_can_stop() {
    let (springs, start) = ethanol_springs();
    let model = Model::new(|_, m| Ok(stretched(&springs, m)));
    let error = optimize(
        &start,
        &model,
        &OptOptions::default(),
        Vec::new(),
        &mut |p| {
            if p.number == 3 {
                ControlFlow::Break("enough".to_string())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .unwrap_err();
    assert!(matches!(&error, OptError::Stopped { step: 3, reason } if reason == "enough"));
    assert_eq!(model.calls(), 3);
}

#[test]
fn bad_options_are_refused() {
    let (springs, start) = ethanol_springs();
    let model = Model::new(|_, m| Ok(stretched(&springs, m)));
    let good = OptOptions::default();
    let mut bad = vec![OptOptions {
        max_steps: 0,
        ..good
    }];
    for value in [0.0, -1.0, f64::NAN] {
        let limits = [
            Limits {
                max_gradient: value,
                ..good.limits
            },
            Limits {
                rms_gradient: value,
                ..good.limits
            },
            Limits {
                max_step: value,
                ..good.limits
            },
            Limits {
                rms_step: value,
                ..good.limits
            },
        ];
        bad.extend(limits.map(|limits| OptOptions { limits, ..good }));
        bad.push(OptOptions {
            trust: value,
            ..good
        });
        bad.push(OptOptions {
            largest_trust: value,
            ..good
        });
    }
    for o in bad {
        let error = with(&start, &model, &o).unwrap_err();
        assert!(matches!(error, OptError::BadOptions(_)), "{o:?}: {error}");
    }
    assert_eq!(model.calls(), 0);
}

#[test]
fn continuing_equals_not_stopping() {
    let (springs, start) = ethanol_springs();
    let model = Model::new(|_, m| Ok(stretched(&springs, m)));
    let mut steps: Vec<Step> = Vec::new();
    let o = OptOptions::default();
    let whole = optimize(&start, &model, &o, Vec::new(), &mut |p| {
        steps.push(p.step.clone());
        ControlFlow::Continue(())
    })
    .unwrap();
    assert!(whole.steps > 5);

    let rest = Model::new(|_, m| Ok(stretched(&springs, m)));
    let mut numbers = Vec::new();
    let continued = optimize(&start, &rest, &o, steps[..4].to_vec(), &mut |p| {
        numbers.push(p.number);
        ControlFlow::Continue(())
    })
    .unwrap();
    assert!((continued.energy - whole.energy).abs() < 1e-9);
    assert_eq!(continued.steps, whole.steps);
    assert_eq!(rest.calls(), whole.steps - 4);
    assert_eq!(numbers, (5..=whole.steps).collect::<Vec<_>>());

    // A run that was finished stays so.
    let nothing = Model::new(|_, _| Err(failure()));
    let same = optimize(&start, &nothing, &o, steps, &mut |_| {
        ControlFlow::Continue(())
    })
    .unwrap();
    assert_eq!((same.energy, same.steps), (whole.energy, whole.steps));
}

#[test]
fn other_molecules_are_not_continued() {
    let (springs, start) = ethanol_springs();
    let model = Model::new(|_, m| Ok(stretched(&springs, m)));
    let o = OptOptions::default();
    let e = stretched(&springs, &start);
    let step = Step {
        positions: positions(&start),
        energy: e.energy,
        gradient: e.gradient.unwrap(),
        surface: 0,
    };
    let mut fewer = step.clone();
    fewer.positions.pop();
    let mut moved = step.clone();
    moved.positions[3][0] += 0.01;
    let mut broken = step;
    broken.gradient.pop();
    for earlier in [fewer, moved, broken] {
        let run = optimize(&start, &model, &o, vec![earlier], &mut |_| {
            ControlFlow::Continue(())
        });
        assert!(matches!(run, Err(OptError::Mismatch(_))));
    }
    assert_eq!(model.calls(), 0);
}

#[test]
fn rigid_motion_does_not_matter() {
    let m = read!("ethanol");
    let (s, c) = 0.8_f64.sin_cos();
    let turn = |[x, y, z]: Vector| {
        let (x, y) = (c * x - s * y, s * x + c * y);
        [x + 3.0, c * y - s * z - 5.0, s * y + c * z + 1.0]
    };
    let turned: Vec<Vector> = positions(&m).into_iter().map(turn).collect();
    let turned = m.with_positions(&turned).unwrap();
    let [a, b] = [&m, &turned].map(|m| run(m, &hartree_fock()).unwrap());
    assert_eq!(a.steps, b.steps);
    assert!(
        (a.energy - b.energy).abs() < 1e-8,
        "{} {}",
        a.energy,
        b.energy
    );
}
