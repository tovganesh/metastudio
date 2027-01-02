//! The folder that holds the molecules, and what happens when something goes wrong with it.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use meta_app::{AppError, Entry, Workspace};
use meta_view::Camera;
use meta_view::glam::{Quat, vec3};
use tempfile::TempDir;

const WATER: &str = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
const HYDROGEN: &str = "2\n\nH 0 0 0\nH 0 0 0.74\n";

fn benchmark(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../metastudio/benchmarks/molecules")
        .join(name)
}

/// A folder for files to open, and an empty workspace beside it.
fn start() -> (TempDir, Workspace) {
    let folder = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(&folder.path().join("work")).unwrap();
    (folder, workspace)
}

fn file(folder: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = folder.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

fn list(folder: &TempDir) -> PathBuf {
    folder.path().join("work/workspace.json")
}

fn reopen(folder: &TempDir) -> (Workspace, Vec<String>) {
    Workspace::open(&folder.path().join("work")).unwrap()
}

fn folders(workspace: &Workspace) -> Vec<&str> {
    let folders = workspace.entries().iter().map(|e| e.folder.as_str());
    folders.collect()
}

#[test]
fn opens_again_as_it_was() {
    let (folder, mut workspace) = start();
    let taxol = workspace.add(&benchmark("taxol.sdf")).unwrap();
    let carotene = workspace.add(&benchmark("beta-carotene.sdf")).unwrap();
    let camera = Camera {
        turn: Quat::from_rotation_y(0.3),
        centre: vec3(0.1, -2.0, 3.5),
        half_height: 7.25,
    };
    workspace
        .change(carotene, |e| e.name = "β-Carotene".into())
        .unwrap();
    workspace
        .change(taxol, |e| {
            e.charge = Some(2);
            e.multiplicity = Some(3);
            e.camera = Some(camera);
        })
        .unwrap();
    let before: Vec<Entry> = workspace.entries().to_vec();
    drop(workspace);

    let (workspace, messages) = reopen(&folder);
    assert_eq!(workspace.entries(), before);
    assert_eq!(messages, Vec::<String>::new());
    assert!(!workspace.read_only());
    let (m, _) = workspace.molecule(taxol).unwrap();
    assert_eq!((m.atoms().len(), m.charge(), m.multiplicity()), (113, 2, 3));
    for (entry, original) in before.iter().zip(["taxol.sdf", "beta-carotene.sdf"]) {
        let copy = folder
            .path()
            .join("work")
            .join(&entry.folder)
            .join(&entry.file);
        assert_eq!(entry.file, "molecule.sdf");
        assert!(fs::read(copy).unwrap() == fs::read(benchmark(original)).unwrap());
    }
}

#[test]
fn same_name_twice() {
    let (folder, mut workspace) = start();
    let first = workspace.add(&file(&folder, "a/water.xyz", WATER)).unwrap();
    let second = workspace
        .add(&file(&folder, "b/water.xyz", HYDROGEN))
        .unwrap();
    assert_eq!(folders(&workspace), ["water", "water-2"]);
    assert_eq!(workspace.entries()[1].name, "water-2");
    assert_eq!(workspace.molecule(first).unwrap().0.atoms().len(), 3);
    assert_eq!(workspace.molecule(second).unwrap().0.atoms().len(), 2);
}

#[test]
fn names_of_all_kinds() {
    let (folder, mut workspace) = start();
    let long = format!("{}.xyz", "ß".repeat(100));
    for name in [
        "β-Carotin (1).xyz",
        "水.xyz",
        &long,
        ".hidden.xyz",
        "Files.XYZ",
    ] {
        workspace.add(&file(&folder, name, WATER)).unwrap();
    }
    let names: Vec<&str> = workspace
        .entries()
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names[0], "β-Carotin (1)");
    assert_eq!(names[1], "水");
    assert_eq!(folders(&workspace)[0], "β-carotin (1)");
    assert_eq!(folders(&workspace)[3], "hidden");
    // The workspace keeps this name for other things.
    assert_eq!(folders(&workspace)[4], "files-");
    for entry in workspace.entries() {
        assert_eq!(workspace.molecule(entry.id).unwrap().0.atoms().len(), 3);
    }
    // Any name can be typed, as the folder keeps its own.
    let id = workspace.entries()[0].id;
    let typed = format!("a:b/{}", "x".repeat(300));
    workspace.change(id, |e| e.name.clone_from(&typed)).unwrap();
    drop(workspace);
    let (workspace, messages) = reopen(&folder);
    assert!(messages.is_empty(), "{messages:?}");
    assert_eq!(workspace.entries()[0].name, typed);
    assert_eq!(folders(&workspace)[0], "β-carotin (1)");
}

/// Files with such names cannot be made everywhere, so the rule is tested by itself.
#[test]
fn folder_names_are_allowed_everywhere() {
    let long = "ß".repeat(300);
    for (name, expected) in [
        ("Taxol", "taxol"),
        ("a:b", "a-b"),
        ("x<>\"/\\|?*\ny", "x---------y"),
        ("con", "con-"),
        ("CON.old", "con-old-"),
        ("Lpt1", "lpt1-"),
        ("console", "console"),
        ("end. . ", "end"),
        ("..", "molecule"),
        ("", "molecule"),
        (".removed", "removed"),
    ] {
        assert_eq!(meta_app::folder_name(name), expected);
    }
    // Linux allows 255 bytes, and a number may follow.
    assert!(meta_app::folder_name(&long).len() <= 240);
}

#[test]
fn rebuilds_a_lost_list() {
    let (folder, mut workspace) = start();
    let id = workspace.add(&benchmark("taxol.sdf")).unwrap();
    workspace.add(&file(&folder, "水.xyz", WATER)).unwrap();
    workspace
        .change(id, |e| e.name = "Paclitaxel".into())
        .unwrap();
    drop(workspace);
    fs::remove_file(list(&folder)).unwrap();

    let (workspace, messages) = reopen(&folder);
    assert_eq!(folders(&workspace), ["taxol", "水"]);
    assert_eq!(workspace.entries()[0].name, "taxol");
    let said = messages.join("\n").to_lowercase();
    for word in ["names", "charges", "measurements"] {
        assert!(said.contains(word), "{said}");
    }
    drop(workspace);
    // Once is enough.
    assert!(reopen(&folder).1.is_empty());
}

#[test]
fn rebuilds_a_damaged_list() {
    for damage in [
        "{\"format\": 1, \"molecules\": [",
        "",
        "{}",
        // A list that points out of the workspace.
        "{\"format\":1,\"next\":2,\"molecules\":[{\"id\":1,\"name\":\"a\",\"folder\":\"../..\",\"file\":\"molecule.sdf\"}]}",
    ] {
        let (folder, mut workspace) = start();
        workspace.add(&benchmark("taxol.sdf")).unwrap();
        drop(workspace);
        fs::write(list(&folder), damage).unwrap();

        let (workspace, messages) = reopen(&folder);
        assert_eq!(folders(&workspace), ["taxol"]);
        assert!(messages.join("\n").contains("workspace.json.damaged"));
        let kept = folder.path().join("work/workspace.json.damaged");
        assert_eq!(fs::read_to_string(kept).unwrap(), damage);
    }
}

/// The window was ended after copying a molecule and before writing the list.
#[test]
fn a_molecule_missing_from_the_list_comes_back() {
    let (folder, mut workspace) = start();
    workspace.add(&benchmark("taxol.sdf")).unwrap();
    let before = fs::read(list(&folder)).unwrap();
    workspace.add(&file(&folder, "water.xyz", WATER)).unwrap();
    drop(workspace);
    fs::write(list(&folder), before).unwrap();
    // A half-written copy beside it is not a molecule.
    fs::create_dir(folder.path().join("work/half")).unwrap();
    fs::write(folder.path().join("work/half/molecule.xyz.new"), "3\n").unwrap();

    let (workspace, messages) = reopen(&folder);
    assert_eq!(folders(&workspace), ["taxol", "water"]);
    assert_ne!(workspace.entries()[0].id, workspace.entries()[1].id);
    assert!(messages.join("\n").contains("water"), "{messages:?}");
}

#[test]
fn newer_format_is_refused() {
    let (folder, workspace) = start();
    drop(workspace);
    let newer = "{\"format\": 2, \"rooms\": []}";
    fs::write(list(&folder), newer).unwrap();
    let error = Workspace::open(&folder.path().join("work")).unwrap_err();
    assert!(matches!(error, AppError::TooNew { found: 2, .. }));
    assert_eq!(fs::read_to_string(list(&folder)).unwrap(), newer);
}

#[test]
fn only_a_workspace_is_opened_and_only_an_empty_folder_becomes_one() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("holiday");
    assert!(matches!(
        Workspace::open(&path),
        Err(AppError::NotAWorkspace(_))
    ));
    fs::create_dir(&path).unwrap();
    fs::write(path.join("beach.jpg"), "").unwrap();
    assert!(matches!(
        Workspace::open(&path),
        Err(AppError::NotAWorkspace(_))
    ));
    assert!(matches!(
        Workspace::create(&path),
        Err(AppError::NotEmpty(_))
    ));
    // Neither left anything behind.
    assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
}

/// Runs only as the other process of the next test.
#[test]
#[ignore = "started by second_window_only_reads"]
fn holds_the_workspace() {
    let Some(path) = std::env::var_os("METASTUDIO_TEST_WORKSPACE") else {
        return;
    };
    let (workspace, _) = Workspace::open(Path::new(&path)).unwrap();
    println!("\nopen {}", workspace.read_only());
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

#[test]
fn second_window_only_reads() {
    let (folder, mut workspace) = start();
    workspace.add(&benchmark("taxol.sdf")).unwrap();
    drop(workspace);
    let mut first = Command::new(std::env::current_exe().unwrap())
        .args(["holds_the_workspace", "--exact", "--ignored", "--nocapture"])
        .env("METASTUDIO_TEST_WORKSPACE", folder.path().join("work"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(first.stdout.take().unwrap()).lines();
    assert!(lines.any(|line| line.unwrap() == "open false"));

    let (mut second, messages) = reopen(&folder);
    assert!(second.read_only());
    assert!(messages.join("\n").contains("reading"), "{messages:?}");
    let id = second.entries()[0].id;
    assert_eq!(second.molecule(id).unwrap().0.atoms().len(), 113);
    let water = file(&folder, "water.xyz", WATER);
    assert_eq!(second.add(&water), Err(AppError::ReadOnly));
    assert_eq!(second.change(id, |_| ()), Err(AppError::ReadOnly));
    assert_eq!(second.remove(id), Err(AppError::ReadOnly));
    drop(second);

    first.kill().unwrap();
    first.wait().unwrap();
    let (mut after, _) = reopen(&folder);
    assert!(!after.read_only());
    after.add(&water).unwrap();
}

#[test]
fn failed_write_keeps_the_old_file() {
    let (folder, mut workspace) = start();
    let id = workspace.add(&benchmark("taxol.sdf")).unwrap();
    let before = fs::read(list(&folder)).unwrap();
    let obstacle = folder.path().join("work/workspace.json.new");
    fs::create_dir(&obstacle).unwrap();

    let error = workspace.change(id, |e| e.name = "first".into());
    assert!(matches!(error, Err(AppError::Disk { .. })), "{error:?}");
    assert!(fs::read(list(&folder)).unwrap() == before);
    // A molecule that could not be listed leaves no copy.
    assert!(workspace.add(&file(&folder, "water.xyz", WATER)).is_err());
    assert_eq!(workspace.entries().len(), 1);
    assert!(!folder.path().join("work/water").exists());
    // One that could not be taken off the list stays.
    assert!(workspace.remove(id).is_err());
    assert!(workspace.molecule(id).is_ok());

    fs::remove_dir(&obstacle).unwrap();
    workspace.change(id, |e| e.charge = Some(2)).unwrap();
    drop(workspace);
    let entry = &reopen(&folder).0.entries()[0].clone();
    assert_eq!((entry.name.as_str(), entry.charge), ("first", Some(2)));
}

#[test]
fn folder_gone() {
    let (folder, mut workspace) = start();
    let id = workspace.add(&benchmark("taxol.sdf")).unwrap();
    let (old, new) = (folder.path().join("work"), folder.path().join("moved"));
    match fs::rename(&old, &new) {
        // Windows does not let a folder be moved while the window has its lock open.
        Err(_) if cfg!(windows) => return,
        result => result.unwrap(),
    }
    let error = workspace.change(id, |e| e.name = "x".into()).unwrap_err();
    assert!(error.to_string().contains("work"), "{error}");
    assert!(!old.exists());
}

#[test]
fn remove_moves_to_trash_folder() {
    let (folder, mut workspace) = start();
    let taxol = workspace.add(&benchmark("taxol.sdf")).unwrap();
    let water = workspace.add(&file(&folder, "water.xyz", WATER)).unwrap();
    workspace.remove(taxol).unwrap();
    assert_eq!(folders(&workspace), ["water"]);
    assert_eq!(
        workspace.molecule(taxol).unwrap_err(),
        AppError::NoSuchMolecule
    );
    assert_eq!(workspace.remove(taxol), Err(AppError::NoSuchMolecule));
    let removed = folder.path().join("work/.removed");
    let kept: Vec<_> = fs::read_dir(&removed).unwrap().collect();
    assert_eq!(kept.len(), 1);
    assert!(
        kept[0]
            .as_ref()
            .unwrap()
            .path()
            .join("molecule.sdf")
            .exists()
    );
    // Its number is not given to another molecule, also after reopening.
    drop(workspace);
    let (mut workspace, _) = reopen(&folder);
    assert!(!removed.exists());
    let again = workspace.add(&benchmark("taxol.sdf")).unwrap();
    assert!(again != taxol && again != water);
}

#[test]
fn what_cannot_be_read_is_not_added() {
    let (folder, mut workspace) = start();
    for (name, text, expected) in [
        ("bad.xyz", "2\n\nH 0 0 0\nH 0 zero 0\n", "bad.xyz: line 4"),
        ("notes.txt", "", "format"),
        ("missing.sdf", "", "missing.sdf"),
    ] {
        let path = file(&folder, name, text);
        if name.starts_with("missing") {
            fs::remove_file(&path).unwrap();
        }
        let error = workspace.add(&path).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
    assert!(workspace.entries().is_empty());
    assert!(!folder.path().join("work/bad").exists());
}
