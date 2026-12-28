//! The command as a user runs it.

use std::path::PathBuf;
use std::process::{Command, Output};

use meta_scf::RunRecord;

const WATER: &str = "3
water, in ångström
O   0.000000000000  -0.075791838132   0.000000000000
H   0.866811766563   0.601435735971   0.000000000000
H  -0.866811766563   0.601435735971   0.000000000000
";

/// A folder with water.xyz that is removed at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("metastudio-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("water.xyz"), WATER).unwrap();
        Self(path)
    }

    fn run(&self, arguments: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_metastudio"))
            .args(arguments.split_whitespace())
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn energy() {
    let folder = Folder::new("energy");
    let output = folder.run("energy water.xyz --method hf --basis 6-31G*");
    assert_eq!(text(&output.stderr), "");
    assert_eq!(output.status.code(), Some(0));
    let printed = text(&output.stdout);
    assert!(printed.contains("-75.97474826 hartree"), "{printed}");
    assert!(printed.contains("cartesian"), "{printed}");
    assert!(!printed.contains("radient"), "{printed}");
}

#[test]
fn gradient_with_every_option() {
    let folder = Folder::new("gradient");
    let output = folder.run(
        "gradient water.xyz --method HF --basis 6-31g(d) --spherical --threads 2 --json out.json \
         --charge 0 --multiplicity 1 --max-iter 50",
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    assert!(printed.contains("-75.97368047 hartree"), "{printed}");
    assert!(printed.contains("-0.12252"), "{printed}");
    let json = std::fs::read_to_string(folder.0.join("out.json")).unwrap();
    let record: RunRecord = serde_json::from_str(&json).unwrap();
    assert!((record.energy - -75.9736804699).abs() < 1e-7);
    assert_eq!(record.threads, 2);
    assert_eq!(record.gradient.unwrap().len(), 3);
}

#[test]
fn an_ion_with_a_functional() {
    let folder = Folder::new("ion");
    let output = folder.run(
        "energy water.xyz --method pbe --basis sto-3g --charge 1 --multiplicity 2 --fine-grid \
         --density-fitting --json out.json",
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    // An approximation is not hidden.
    assert!(text(&output.stderr).contains("warning: "));
    let json = std::fs::read_to_string(folder.0.join("out.json")).unwrap();
    let record: RunRecord = serde_json::from_str(&json).unwrap();
    assert_eq!((record.charge, record.multiplicity), (1, 2));
    assert_eq!(record.grid.unwrap().angular, 590);
    assert_eq!(record.approximations.len(), 1);
}

#[test]
fn failures() {
    let folder = Folder::new("failures");
    std::fs::write(folder.0.join("bad.xyz"), "3\n\nO 0 0 0\n").unwrap();
    for (arguments, reason) in [
        ("energy none.xyz --method hf --basis sto-3g", "none.xyz"),
        ("energy bad.xyz --method hf --basis sto-3g", "line 4"),
        ("energy water.xyz --method hf --basis nonsense", "nonsense"),
        ("energy water.xyz --method b3lyp --basis sto-3g", "b3lyp5"),
        (
            "energy water.xyz --method hf --basis sto-3g --max-iter 2",
            "converge",
        ),
        (
            "energy water.xyz --method hf --basis sto-3g --charge 1",
            "multiplicity",
        ),
        (
            "gradient water.xyz --method hf --basis sto-3g --density-fitting",
            "gradient",
        ),
    ] {
        let output = folder.run(arguments);
        let (printed, message) = (text(&output.stdout), text(&output.stderr));
        assert_eq!(output.status.code(), Some(1), "{arguments}: {message}");
        assert_eq!(printed, "", "{arguments}");
        assert_eq!(message.lines().count(), 1, "{arguments}: {message}");
        assert!(message.contains(reason), "{arguments}: {message}");
    }
}

#[test]
fn a_result_is_shown_even_if_it_cannot_be_saved() {
    let folder = Folder::new("unsaved");
    let output = folder.run("energy water.xyz --method hf --basis sto-3g --json none/out.json");
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stdout).contains("-74.94207995 hartree"));
    assert!(text(&output.stderr).contains("out.json"));
}

#[test]
fn contradicting_options() {
    let folder = Folder::new("options");
    let output = folder.run("energy water.xyz --method hf --basis sto-3g --cartesian --spherical");
    assert_eq!(output.status.code(), Some(2));
    let output = folder.run("energy water.xyz --method hf --basis sto-3g --threads 0");
    assert_eq!(output.status.code(), Some(2));
}

/// Numbers and energies of the steps in the table.
fn table(printed: &str) -> Vec<(usize, f64)> {
    let lines = printed.lines().skip_while(|l| !l.starts_with("Step "));
    let rows = lines.skip(1).map_while(|line| {
        let mut fields = line.split_whitespace();
        Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
    });
    rows.collect()
}

#[test]
fn optimization() {
    let folder = Folder::new("optimization");
    let command = "optimize water.xyz --method hf --basis sto-3g";
    let output = folder.run(&format!("{command} --json out.json"));
    assert_eq!(text(&output.stderr), "");
    assert_eq!(output.status.code(), Some(0));
    let printed = text(&output.stdout);
    let steps = table(&printed);
    assert!(steps.len() > 2, "{printed}");
    assert!(
        printed.contains(&format!("{} steps", steps.len())),
        "{printed}"
    );
    for part in ["water-opt.xyz", "water-opt.jsonl", "Mulliken", "Gradient"] {
        assert!(printed.contains(part), "{part}: {printed}");
    }
    let json = std::fs::read_to_string(folder.0.join("out.json")).unwrap();
    let record: RunRecord = serde_json::from_str(&json).unwrap();
    // PySCF and geomeTRIC.
    assert!(
        (record.energy - -74.9659012).abs() < 1e-6,
        "{}",
        record.energy
    );
    assert!((record.energy - steps.last().unwrap().1).abs() < 1e-7);

    let geometry = std::fs::read_to_string(folder.0.join("water-opt.xyz")).unwrap();
    let comment = geometry.lines().nth(1).unwrap();
    for part in [format!("{:.8}", record.energy).as_str(), "hf", "STO-3G"] {
        assert!(comment.contains(part), "{comment}");
    }
    let history = std::fs::read_to_string(folder.0.join("water-opt.jsonl")).unwrap();
    assert_eq!(history.lines().count(), steps.len() + 1);
    let again = folder.run("energy water-opt.xyz --method hf --basis sto-3g --json again.json");
    assert_eq!(again.status.code(), Some(0));
    let json = std::fs::read_to_string(folder.0.join("again.json")).unwrap();
    let read_back: RunRecord = serde_json::from_str(&json).unwrap();
    assert!((read_back.energy - record.energy).abs() < 1e-7);

    // Neither file is replaced, whichever is in the way.
    for (arguments, name) in [
        (command.to_string(), "water-opt.xyz"),
        (format!("{command} --out new.xyz"), "water-opt.jsonl"),
        (format!("{command} --resume"), "water-opt.xyz"),
    ] {
        let refused = folder.run(&arguments);
        let message = text(&refused.stderr);
        assert_eq!(refused.status.code(), Some(1));
        assert_eq!(text(&refused.stdout), "");
        assert!(message.contains(name), "{message}");
        assert_eq!(
            message.contains("--resume"),
            name.ends_with("jsonl"),
            "{message}"
        );
    }
    let file = |name: &str| std::fs::read_to_string(folder.0.join(name)).unwrap();
    assert_eq!(file("water-opt.xyz"), geometry);
    assert_eq!(file("water-opt.jsonl"), history);
    assert!(!folder.0.join("new.xyz").exists());

    // A finished run can be asked for its result again.
    let same = folder.run(&format!("{command} --resume --out new.xyz"));
    assert_eq!(same.status.code(), Some(0), "{}", text(&same.stderr));
    assert!(text(&same.stdout).contains(&format!("{} steps", steps.len())));
    assert_eq!(file("water-opt.jsonl"), history);
}

#[test]
fn optimization_that_is_continued() {
    let folder = Folder::new("continued");
    let command = "optimize water.xyz --method hf --basis sto-3g";
    let short = folder.run(&format!("{command} --max-steps 2"));
    assert_eq!(short.status.code(), Some(1));
    let message = text(&short.stderr);
    assert!(
        message.contains("--resume") && message.contains("--max-steps"),
        "{message}"
    );
    assert_eq!(table(&text(&short.stdout)).len(), 2);
    assert!(!folder.0.join("water-opt.xyz").exists());

    let other = folder.run("optimize water.xyz --method hf --basis 3-21g --resume");
    assert_eq!(other.status.code(), Some(1));
    let message = text(&other.stderr);
    assert!(
        message.contains("basis STO-3G") && message.contains("basis 3-21G"),
        "{message}"
    );

    let rest = folder.run(&format!("{command} --resume"));
    assert_eq!(rest.status.code(), Some(0), "{}", text(&rest.stderr));
    let steps = table(&text(&rest.stdout));
    assert_eq!(steps[0].0, 3);
    assert!(folder.0.join("water-opt.xyz").exists());
}

#[test]
fn optimizations_that_cannot_start() {
    let folder = Folder::new("cannot-start");
    let command = "optimize water.xyz --method hf --basis sto-3g";
    for (more, reason) in [
        ("--density-fitting", "density fitting"),
        ("--max-iter 2", "converge"),
        ("--max-steps 0", "one step"),
        ("--resume", "water-opt.jsonl"),
        ("--out result.pdb", ".xyz"),
        ("--out none/a.xyz", "none"),
        ("--history none/a.jsonl", "none"),
        ("--json none/a.json", "none"),
        ("--out a.xyz --history a.xyz", "a.xyz"),
        ("--history a.json --json a.json", "a.json"),
    ] {
        let output = folder.run(&format!("{command} {more}"));
        let message = text(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{more}: {message}");
        assert_eq!(text(&output.stdout), "", "{more}");
        assert_eq!(message.lines().count(), 1, "{more}: {message}");
        assert!(message.contains(reason), "{more}: {message}");
        let files = std::fs::read_dir(&folder.0).unwrap().count();
        assert_eq!(files, 1, "{more} left a file");
    }
}
