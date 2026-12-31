//! The command as a user runs it.

use std::path::PathBuf;
use std::process::{Command, Output};

use meta_mta::{MtaRecord, VibrationRecord};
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

/// The value after a name at the start of a line.
fn line<'a>(printed: &'a str, name: &str) -> &'a str {
    let found = printed.lines().find_map(|line| line.strip_prefix(name));
    found
        .unwrap_or_else(|| panic!("no {name} in {printed}"))
        .trim()
}

const TOCOPHEROL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../metastudio/benchmarks/molecules/alpha-tocopherol.sdf"
);

#[test]
fn fragments_of_a_molecule() {
    let folder = Folder::new("fragments");
    std::fs::copy(TOCOPHEROL, folder.0.join("toco.sdf")).unwrap();
    let output = folder.run("fragment toco.sdf --goodness 3 --max-atoms 40 --out f.json");
    assert_eq!(text(&output.stderr), "");
    assert_eq!(output.status.code(), Some(0));
    let printed = text(&output.stdout);

    // What is printed agrees with the file.
    let json = std::fs::read_to_string(folder.0.join("f.json")).unwrap();
    let file: serde_json::Value = serde_json::from_str(&json).unwrap();
    let fragments = file["fragments"].as_array().unwrap();
    let sizes = fragments.iter().map(|f| f.as_array().unwrap().len());
    let (least, most) = (sizes.clone().min().unwrap(), sizes.max().unwrap());
    assert!(fragments.len() > 1 && most <= 40);
    let expected = format!("{}, of {least} to {most} atoms", fragments.len());
    assert_eq!(line(&printed, "Fragments "), expected);
    let terms = file["terms"].as_array().unwrap();
    assert_eq!(line(&printed, "Terms "), terms.len().to_string());
    let goodness = file["goodness_angstrom"].as_f64().unwrap();
    assert!(goodness >= 3.0);
    let shown = line(&printed, "R-goodness ");
    assert!(
        shown.starts_with(&format!("{goodness:.2} Å at atom ")),
        "{shown}"
    );
    let cost = file["relative_cost"].as_f64().unwrap();
    let shown = line(&printed, "Cost ");
    assert_eq!(shown, format!("about {cost:.2} of the whole molecule"));

    // One line for each term, with its sign.
    let table = printed.split("Term").last().unwrap();
    let signs: Vec<i64> = table
        .lines()
        .skip(1)
        .map(|row| row.split_whitespace().nth(1).unwrap().parse().unwrap())
        .collect();
    let expected: Vec<i64> = terms
        .iter()
        .map(|t| t["coefficient"].as_i64().unwrap())
        .collect();
    assert_eq!(signs, expected);
}

#[test]
fn fragments_of_an_xyz_file() {
    let folder = Folder::new("fragments-xyz");
    let output = folder.run("fragment water.xyz");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    assert_eq!(line(&printed, "Fragments "), "1, the whole molecule");
    assert_eq!(text(&output.stderr), "");

    let ethane = "8\n\nC 0 0 0\nC 0 0 1.53\nH 1.03 0 -0.36\nH -0.51 0.89 -0.36\n\
                  H -0.51 -0.89 -0.36\nH -1.03 0 1.89\nH 0.51 0.89 1.89\nH 0.51 -0.89 1.89\n";
    std::fs::write(folder.0.join("ethane.xyz"), ethane).unwrap();
    let output = folder.run("fragment ethane.xyz --goodness 2");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
}

#[test]
fn fragments_that_cost_more_are_reported() {
    let folder = Folder::new("fragments-cost");
    std::fs::copy(TOCOPHEROL, folder.0.join("toco.sdf")).unwrap();
    let output = folder.run("fragment toco.sdf --goodness 7");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let warning = text(&output.stderr);
    assert!(warning.starts_with("warning: "), "{warning}");
    assert!(warning.contains("whole molecule"), "{warning}");
}

#[test]
fn fragments_that_are_impossible() {
    let folder = Folder::new("fragments-errors");
    std::fs::copy(TOCOPHEROL, folder.0.join("toco.sdf")).unwrap();
    std::fs::write(folder.0.join("old.json"), "keep").unwrap();
    for (arguments, expected) in [
        ("toco.sdf --max-atoms 10", "allow at least"),
        ("toco.sdf --goodness 0", "R-goodness"),
        ("toco.sdf --goodness nan", "R-goodness"),
        ("toco.sdf --charge 2", "charges of the atoms"),
        ("toco.sdf --out old.json", "exists already"),
        ("none.sdf", "none.sdf"),
    ] {
        let output = folder.run(&format!("fragment {arguments}"));
        assert_eq!(output.status.code(), Some(1), "{arguments}");
        assert_eq!(text(&output.stdout), "", "{arguments}");
        let error = text(&output.stderr);
        assert!(
            error.starts_with("error: ") && error.contains(expected),
            "{error}"
        );
        assert_eq!(error.lines().count(), 1, "{error}");
    }
    let kept = std::fs::read_to_string(folder.0.join("old.json")).unwrap();
    assert_eq!(kept, "keep");
}

/// Straight hexane, 20 atoms.
fn hexane() -> String {
    let up = |k: usize| if k % 2 == 1 { 1.0 } else { -1.0 };
    let carbon = |k: usize| (1.2684 * k as f64, 0.4278 * up(k));
    let mut text = String::from("20\n\n");
    for k in 0..6 {
        let (x, z) = carbon(k);
        text += &format!("C {x} 0 {z}\n");
        for y in [0.89, -0.89] {
            text += &format!("H {x} {y} {}\n", z + 0.63 * up(k));
        }
    }
    for (k, side) in [(0, -1.0), (5, 1.0)] {
        let (x, z) = carbon(k);
        text += &format!("H {} 0 {}\n", x + 0.9037 * side, z - 0.6095 * up(k));
    }
    text
}

fn energy_of(printed: &str) -> f64 {
    let value = line(printed, "Energy ").strip_suffix(" hartree").unwrap();
    value.parse().unwrap()
}

#[test]
fn energy_and_gradient_from_fragments() {
    let folder = Folder::new("mta");
    std::fs::write(folder.0.join("hexane.xyz"), hexane()).unwrap();
    let options = "hexane.xyz --method hf --basis sto-3g";
    let run = |arguments: &str| {
        let output = folder.run(arguments);
        let error = text(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{arguments}: {error}");
        (text(&output.stdout), error)
    };
    let full = energy_of(&run(&format!("energy {options}")).0);
    let command = format!("gradient {options} --mta 3 --max-atoms 16 --json r.json");
    let (printed, error) = run(&command);
    assert_eq!(error, "");
    let energy = energy_of(&printed);
    assert!(
        (energy - full).abs() < 1e-3 && energy != full,
        "{energy} {full}"
    );

    let json = std::fs::read_to_string(folder.0.join("r.json")).unwrap();
    let record: MtaRecord = serde_json::from_str(&json).unwrap();
    assert!((record.energy - energy).abs() < 1e-8);
    assert!(record.model.contains("STO-3G"), "{}", record.model);
    assert_eq!(record.requested_most_atoms, Some(16));
    assert_eq!(record.gradient.as_ref().unwrap().len(), 20);
    assert_eq!(line(&printed, "Fragments "), "2, of 16 to 16 atoms");
    assert_eq!(line(&printed, "Terms "), record.terms.len().to_string());
    let goodness = record.goodness_angstrom.unwrap();
    assert_eq!(line(&printed, "R-goodness "), format!("{goodness:.2} Å"));
    for done in ["1/3 ", "2/3 ", "3/3 "] {
        line(&printed, done);
    }
    let [x, ..] = record.gradient.unwrap()[19];
    assert!(
        printed
            .trim_end()
            .lines()
            .last()
            .unwrap()
            .contains(&format!("{x:.8}"))
    );

    // The same fragments from a file.
    run("fragment hexane.xyz --goodness 3 --max-atoms 16 --out f.json");
    let (printed, _) = run(&format!(
        "energy {options} --mta --fragments f.json --workers 2"
    ));
    assert!((energy_of(&printed) - energy).abs() < 1.1e-8);
    assert!(!printed.contains("radient"), "{printed}");

    let (_, error) = run(&format!("energy {options} --mta 1.6"));
    assert!(
        error.starts_with("warning: ") && error.contains("R-goodness"),
        "{error}"
    );
}

#[test]
fn fragments_of_molecules_that_cannot_be_divided() {
    let folder = Folder::new("mta-water");
    let output = folder.run("energy water.xyz --method hf --basis 6-31G* --mta");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    assert!(printed.contains("-75.97474826 hartree"), "{printed}");
    assert_eq!(line(&printed, "Fragments "), "1, the whole molecule");

    let cation = "energy water.xyz --method hf --basis sto-3g --multiplicity 2 --charge 1 --mta";
    let output = folder.run(cation);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("charges of the atoms"));
}

#[test]
fn tailoring_that_is_refused() {
    let folder = Folder::new("mta-errors");
    // Shorter than a bond.
    std::fs::write(folder.0.join("hexane.xyz"), hexane()).unwrap();
    let output = folder.run("energy hexane.xyz --method hf --basis sto-3g --mta 1.5");
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("higher R-goodness"));
    std::fs::write(folder.0.join("bad.json"), "{}").unwrap();
    let basic = "water.xyz --method hf --basis sto-3g";
    for (arguments, code, expected) in [
        ("energy --max-atoms 10", 2, "--mta"),
        ("energy --fragments bad.json", 2, "--mta"),
        ("energy --workers 2", 2, "--mta"),
        ("energy --radical-atoms 1", 2, "--mta"),
        ("energy --published-gradient", 2, "--mta"),
        ("energy --mta --radical-atoms 0", 2, "radical-atoms"),
        (
            "energy --mta --fragments bad.json --max-atoms 9",
            2,
            "--max-atoms",
        ),
        (
            "energy --mta 3 --fragments bad.json",
            1,
            "leave out the distance",
        ),
        (
            "energy --mta --fragments bad.json",
            1,
            "fragments in the file",
        ),
        ("energy --mta --fragments none.json", 1, "none.json"),
        ("energy --mta -1", 1, "R-goodness"),
        ("energy --mta --workers 0", 1, "workers"),
        ("energy --mta --radical-atoms 1", 1, "multiplicity"),
        (
            "energy --mta --max-iter 1",
            1,
            "term 1, with atoms 1-3, failed",
        ),
        ("gradient --mta --density-fitting", 1, "density fitting"),
    ] {
        let (command, more) = arguments.split_once(' ').unwrap();
        let output = folder.run(&format!("{command} {basic} {more}"));
        let error = text(&output.stderr);
        assert_eq!(output.status.code(), Some(code), "{arguments}: {error}");
        assert!(error.contains(expected), "{arguments}: {error}");
        assert!(!text(&output.stdout).contains("Energy"), "{arguments}");
    }
}

#[test]
fn optimization_with_fragments() {
    let folder = Folder::new("mta-optimization");
    // Longer than at the minimum, so that the first fragments do not last.
    let lines = hexane();
    let mut lines = lines.lines();
    let mut longer = format!("{}\n\n", lines.next().unwrap());
    for atom in lines.skip(1) {
        let mut fields = atom.split_whitespace();
        longer += fields.next().unwrap();
        for x in fields {
            longer += &format!(" {:.6}", 1.05 * x.parse::<f64>().unwrap());
        }
        longer += "\n";
    }
    std::fs::write(folder.0.join("hexane.xyz"), longer).unwrap();
    let command = "optimize hexane.xyz --method hf --basis sto-3g --mta 2.65 --max-atoms 17";
    let output = folder.run(&format!("{command} --json r.json"));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let printed = text(&output.stdout);
    let steps: Vec<&str> = printed.lines().filter(|l| l.contains("e-")).collect();
    assert!(printed.contains("New fragments, now "), "{printed}");
    let json = std::fs::read_to_string(folder.0.join("r.json")).unwrap();
    let record: MtaRecord = serde_json::from_str(&json).unwrap();
    assert!((energy_of(&printed) - record.energy).abs() < 1e-8);
    assert!(record.goodness_angstrom.unwrap() >= 2.65);
    let comment = std::fs::read_to_string(folder.0.join("hexane-opt.xyz")).unwrap();
    assert!(
        comment.contains("MTA, method hf, basis sto-3g"),
        "{comment}"
    );

    // Stopped before the fragments change and continued, it takes the same way, and knows which
    // fragments it had.
    let change = printed.lines().position(|l| l.contains("New fragments"));
    let first = printed.lines().position(|l| l.contains("e-")).unwrap();
    let before = change.unwrap() - first;
    let files = "--out b.xyz --history b.jsonl";
    let short = folder.run(&format!("{command} {files} --max-steps {before}"));
    assert_eq!(short.status.code(), Some(1));
    let other = command.replace("2.65", "2.7");
    let refused = folder.run(&format!("{other} {files} --resume"));
    let message = text(&refused.stderr);
    assert!(
        message.contains("R-goodness 2.65 Å, not R-goodness 2.7 Å"),
        "{message}"
    );
    let rest = folder.run(&format!("{command} {files} --resume"));
    assert_eq!(rest.status.code(), Some(0), "{}", text(&rest.stderr));
    let continued = text(&rest.stdout);
    assert!(continued.contains("New fragments"), "{continued}");
    assert!((energy_of(&continued) - record.energy).abs() < 1e-7);
    assert_eq!(line(&continued, "Optimized "), line(&printed, "Optimized "));
    assert!(steps.len() > 3);

    let refused = folder.run(&format!(
        "{command} --out c.xyz --history c.jsonl --density-fitting"
    ));
    assert!(text(&refused.stderr).contains("density fitting"));
}

/// The numbers in the table of vibrations.
fn wavenumbers(printed: &str) -> Vec<f64> {
    let lines = printed.lines().skip_while(|l| !l.starts_with("Mode "));
    let numbers = lines.skip(1).take_while(|l| !l.is_empty());
    numbers
        .map(|l| l.split_whitespace().nth(1).unwrap().parse().unwrap())
        .collect()
}

#[test]
fn vibrations() {
    let folder = Folder::new("frequencies");
    let method = "--method hf --basis 6-31G*";
    let output = folder.run(&format!("optimize water.xyz {method}"));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let output = folder.run(&format!("frequencies water-opt.xyz {method} --json r.json"));
    assert_eq!(text(&output.stderr), "");
    assert_eq!(output.status.code(), Some(0));
    let printed = text(&output.stdout);
    line(&printed, "18/18 ");
    let found = wavenumbers(&printed);
    assert_eq!(found.len(), 3, "{printed}");
    // PySCF at its own minimum.
    for (a, b) in found.iter().zip([1826.55, 4070.46, 4188.70]) {
        assert!((a - b).abs() < 5.0, "{a} {b}");
    }
    let json = std::fs::read_to_string(folder.0.join("r.json")).unwrap();
    let record: VibrationRecord<RunRecord> = serde_json::from_str(&json).unwrap();
    assert!((record.calculation.energy - energy_of(&printed)).abs() < 1e-8);
    assert_eq!((record.modes.len(), record.modes[0].len()), (3, 3));
    let zero_point = format!("{:.8} hartree", record.zero_point_energy);
    assert!(line(&printed, "Zero point ").starts_with(&zero_point));

    // The first geometry is not a minimum.
    let output = folder.run("frequencies water.xyz --method hf --basis sto-3g");
    assert_eq!(output.status.code(), Some(0));
    let error = text(&output.stderr);
    assert_eq!(error.matches("not optimized").count(), 1, "{error}");
}

#[test]
fn vibrations_from_fragments() {
    let folder = Folder::new("mta-frequencies");
    let mut pair = String::from("6\n\n");
    for z in ["0", "6"] {
        for atom in WATER.lines().skip(2) {
            let fields: Vec<&str> = atom.split_whitespace().collect();
            pair += &format!("{} {} {} {z}\n", fields[0], fields[1], fields[2]);
        }
    }
    std::fs::write(folder.0.join("pair.xyz"), pair).unwrap();
    let method = "--method hf --basis sto-3g";
    let one = folder.run(&format!("frequencies water.xyz {method}"));
    let one = wavenumbers(&text(&one.stdout));
    let two = folder.run(&format!(
        "frequencies pair.xyz {method} --mta 2 --max-atoms 3 --workers 2 --json r.json"
    ));
    assert_eq!(two.status.code(), Some(0), "{}", text(&two.stderr));
    let printed = text(&two.stdout);
    assert_eq!(line(&printed, "Fragments "), "2, of 3 to 3 atoms");
    line(&printed, "36/36 ");
    let two = wavenumbers(&printed);
    assert_eq!(two.len(), 12);
    // Each water molecule vibrates on its own.
    for (k, w) in two[6..].iter().enumerate() {
        assert!((w - one[k / 2]).abs() < 1.0, "{two:?} {one:?}");
    }
    let json = std::fs::read_to_string(folder.0.join("r.json")).unwrap();
    let record: VibrationRecord<MtaRecord> = serde_json::from_str(&json).unwrap();
    assert_eq!(record.calculation.fragments.len(), 2);

    for more in ["--density-fitting", "--mta --density-fitting"] {
        let output = folder.run(&format!("frequencies water.xyz {method} {more}"));
        assert_eq!(output.status.code(), Some(1));
        assert!(text(&output.stderr).contains("density fitting"));
    }
}
