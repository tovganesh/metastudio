//! The window, used as a person would: by mouse and by keyboard, finding things by their names.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use eframe::egui::{
    Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchPhase, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use meta_app::window::{Choice, Settings, Window, start_error};
use meta_app::{Command, Loaded, Picking, Session, Workspace};
use meta_view::glam::Vec2;
use tempfile::TempDir;

const WATER: &str = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
const SHIFT: Modifiers = Modifiers::SHIFT;

#[derive(Debug)]
struct Dropped(PathBuf);

impl eframe::egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|e| e.to_string())
    }
}

struct Test {
    folder: TempDir,
    window: Harness<'static, Window>,
    /// What the next question for a file answers.
    answer: Rc<RefCell<Vec<PathBuf>>>,
}

fn benchmark(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../metastudio/benchmarks/molecules")
        .join(name)
}

/// A window without a workspace.
fn empty_window() -> Test {
    let folder = tempfile::tempdir().unwrap();
    let answer = Rc::new(RefCell::new(Vec::new()));
    let answers = Rc::clone(&answer);
    let choose = move |_: Choice| {
        let (sender, receiver) = channel();
        sender.send(answers.take()).unwrap();
        receiver
    };
    let settings = Settings::read(&folder.path().join("settings.json"));
    let window = Window::new(settings, None, Box::new(choose));
    let window = Harness::builder()
        .with_size([1200.0, 800.0])
        .with_accessibility_check(true)
        .build_ui_state(|ui, window: &mut Window| window.show(ui), window);
    Test {
        folder,
        window,
        answer,
    }
}

/// A window with a workspace that holds these files.
fn window_with(files: &[PathBuf]) -> Test {
    let mut test = empty_window();
    let path = test.folder.path().join("work");
    drop(Workspace::create(&path).unwrap());
    let window = test.window.state_mut();
    window.open_workspace(&path);
    window.open_files(files.to_vec());
    test.settle();
    test
}

impl Test {
    /// Draws until nothing is being read any more.
    fn settle(&mut self) {
        let start = Instant::now();
        loop {
            self.window.run_steps(3);
            let busy = self.window.state().session().and_then(Session::is_busy);
            if busy.is_none() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(2));
        }
        self.window.run_steps(3);
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.folder.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn loaded(&self) -> &Loaded {
        self.window.state().session().unwrap().current().unwrap()
    }

    fn names(&self) -> Vec<String> {
        let entries = self.window.state().session().unwrap().workspace().entries();
        entries.iter().map(|e| e.name.clone()).collect()
    }

    fn click(&mut self, name: &str) {
        self.window.get_by_label(name).click();
        self.window.run_steps(3);
    }

    fn shows(&self, text: &str) -> bool {
        self.window.query_all_by_label_contains(text).count() > 0
    }

    fn press(&mut self, key: Key) {
        self.window.key_press(key);
        self.window.run_steps(2);
    }

    /// Goes forward with Tab until this has the focus.
    fn tab_to(&mut self, name: &str) {
        for _ in 0..60 {
            self.press(Key::Tab);
            if self.window.get_by_label(name).is_focused() {
                return;
            }
        }
        panic!("Tab never reaches {name}");
    }

    fn view(&self) -> eframe::egui::Rect {
        self.window.get_by_label_contains("3D view").rect()
    }

    /// Where an atom is in the window.
    fn place(&self, atom: usize) -> Pos2 {
        let view = self.view();
        let session = self.window.state().session().unwrap();
        let ball = session.scene().unwrap().balls[atom];
        let size = Vec2::new(view.width(), view.height());
        let p = self.loaded().camera.project(ball.centre, size);
        view.min + vec2(p.x, p.y)
    }

    fn drag(&mut self, from: Pos2, to: Pos2, button: PointerButton, modifiers: Modifiers) {
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        self.window
            .event_modifiers(Event::PointerMoved(from), modifiers);
        self.window.step();
        self.window.event_modifiers(press(from, true), modifiers);
        self.window.step();
        for k in 1..=5 {
            let at = from.lerp(to, k as f32 / 5.0);
            self.window
                .event_modifiers(Event::PointerMoved(at), modifiers);
            self.window.step();
        }
        self.window.event_modifiers(press(to, false), modifiers);
        self.window.run_steps(3);
    }

    fn click_at(&mut self, at: Pos2, modifiers: Modifiers) {
        self.window
            .event_modifiers(Event::PointerMoved(at), modifiers);
        self.window.step();
        for pressed in [true, false] {
            let button = Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.window.event_modifiers(button, modifiers);
            self.window.step();
        }
        self.window.run_steps(3);
    }

    /// An atom that is not behind another.
    fn front_atom(&self, skip: usize) -> usize {
        let view = self.view();
        let size = Vec2::new(view.width(), view.height());
        let session = self.window.state().session().unwrap();
        let scene = session.scene().unwrap();
        let camera = self.loaded().camera;
        let in_front = |&atom: &usize| {
            let at = camera.project(scene.balls[atom].centre, size).truncate();
            camera.atom_at(scene, at, size) == Some(atom)
        };
        (0..scene.balls.len()).filter(in_front).nth(skip).unwrap()
    }
}

fn atom_name(loaded: &Loaded, atom: usize) -> String {
    let symbol = loaded.molecule.atoms()[atom].element.symbol();
    format!("{symbol}{}", atom + 1)
}

#[test]
fn a_new_workspace_is_made_and_opened_again() {
    let mut test = empty_window();
    assert!(test.shows("New workspace"));
    let path = test.folder.path().join("carotenoids");
    fs::create_dir(&path).unwrap();
    test.answer.borrow_mut().push(path.clone());
    test.click("New workspace…");
    assert!(test.shows("carotenoids"));
    test.answer
        .borrow_mut()
        .push(benchmark("beta-carotene.sdf"));
    test.click("Open molecule…");
    test.settle();
    assert_eq!(test.names(), ["beta-carotene"]);

    test.click("Close workspace");
    assert!(test.window.state().session().is_none());
    // It is offered from now on, also by another window.
    let settings = Settings::read(&test.folder.path().join("settings.json"));
    assert_eq!(settings.recent(), [path]);
    test.window.get_by_label_contains("carotenoids").click();
    test.settle();
    assert_eq!(test.names(), ["beta-carotene"]);
    assert_eq!(test.loaded().molecule.atoms().len(), 96);
}

#[test]
fn opens_a_file_and_lists_it() {
    let test = window_with(&[benchmark("taxol.sdf"), benchmark("beta-carotene.sdf")]);
    assert_eq!(test.names(), ["taxol", "beta-carotene"]);
    for (name, formula) in [("taxol", "C47H51NO14"), ("beta-carotene", "C40H56")] {
        let row = test.window.get_by_label(name);
        assert_eq!(row.accesskit_node().description().as_deref(), Some(formula));
    }
    assert!(test.shows("C40H56, 96 atoms"));
    // The last one opened is selected.
    assert_eq!(test.loaded().molecule.formula(), "C40H56");
}

#[test]
fn dropped_files_are_opened() {
    let mut test = window_with(&[]);
    let path = test.file("water.xyz", WATER);
    let dropped = &mut test.window.input_mut().dropped_files;
    dropped.push(Arc::new(Dropped(path)));
    test.settle();
    assert_eq!(test.names(), ["water"]);
}

#[test]
fn click_picks_an_atom() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let atom = test.front_atom(0);
    test.click_at(test.place(atom), Modifiers::NONE);
    assert_eq!(test.loaded().picked, [atom]);
    let name = atom_name(test.loaded(), atom);
    assert!(test.window.query_by_label(&name).is_some(), "{name}");

    let other = test.front_atom(7);
    test.click_at(test.place(other), Modifiers::NONE);
    assert_eq!(test.loaded().picked, [other]);
    // Beside the molecule.
    test.click_at(test.view().min + vec2(8.0, 8.0), Modifiers::NONE);
    assert!(test.loaded().picked.is_empty());
}

#[test]
fn shift_click_adds() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let [a, b] = [0, 7].map(|k| test.front_atom(k));
    test.click_at(test.place(a), Modifiers::NONE);
    test.click_at(test.place(b), SHIFT);
    assert_eq!(test.loaded().picked, [a, b]);
    test.click_at(test.view().min + vec2(8.0, 8.0), SHIFT);
    assert_eq!(test.loaded().picked, [a, b]);
    test.click_at(test.place(a), SHIFT);
    assert_eq!(test.loaded().picked, [b]);
}

#[test]
fn shift_drag_picks_a_box() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let camera = test.loaded().camera;
    let view = test.view();
    let (from, to) = (
        view.center() + vec2(60.0, 40.0),
        view.center() - vec2(90.0, 70.0),
    );
    test.drag(from, to, PointerButton::Primary, SHIFT);
    let size = Vec2::new(view.width(), view.height());
    let [a, b] = [from, to].map(|p| Vec2::new(p.x - view.min.x, p.y - view.min.y));
    let scene = test.window.state().session().unwrap().scene().unwrap();
    let expected = camera.atoms_in(scene, a, b, size);
    assert!(expected.len() > 5 && expected.len() < 113);
    assert_eq!(test.loaded().picked, expected);
    assert_eq!(test.loaded().camera, camera);
}

#[test]
fn drag_turns_and_right_drag_moves() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let before = test.loaded().camera;
    let middle = test.view().center();
    let to = middle + vec2(80.0, 50.0);
    test.drag(middle, to, PointerButton::Primary, Modifiers::NONE);
    let turned = test.loaded().camera;
    assert_ne!(turned.turn, before.turn);
    assert_eq!(turned.centre, before.centre);

    let atom = test.front_atom(3);
    let start = test.place(atom);
    test.drag(middle, to, PointerButton::Secondary, Modifiers::NONE);
    assert_eq!(test.loaded().camera.turn, turned.turn);
    // The atom goes with the mouse.
    let moved = test.place(atom) - start;
    assert!((moved - vec2(80.0, 50.0)).length() < 0.5, "{moved}");
    assert!(test.loaded().picked.is_empty());
}

#[test]
fn wheel_zooms() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let atom = test.front_atom(3);
    let at = test.place(atom);
    let before = test.loaded().camera.half_height;
    test.window.event(Event::PointerMoved(at));
    test.window.step();
    test.window.event(Event::MouseWheel {
        source: MouseWheelSource::Wheel,
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, 2.0),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    test.window.run_steps(30);
    assert!(test.loaded().camera.half_height < 0.95 * before);
    // What is under the mouse stays there.
    assert!(test.place(atom).distance(at) < 1.0);
}

#[test]
fn everything_by_keyboard() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let water = test.file("water.xyz", WATER);
    test.answer.borrow_mut().push(water);
    test.tab_to("Open molecule…");
    test.press(Key::Enter);
    test.settle();
    assert_eq!(test.names(), ["taxol", "water"]);

    test.tab_to("taxol");
    test.press(Key::Enter);
    test.settle();
    assert_eq!(test.loaded().molecule.atoms().len(), 113);

    test.tab_to("Name");
    test.window.key_press_modifiers(Modifiers::COMMAND, Key::A);
    test.window.event(Event::Text("Paclitaxel".into()));
    test.window.run_steps(2);
    test.press(Key::Enter);
    assert_eq!(test.names(), ["Paclitaxel", "water"]);

    let view = test.window.get_by_label_contains("3D view");
    view.focus();
    test.window.run_steps(3);
    let before = test.loaded().camera;
    test.press(Key::ArrowRight);
    let turned = test.loaded().camera;
    assert_ne!(turned.turn, before.turn);
    test.press(Key::ArrowUp);
    assert_ne!(test.loaded().camera.turn, turned.turn);
    test.press(Key::Plus);
    assert!(test.loaded().camera.half_height < before.half_height);
    test.press(Key::Minus);
    test.press(Key::Minus);
    assert!(test.loaded().camera.half_height > before.half_height);

    let window = test.window.state_mut();
    window.run(Command::Pick(Picking::Only(vec![4])));
    test.press(Key::Escape);
    assert!(test.loaded().picked.is_empty());
    // The arrows must not trap the keyboard in the view.
    test.tab_to("Remove…");
    test.press(Key::Enter);
    assert_eq!(test.names().len(), 2);
    test.tab_to("Remove Paclitaxel");
    test.press(Key::Enter);
    assert_eq!(test.names(), ["water"]);
}

/// Leaving the field renames, except with Escape.
#[test]
fn escape_keeps_the_old_name() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    test.window.get_by_label("Name").focus();
    test.window.run_steps(2);
    test.window.event(Event::Text("x".into()));
    test.window.run_steps(2);
    test.press(Key::Escape);
    assert_eq!(test.names(), ["taxol"]);
    assert_eq!(
        test.window.get_by_label("Name").value().as_deref(),
        Some("taxol")
    );
}

#[test]
fn removal_asks_first() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    test.click("Remove…");
    // How long it can be brought back is said before.
    assert!(test.shows("until the workspace is opened again"));
    test.click("Keep it");
    assert_eq!(test.names(), ["taxol"]);
    test.click("Remove…");
    test.press(Key::Escape);
    assert!(!test.shows("Keep it"));
    assert_eq!(test.names(), ["taxol"]);
    test.click("Remove…");
    test.click("Remove taxol");
    assert!(test.names().is_empty());
}

#[test]
fn error_stays_until_dismissed() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    let bad = test.file(
        "bad.sdf",
        "\n\n\n  1  0  0  0  0 V2000\n    0.0 zero 0.0 C\n",
    );
    test.window.state_mut().open_files(vec![bad]);
    test.settle();
    assert!(test.shows("bad.sdf: line 5"));
    test.window.run_steps(100);
    assert!(test.shows("bad.sdf: line 5"));
    // The molecule is still there.
    assert_eq!(test.loaded().molecule.atoms().len(), 113);
    test.click("Dismiss");
    assert!(!test.shows("bad.sdf"));
}

#[test]
fn read_only_says_so() {
    let test = window_with(&[benchmark("taxol.sdf")]);
    let path = test.folder.path().join("work");
    let mut second = empty_window();
    second.window.state_mut().open_workspace(&path);
    second.settle();
    assert!(second.shows("Reading only"));
    assert!(second.shows("3D view"));
    for name in ["Open molecule…", "Remove…", "Name"] {
        let node = second.window.get_by_label(name);
        assert!(node.accesskit_node().is_disabled(), "{name}");
    }
}

#[test]
fn the_charge_can_be_typed() {
    let mut test = window_with(&[]);
    let water = test.file("water.xyz", WATER);
    test.window.state_mut().open_files(vec![water]);
    test.settle();
    test.window.get_by_label("Charge").set_value_accesskit(1.0);
    test.window.run_steps(3);
    assert_eq!(test.loaded().molecule.charge(), 0);
    // Nine electrons cannot all be paired; the message says what to change.
    test.click("Set charge");
    assert!(test.shows("multiplicity 1 is impossible with 9 electrons"));
    assert_eq!(test.loaded().molecule.charge(), 0);
    test.window
        .get_by_label("Multiplicity")
        .set_value_accesskit(2.0);
    test.window.run_steps(3);
    test.click("Set charge");
    let m = &test.loaded().molecule;
    assert_eq!((m.charge(), m.multiplicity()), (1, 2));
}

#[test]
fn a_file_without_a_workspace_waits_for_one() {
    let mut test = empty_window();
    test.window
        .state_mut()
        .open_files(vec![benchmark("taxol.sdf")]);
    test.window.run_steps(3);
    assert!(test.shows("taxol.sdf"));
    test.answer
        .borrow_mut()
        .push(test.folder.path().join("new one"));
    test.click("New workspace…");
    test.settle();
    assert_eq!(test.names(), ["taxol"]);
}

#[test]
fn what_is_no_workspace_is_said() {
    let mut test = empty_window();
    test.answer.borrow_mut().push(test.folder.path().join("no"));
    test.click("Open workspace…");
    assert!(test.shows("is not a workspace"));
    assert!(test.shows("New workspace"));
}

#[test]
fn damaged_settings_are_no_reason_to_fail() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("settings.json");
    fs::write(&path, "{\"white\": tr").unwrap();
    assert!(Settings::read(&path).recent().is_empty());
}

#[test]
fn no_graphics_is_a_message() {
    let text = start_error("the adapter of driver 31.0.1 has no Vulkan");
    assert!(text.contains("driver 31.0.1"), "{text}");
    assert!(text.contains("graphics driver"), "{text}");
    // Without graphics the window still works, as all tests above, and says why it shows nothing.
    let test = window_with(&[benchmark("taxol.sdf")]);
    assert!(test.shows("no usable graphics"));
}

/// The frame is drawn again only if something changed.
#[test]
fn a_resting_window_does_nothing() {
    let mut test = window_with(&[benchmark("taxol.sdf")]);
    std::thread::sleep(Session::REST);
    test.window.run_steps(3);
    let viewport = &test.window.output().viewport_output;
    let delay = viewport.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(delay > Duration::from_secs(60), "{delay:?}");
}

/// The graphics card, or nothing if there is none.
fn graphics() -> Option<eframe::egui_wgpu::RenderState> {
    let camera = meta_view::Camera::fitting(&Default::default(), 1.0);
    if let Err(error) = meta_view::picture(&Default::default(), &camera, [8, 8], None) {
        let needed = std::env::var_os("METASTUDIO_NEEDS_GRAPHICS").is_some();
        assert!(!needed, "{error}");
        println!("skipped: no graphics");
        return None;
    }
    Some(egui_kittest::wgpu::create_render_state(
        egui_kittest::wgpu::default_wgpu_setup(),
        eframe::egui_wgpu::RendererOptions::PREDICTABLE,
    ))
}

/// The whole window with its molecule, as the graphics card draws it. The pictures are in
/// `target/pictures/`.
#[test]
fn the_molecule_is_in_the_window() {
    let Some(graphics) = graphics() else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("carotenoids");
    let mut workspace = Workspace::create(&path).unwrap();
    for name in ["beta-carotene.sdf", "cholesterol.sdf", "taxol.sdf"] {
        workspace.add(&benchmark(name)).unwrap();
    }
    let first = workspace.entries()[0].id;
    workspace
        .change(first, |e| e.name = "β-Carotin (1)".into())
        .unwrap();
    let second = workspace.entries()[1].id;
    workspace
        .change(second, |e| e.name = "a very long name ".repeat(18))
        .unwrap();
    drop(workspace);

    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(graphics.clone());
    let choose = |_: Choice| channel().1;
    let settings = Settings::read(&folder.path().join("settings.json"));
    let mut window = Window::new(settings, Some(graphics), Box::new(choose));
    window.open_workspace(&path);
    let mut test = Test {
        folder,
        window: Harness::builder()
            .with_size([1280.0, 800.0])
            .renderer(renderer)
            .build_ui_state(|ui, window: &mut Window| window.show(ui), window),
        answer: Rc::default(),
    };
    test.settle();
    test.click("taxol");
    test.settle();
    let atoms = (0..4).map(|k| test.front_atom(5 * k)).collect();
    test.window
        .state_mut()
        .run(Command::Pick(Picking::Only(atoms)));
    let pictures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    fs::create_dir_all(&pictures).unwrap();
    for (name, empty) in [("window-dark", [20, 23, 28]), ("window-white", [255; 3])] {
        test.window.run_steps(5);
        let picture = test.window.render().unwrap();
        picture.save(pictures.join(format!("{name}.png"))).unwrap();
        let view = test.view();
        let pixel = |p: Pos2| picture.get_pixel(p.x as u32, p.y as u32).0;
        assert_eq!(pixel(view.min + vec2(6.0, 6.0))[..3], empty);
        // Oxygen is red and is where the mouse would pick it.
        let m = &test.loaded().molecule;
        let is_oxygen = |k: &usize| m.atoms()[*k].element.symbol() == "O";
        let front = (0..30).map(|k| test.front_atom(k)).find(is_oxygen);
        let [r, g, b, _] = pixel(test.place(front.unwrap()));
        assert!(r > 110 && r > g + 50 && r > b + 50, "{r} {g} {b}");
        test.click("White background");
    }
}

/// Screens with more pixels than the largest picture must not stop the program.
#[test]
fn a_very_large_window_still_draws() {
    let Some(graphics) = graphics() else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("work");
    Workspace::create(&path)
        .unwrap()
        .add(&benchmark("taxol.sdf"))
        .unwrap();
    let settings = Settings::read(&folder.path().join("settings.json"));
    let mut window = Window::new(settings, Some(graphics), Box::new(|_| channel().1));
    window.open_workspace(&path);
    let mut test = Test {
        folder,
        window: Harness::builder()
            .with_size([7680.0, 1000.0])
            .build_ui_state(|ui, window: &mut Window| window.show(ui), window),
        answer: Rc::default(),
    };
    test.settle();
    assert!(test.view().width() > 7000.0);
}
