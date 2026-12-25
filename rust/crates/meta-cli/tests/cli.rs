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
