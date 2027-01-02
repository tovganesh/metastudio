//! What is selected, picked and hidden, and the commands that change it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use meta_app::{AppError, Command, Loaded, MoleculeId, Picking, Session, Workspace};
use meta_mol::{BOHR_IN_ANGSTROM, MolError};
use meta_view::Camera;
use meta_view::glam::{Vec3, vec2};
use tempfile::TempDir;

const WATER: &str = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
const DIOXIDE: &str = "3\n\nN 0 0 0\nO 1.1 0.47 0\nO -1.1 0.47 0\n";
const GUANIDINIUM: &str = "10

C 0 0 0
N 1.33 0 0
N -0.665 1.1518 0
N -0.665 -1.1518 0
H 1.835 0.8747 0
H 1.835 -0.8747 0
H -1.675 1.1518 0
H -0.160 2.0265 0
H -0.160 -2.0265 0
H -1.675 -1.1518 0
";

fn taxol() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../metastudio/benchmarks/molecules/taxol.sdf")
}

fn start() -> (TempDir, Session) {
    let folder = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(&folder.path().join("work")).unwrap();
    (folder, Session::new(workspace))
}

fn file(folder: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = folder.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

/// Waits until everything has been read.
fn finish(session: &mut Session) {
    let start = Instant::now();
    session.update();
    while session.is_busy().is_some() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(2));
        session.update();
    }
}

fn open(session: &mut Session, path: PathBuf) -> MoleculeId {
    session.run(Command::Open(path)).unwrap();
    finish(session);
    assert_eq!(session.take_errors(), []);
    session.current().unwrap().id
}

fn pick(session: &mut Session, picking: Picking) -> Vec<usize> {
    session.run(Command::Pick(picking)).unwrap();
    session.current().unwrap().picked.clone()
}

fn notes(session: &Session) -> String {
    session.current().unwrap().notes.join("\n")
}

#[test]
fn opening_selects_and_fits() {
    let (_folder, mut session) = start();
    assert!(session.current().is_none() && session.scene().is_none());
    session.run(Command::Open(taxol())).unwrap();
    assert!(session.is_busy().unwrap().contains("taxol"));
    finish(&mut session);
    let size = vec2(800.0, 600.0);
    let scene = session.scene().unwrap();
    let loaded = session.current().unwrap();
    assert_eq!((scene.balls.len(), loaded.visible.len()), (113, 113));
    assert!(loaded.notes.is_empty() && loaded.picked.is_empty());
    let seen = loaded.camera.atoms_in(scene, vec2(0.0, 0.0), size, size);
    assert_eq!(seen.len(), 113);
}

#[test]
fn state_is_kept_per_molecule() {
    let (folder, mut session) = start();
    let first = open(&mut session, taxol());
    pick(&mut session, Picking::Only(vec![7, 3]));
    session.run(Command::Hide(vec![0, 1])).unwrap();
    let camera = Camera {
        half_height: 3.5,
        ..session.current().unwrap().camera
    };
    session.run(Command::SetCamera(camera)).unwrap();

    open(&mut session, file(&folder, "water.xyz", WATER));
    assert_eq!(session.scene().unwrap().balls.len(), 3);
    assert!(session.current().unwrap().picked.is_empty());

    session.run(Command::Select(first)).unwrap();
    finish(&mut session);
    let back = session.current().unwrap();
    // In the order of picking, as angles need it.
    assert_eq!(back.picked, [7, 3]);
    assert_eq!((back.visible[1], back.visible[2]), (false, true));
    assert_eq!(back.camera, camera);
    assert_eq!(session.scene().unwrap().balls.len(), 111);
    drop(session);

    // The view is also there the next time.
    let (workspace, _) = Workspace::open(&folder.path().join("work")).unwrap();
    let mut session = Session::new(workspace);
    finish(&mut session);
    assert_eq!(session.current().unwrap().id, first);
    assert_eq!(session.current().unwrap().camera, camera);
}

/// 443 copies of taxol, 25 Å apart.
fn large(folder: &TempDir) -> PathBuf {
    let taxol = meta_mol::read_file(&taxol(), None, 1).unwrap();
    let mut text = String::from("50059\n\n");
    for copy in 0..443 {
        let shift = [copy % 8, copy / 8 % 8, copy / 64].map(|cell| f64::from(cell) * 25.0);
        for atom in taxol.atoms() {
            let [x, y, z] = [0, 1, 2].map(|k| atom.position[k] * BOHR_IN_ANGSTROM + shift[k]);
            text += &format!("{} {x:.4} {y:.4} {z:.4}\n", atom.element.symbol());
        }
    }
    file(folder, "large.xyz", &text)
}

#[test]
fn late_answer_is_dropped() {
    let (folder, mut session) = start();
    let water = open(&mut session, file(&folder, "water.xyz", WATER));
    let large = open(&mut session, large(&folder));
    assert_eq!(session.scene().unwrap().balls.len(), 50_059);
    drop(session);

    let (workspace, _) = Workspace::open(&folder.path().join("work")).unwrap();
    let mut session = Session::new(workspace);
    session.run(Command::Select(large)).unwrap();
    session.run(Command::Select(water)).unwrap();
    finish(&mut session);
    assert_eq!(session.current().unwrap().id, water);
    assert_eq!(session.scene().unwrap().balls.len(), 3);
}

#[test]
fn several_files_keep_their_order() {
    let (folder, mut session) = start();
    for path in [
        taxol(),
        file(&folder, "b.xyz", WATER),
        file(&folder, "bad.xyz", "oops"),
        file(&folder, "a.xyz", WATER),
    ] {
        session.run(Command::Open(path)).unwrap();
    }
    finish(&mut session);
    let names: Vec<&str> = session
        .workspace()
        .entries()
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, ["taxol", "b", "a"]);
    assert_eq!(
        session.current().unwrap().id,
        session.workspace().entries()[2].id
    );
    // The one that cannot be read is told once, by its own name.
    let errors = session.take_errors();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().starts_with("bad.xyz: line 1"));
    assert!(session.take_errors().is_empty());
}

#[test]
fn radical_opens() {
    let (folder, mut session) = start();
    open(&mut session, file(&folder, "no2.xyz", DIOXIDE));
    assert_eq!(session.current().unwrap().molecule.multiplicity(), 2);
    assert!(notes(&session).contains("multiplicity 2"));
}

#[test]
fn ion_opens_with_a_note() {
    let (folder, mut session) = start();
    let id = open(&mut session, file(&folder, "ion.xyz", GUANIDINIUM));
    assert_eq!(session.current().unwrap().molecule.bonds().len(), 9);
    assert!(notes(&session).contains("charge"));

    pick(&mut session, Picking::Only(vec![2]));
    let (charge, multiplicity) = (1, 1);
    session
        .run(Command::SetCharge {
            id,
            charge,
            multiplicity,
        })
        .unwrap();
    let ion = &session.current().unwrap().molecule;
    assert_eq!((ion.charge(), ion.multiplicity()), (1, 1));
    assert_eq!(ion.bonds().len(), 9);
    assert!(notes(&session).contains("Which atoms are charged"));
    assert!(notes(&session).contains("SDF"));
    // What was picked stays.
    assert_eq!(session.current().unwrap().picked, [2]);
    assert_eq!(session.workspace().entries()[0].charge, Some(1));
}

#[test]
fn impossible_charge_changes_nothing() {
    let (folder, mut session) = start();
    let id = open(&mut session, file(&folder, "water.xyz", WATER));
    let error = session.run(Command::SetCharge {
        id,
        charge: 0,
        multiplicity: 2,
    });
    let Err(AppError::Molecule { error, .. }) = error else {
        panic!("{error:?}");
    };
    assert!(matches!(
        error,
        MolError::BadMultiplicity { electrons: 10, .. }
    ));
    assert_eq!(session.current().unwrap().molecule.multiplicity(), 1);
    assert_eq!(session.workspace().entries()[0].multiplicity, None);
}

#[test]
fn picking() {
    let (folder, mut session) = start();
    open(&mut session, file(&folder, "water.xyz", WATER));
    assert_eq!(pick(&mut session, Picking::Only(vec![2, 0, 2])), [2, 0]);
    assert_eq!(pick(&mut session, Picking::Toggle(1)), [2, 0, 1]);
    assert_eq!(pick(&mut session, Picking::Toggle(0)), [2, 1]);
    assert_eq!(pick(&mut session, Picking::Invert), [0]);
    assert_eq!(pick(&mut session, Picking::Add(vec![0, 1])), [0, 1]);
    let outlined = |s: &Session| {
        let balls = &s.scene().unwrap().balls;
        balls.iter().filter(|b| b.outlined).count()
    };
    assert_eq!(outlined(&session), 2);
    assert!(pick(&mut session, Picking::Clear).is_empty());
    assert_eq!(outlined(&session), 0);
}

#[test]
fn hidden_atoms_cannot_be_picked() {
    let (folder, mut session) = start();
    open(&mut session, file(&folder, "water.xyz", WATER));
    pick(&mut session, Picking::Only(vec![0, 1]));
    session.run(Command::Hide(vec![1])).unwrap();
    assert_eq!(session.current().unwrap().picked, [0]);
    assert_eq!(pick(&mut session, Picking::Toggle(1)), [0]);
    assert_eq!(pick(&mut session, Picking::Add(vec![1, 2])), [0, 2]);
    assert!(pick(&mut session, Picking::Only(vec![1])).is_empty());
    assert_eq!(pick(&mut session, Picking::Invert), [0, 2]);

    session.run(Command::Show(vec![1])).unwrap();
    assert_eq!(pick(&mut session, Picking::Toggle(1)), [0, 2, 1]);
    session.run(Command::Hide(vec![0, 1, 2])).unwrap();
    assert!(session.scene().unwrap().balls.is_empty());
    session.run(Command::ShowAll).unwrap();
    assert_eq!(session.scene().unwrap().balls.len(), 3);
}

#[test]
fn picked_atoms_are_brought_closer() {
    let (_folder, mut session) = start();
    open(&mut session, taxol());
    assert_eq!(
        session.run(Command::ShowPicked),
        Err(AppError::NothingPicked)
    );
    pick(&mut session, Picking::Only(vec![10]));
    let before = session.current().unwrap().camera;
    session.run(Command::ShowPicked).unwrap();
    let after = session.current().unwrap().camera;
    assert!(after.half_height < before.half_height / 2.0);
    assert_eq!(after.turn, before.turn);
    let centre = session.scene().unwrap().balls[10].centre;
    assert!(after.centre.distance(centre) < 1e-4);
}

#[test]
fn commands_without_a_molecule_are_errors() {
    let (_folder, mut session) = start();
    let camera = Camera::fitting(&Default::default(), 1.0);
    for command in [
        Command::Pick(Picking::Clear),
        Command::Show(vec![]),
        Command::Hide(vec![]),
        Command::ShowAll,
        Command::SetCamera(camera),
        Command::ShowPicked,
    ] {
        assert_eq!(session.run(command), Err(AppError::NothingOpen));
    }
    let id = open(&mut session, taxol());
    session.run(Command::Remove(id)).unwrap();
    assert!(session.current().is_none() && session.scene().is_none());
    for command in [
        Command::Select(id),
        Command::Remove(id),
        Command::Rename(id, "x".into()),
        Command::SetCharge {
            id,
            charge: 0,
            multiplicity: 1,
        },
    ] {
        assert_eq!(session.run(command), Err(AppError::NoSuchMolecule));
    }
}

#[test]
fn what_makes_no_sense_is_an_error_and_changes_nothing() {
    let (folder, mut session) = start();
    let id = open(&mut session, file(&folder, "water.xyz", WATER));
    for command in [
        Command::Pick(Picking::Toggle(3)),
        Command::Pick(Picking::Only(vec![0, 3])),
        Command::Pick(Picking::Add(vec![3])),
        Command::Hide(vec![1, 3]),
        Command::Show(vec![3]),
    ] {
        let error = session.run(command).unwrap_err();
        assert!(error.to_string().contains("atom 4"), "{error}");
    }
    let before: &Loaded = session.current().unwrap();
    assert!(before.picked.is_empty() && before.visible == [true; 3]);

    assert_eq!(
        session.run(Command::Rename(id, "  ".into())),
        Err(AppError::EmptyName)
    );
    session.run(Command::Rename(id, " Water ".into())).unwrap();
    assert_eq!(session.workspace().entries()[0].name, "Water");

    let nowhere = Camera {
        centre: Vec3::NAN,
        ..session.current().unwrap().camera
    };
    assert_eq!(
        session.run(Command::SetCamera(nowhere)),
        Err(AppError::BadView)
    );
}

#[test]
fn removing_selects_the_next() {
    let (folder, mut session) = start();
    let first = open(&mut session, file(&folder, "a.xyz", WATER));
    let second = open(&mut session, file(&folder, "b.xyz", WATER));
    let third = open(&mut session, file(&folder, "c.xyz", WATER));
    session.run(Command::Select(second)).unwrap();
    session.run(Command::Remove(second)).unwrap();
    assert_eq!(session.selected(), Some(third));
    session.run(Command::Remove(first)).unwrap();
    assert_eq!(session.selected(), Some(third));
}

/// The scene is an `Arc`, so that the window sees from its address whether it must be drawn anew.
#[test]
fn turning_does_not_make_the_scene_anew() {
    let (_folder, mut session) = start();
    open(&mut session, taxol());
    let before = Arc::clone(session.scene().unwrap());
    let camera = session.current().unwrap().camera;
    let size = vec2(800.0, 600.0);
    session
        .run(Command::SetCamera(camera.dragged(vec2(9.0, 4.0), size)))
        .unwrap();
    assert!(Arc::ptr_eq(&before, session.scene().unwrap()));
    pick(&mut session, Picking::Only(vec![1]));
    assert!(!Arc::ptr_eq(&before, session.scene().unwrap()));
}

/// Turning a molecule must not write to the disk for every frame.
#[test]
fn the_view_is_saved_once_it_rests() {
    let (folder, mut session) = start();
    open(&mut session, taxol());
    let list = folder.path().join("work/workspace.json");
    let before = fs::read(&list).unwrap();
    let camera = session.current().unwrap().camera;
    let size = vec2(800.0, 600.0);
    let turned = camera.dragged(vec2(9.0, 4.0), size);
    session.run(Command::SetCamera(turned)).unwrap();
    session.update();
    assert!(session.is_unsaved());
    assert!(fs::read(&list).unwrap() == before);
    std::thread::sleep(Session::REST);
    session.update();
    assert!(!session.is_unsaved());
    assert!(fs::read(&list).unwrap() != before);
}

#[test]
fn a_bad_file_does_not_stop_what_is_being_read() {
    let (folder, mut session) = start();
    let large = open(&mut session, large(&folder));
    drop(session);
    let (workspace, _) = Workspace::open(&folder.path().join("work")).unwrap();
    let mut session = Session::new(workspace);
    session
        .run(Command::Open(file(&folder, "bad.xyz", "oops")))
        .unwrap();
    finish(&mut session);
    assert_eq!(session.take_errors().len(), 1);
    assert_eq!(session.current().unwrap().id, large);
}

#[test]
fn the_list_knows_the_formulas() {
    let (folder, mut session) = start();
    open(&mut session, taxol());
    let formula = |s: &Session| s.workspace().entries()[0].formula.clone();
    assert_eq!(formula(&session), "C47H51NO14");
    drop(session);
    // Also for a molecule whose entry was lost.
    fs::remove_file(folder.path().join("work/workspace.json")).unwrap();
    let (workspace, _) = Workspace::open(&folder.path().join("work")).unwrap();
    let mut session = Session::new(workspace);
    finish(&mut session);
    assert_eq!(formula(&session), "C47H51NO14");
}
