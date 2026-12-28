//! The file of steps, and runs that are continued from it.

use std::fs;
use std::ops::ControlFlow;
use std::path::PathBuf;

use meta_mol::{Molecule, read_xyz};
use meta_opt::{
    Header, History, OptError, OptOptions, Progress, Step, optimize, optimize_with_history,
};
use meta_scf::{GridSpec, QmEngine, Theory};

/// A folder that is removed at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("metastudio-history-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("run.jsonl")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn water(charge: i32, multiplicity: u32) -> Molecule {
    let text = include_str!("geometries/water.xyz");
    read_xyz(text, charge, multiplicity).unwrap()
}

fn header() -> Header {
    Header::new(&water(0, 1), "method hf; basis STO-3G")
}

fn steps() -> Vec<Step> {
    let numbers = [1.0 / 3.0, -2.0e-17, 0.1 + 0.2, f64::MIN_POSITIVE, 1e300];
    let row = |k: usize| [0, 1, 2].map(|i| numbers[(i + k) % 5]);
    let step = |k: usize| Step {
        positions: (0..3).map(|i| row(i + k)).collect(),
        energy: -76.0 - numbers[k],
        gradient: (0..3).map(|i| row(2 * i + k)).collect(),
        surface: u64::MAX - k as u64,
    };
    (0..3).map(step).collect()
}

/// A file with three steps.
fn written(folder: &Folder) -> PathBuf {
    let mut history = History::create(&folder.file(), &header()).unwrap();
    for step in steps() {
        history.append(&step).unwrap();
    }
    folder.file()
}

#[test]
fn steps_survive_the_file() {
    let folder = Folder::new("survive");
    let path = written(&folder);
    let (mut history, read) = History::resume(&path, &header()).unwrap();
    assert_eq!(read, steps());
    history.append(&steps()[0]).unwrap();
    // On disk without closing the file.
    let (_, read) = History::resume(&path, &header()).unwrap();
    assert_eq!(read.len(), 4);
    assert_eq!(read[3], steps()[0]);
}

#[test]
fn cut_off_last_line_is_dropped() {
    let folder = Folder::new("cut");
    let path = written(&folder);
    let whole = fs::read(&path).unwrap();
    // Also if only the line end is missing.
    for missing in [1, 40] {
        fs::write(&path, &whole[..whole.len() - missing]).unwrap();
        let (mut history, read) = History::resume(&path, &header()).unwrap();
        assert_eq!(read, steps()[..2]);
        history.append(&steps()[2]).unwrap();
        assert_eq!(fs::read(&path).unwrap(), whole);
    }
}

#[test]
fn damaged_line_is_named() {
    let folder = Folder::new("damaged");
    let path = written(&folder);
    let whole = fs::read_to_string(&path).unwrap();
    let mut lines: Vec<&str> = whole.lines().collect();
    lines[2] = "{\"energy\": 1";
    let damaged = lines.join("\n") + "\n";
    fs::write(&path, &damaged).unwrap();
    let error = History::resume(&path, &header()).err().unwrap();
    let message = error.to_string();
    assert!(matches!(error, OptError::File { .. }));
    assert!(
        message.contains("line 3") && message.contains("run.jsonl"),
        "{message}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), damaged);

    for other in ["", "no line end", "something else\n"] {
        fs::write(&path, other).unwrap();
        let error = History::resume(&path, &header()).err().unwrap();
        assert!(matches!(error, OptError::File { .. }), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), other);
    }
    fs::remove_file(&path).unwrap();
    let error = History::resume(&path, &header()).err().unwrap();
    assert!(error.to_string().contains("run.jsonl"), "{error}");
    assert!(!path.exists());
}

#[test]
fn existing_file_is_not_overwritten() {
    let folder = Folder::new("existing");
    let path = written(&folder);
    let before = fs::read(&path).unwrap();
    let error = History::create(&path, &header()).err().unwrap();
    let message = error.to_string();
    assert!(
        message.contains("run.jsonl") && message.contains("exists"),
        "{message}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn other_calculations_are_refused() {
    let folder = Folder::new("others");
    let path = folder.file();
    let engine = |method: &str, basis: &str, grid| {
        QmEngine::new(Theory::parse(method, grid).unwrap(), basis)
    };
    let default = GridSpec::DEFAULT;
    let written_for = |m: &Molecule, e: &QmEngine| Header::new(m, &e.label(m).unwrap());
    let mut ammonia = include_str!("geometries/ammonia.xyz").to_string();
    ammonia = ammonia.replacen('4', "3", 1);
    ammonia.truncate(ammonia.trim_end().rfind('\n').unwrap());
    let other_atoms = read_xyz(&ammonia, 0, 2).unwrap();

    let first = engine("pbe", "6-31G*", default);
    drop(History::create(&path, &written_for(&water(0, 1), &first)).unwrap());
    for (word, m, e) in [
        ("method", water(0, 1), engine("pbe0", "6-31G*", default)),
        ("basis", water(0, 1), engine("pbe", "STO-3G", default)),
        ("grid", water(0, 1), engine("pbe", "6-31G*", GridSpec::FINE)),
        ("charge", water(1, 2), first.clone()),
        ("multiplicity", water(0, 3), first.clone()),
        ("atoms", other_atoms, first.clone()),
    ] {
        let error = History::resume(&path, &written_for(&m, &e)).err().unwrap();
        let message = error.to_string();
        assert!(matches!(error, OptError::Mismatch(_)));
        assert!(message.contains(word), "{word}: {message}");
        // What is the same is not named.
        assert!(!message.contains("threshold"), "{message}");
    }
    // Another way to write the same basis set is no difference, nor is another version.
    let same = engine("PBE", "6-31g(d)", default);
    let mut header = written_for(&water(0, 1), &same);
    header.version = "99.0".to_string();
    assert_eq!(History::resume(&path, &header).unwrap().1, []);
}

#[test]
fn resumed_run_finishes() {
    let folder = Folder::new("resumed");
    let path = folder.file();
    let m = read_xyz(include_str!("geometries/ethanol.xyz"), 0, 1).unwrap();
    let engine = QmEngine::new(Theory::HartreeFock, "STO-3G");
    let header = Header::new(&m, &engine.label(&m).unwrap());
    let go_on = &mut |_: &Progress| ControlFlow::Continue(());
    let options = OptOptions::default();
    let whole = optimize(&m, &engine, &options, Vec::new(), &mut |_| {
        ControlFlow::Continue(())
    })
    .unwrap();

    let short = OptOptions {
        max_steps: 3,
        ..options
    };
    let stopped = optimize_with_history(&m, &engine, &header, &short, &path, false, go_on);
    assert!(matches!(
        stopped,
        Err(OptError::NotConverged { steps: 3, .. })
    ));
    let mut numbers = Vec::new();
    let engine = engine.reusing_density();
    let done = optimize_with_history(&m, &engine, &header, &options, &path, true, &mut |p| {
        numbers.push(p.number);
        ControlFlow::Continue(())
    })
    .unwrap();
    assert!((done.energy - whole.energy).abs() < 1e-7);
    assert_eq!(done.steps, whole.steps);
    assert_eq!(numbers, (4..=whole.steps).collect::<Vec<_>>());
    assert_eq!(History::resume(&path, &header).unwrap().1.len(), done.steps);
    // The record is that of the result.
    let record = engine.record_at(&done.molecule).unwrap();
    assert_eq!(record.gradient.as_ref(), Some(&done.gradient));
    assert_eq!(record.energy, done.energy);
}

#[test]
fn a_run_without_steps_leaves_no_new_file() {
    let folder = Folder::new("nothing");
    let path = folder.file();
    let m = water(0, 1);
    let mut engine = QmEngine::new(Theory::HartreeFock, "STO-3G");
    engine.options.max_iter = 2;
    let header = Header::new(&m, "x");
    let run = |resume| {
        let o = OptOptions::default();
        optimize_with_history(&m, &engine, &header, &o, &path, resume, &mut |_| {
            ControlFlow::Continue(())
        })
    };
    assert!(matches!(run(false), Err(OptError::Energy { step: 1, .. })));
    assert!(!path.exists());
    // One that was there stays.
    drop(History::create(&path, &header).unwrap());
    assert!(run(true).is_err());
    assert!(path.exists());
}
