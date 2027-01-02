//! Turning, moving and zooming, and which atom is under the mouse.

use std::path::Path;

use meta_mol::{Atom, Element, Molecule, read_file};
use meta_view::glam::{Quat, Vec2, Vec3, vec2};
use meta_view::{Camera, Look, Scene};

const SIZE: Vec2 = vec2(900.0, 700.0);

fn taxol() -> Molecule {
    let molecules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../metastudio/benchmarks");
    read_file(&molecules.join("molecules/taxol.sdf"), None, 1).unwrap()
}

fn scene(m: &Molecule) -> Scene {
    let count = m.atoms().len();
    Scene::new(
        m,
        &Look {
            visible: &vec![true; count],
            picked: &vec![false; count],
        },
    )
}

fn fitting(scene: &Scene) -> Camera {
    Camera::fitting(scene, SIZE.x / SIZE.y)
}

/// Twenty directions spread over the sphere.
fn directions() -> impl Iterator<Item = Quat> {
    (0..20).map(|k| {
        let (k, golden) = (k as f32, 2.399_963);
        let y = 1.0 - (k + 0.5) / 10.0;
        let r = (1.0 - y * y).sqrt();
        let to = Vec3::new(r * (k * golden).cos(), y, r * (k * golden).sin());
        Quat::from_rotation_arc(Vec3::Z, to)
    })
}

#[test]
fn projected_atoms_are_picked() {
    let scene = scene(&taxol());
    assert_eq!(scene.balls.len(), 113);
    for turn in directions() {
        let camera = Camera {
            turn,
            ..fitting(&scene)
        };
        let mut themselves = 0;
        for (k, ball) in scene.balls.iter().enumerate() {
            let at = camera.project(ball.centre, SIZE);
            assert!(at.x > 0.0 && at.x < SIZE.x && at.y > 0.0 && at.y < SIZE.y);
            let atom = camera.atom_at(&scene, at.truncate(), SIZE).unwrap();
            themselves += usize::from(atom == scene.atom_of(k));
            let depth = camera.project(scene.balls[atom].centre, SIZE).z;
            assert!(depth >= at.z, "{k} gave {atom} behind it");
        }
        // Most atoms are not behind others.
        assert!(themselves > 60, "{themselves}");
    }
}

#[test]
fn hidden_atoms_are_not_picked() {
    let m = taxol();
    let all = scene(&m);
    let camera = fitting(&all);
    let at = camera.project(all.balls[40].centre, SIZE).truncate();
    let front = camera.atom_at(&all, at, SIZE).unwrap();

    let mut visible = vec![true; 113];
    visible[front] = false;
    let look = Look {
        visible: &visible,
        picked: &[false; 113],
    };
    let fewer = Scene::new(&m, &look);
    assert_eq!(fewer.balls.len(), 112);
    assert_ne!(camera.atom_at(&fewer, at, SIZE), Some(front));
    let everything = camera.atoms_in(&fewer, Vec2::ZERO, SIZE, SIZE);
    assert_eq!(everything.len(), 112);
    assert!(!everything.contains(&front));
    // A bond needs both of its atoms.
    assert!(fewer.sticks.len() < all.sticks.len());
}

#[test]
fn empty_space_gives_nothing() {
    let scene = scene(&taxol());
    let camera = fitting(&scene);
    assert_eq!(camera.atom_at(&scene, vec2(1.0, 1.0), SIZE), None);
    assert_eq!(camera.atom_at(&scene, vec2(f32::NAN, 1.0), SIZE), None);
    let nothing = camera.atoms_in(&scene, vec2(0.0, 0.0), vec2(2.0, 2.0), SIZE);
    assert!(nothing.is_empty());
}

#[test]
fn zoom_keeps_the_point_under_the_mouse() {
    let scene = scene(&taxol());
    let before = Camera {
        turn: directions().nth(7).unwrap(),
        ..fitting(&scene)
    };
    let point = scene.balls[40].centre;
    let at = before.project(point, SIZE).truncate();
    for factor in [0.5, 1.1, 3.0] {
        let after = before.zoomed(factor, at, SIZE);
        let moved = after.project(point, SIZE).truncate().distance(at);
        assert!(moved < 0.01, "{moved}");
        assert!((before.half_height / after.half_height / factor - 1.0).abs() < 1e-5);
    }
    // No zoom leads to a picture of nothing.
    for factor in [0.0, 1e30, f32::NAN] {
        let after = before.zoomed(factor, at, SIZE);
        assert!(after.half_height.is_finite() && after.half_height > 0.0);
        assert!(after.centre.is_finite());
    }
}

#[test]
fn dragging_follows_the_mouse() {
    let scene = scene(&taxol());
    let before = fitting(&scene);
    let point = before.centre + Vec3::Z;
    let start = before.project(point, SIZE);

    // The front side goes where the mouse goes.
    let turned = before.dragged(vec2(20.0, 10.0), SIZE).project(point, SIZE);
    assert!(turned.x > start.x && turned.y > start.y);

    let moved = before.moved(vec2(20.0, 10.0), SIZE).project(point, SIZE);
    assert!((moved - start).truncate().distance(vec2(20.0, 10.0)) < 0.01);

    // Many small turns leave the lengths as they are.
    let mut camera = before;
    for _ in 0..10_000 {
        camera = camera.dragged(vec2(3.0, 2.0), SIZE);
    }
    assert!((camera.turn.length() - 1.0).abs() < 1e-5);
}

#[test]
fn box_picks_centres_inside() {
    let scene = scene(&taxol());
    let camera = fitting(&scene);
    let (a, b) = (vec2(300.0, 200.0), vec2(600.0, 450.0));
    let inside = |k: &usize| {
        let p = camera.project(scene.balls[*k].centre, SIZE);
        p.x >= a.x && p.x <= b.x && p.y >= a.y && p.y <= b.y
    };
    let expected: Vec<usize> = (0..113).filter(inside).collect();
    assert!(!expected.is_empty() && expected.len() < 113);
    for (from, to) in [
        (a, b),
        (b, a),
        (vec2(a.x, b.y), vec2(b.x, a.y)),
        (vec2(b.x, a.y), vec2(a.x, b.y)),
    ] {
        assert_eq!(camera.atoms_in(&scene, from, to, SIZE), expected);
    }
}

#[test]
fn one_atom_fits() {
    let helium = Atom {
        element: Element::from_symbol("He").unwrap(),
        position: [3.0, -2.0, 1.0],
    };
    let scene = scene(&Molecule::new(vec![helium], 0, 1).unwrap());
    let camera = fitting(&scene);
    assert!(camera.half_height.is_finite() && camera.half_height > 0.5);
    assert_eq!(camera.atom_at(&scene, SIZE / 2.0, SIZE), Some(0));
    // Nothing at all, and a window without width, are no reason to fail either.
    let nothing = Scene::default();
    for aspect in [1.0, 0.0, f32::NAN] {
        let camera = Camera::fitting(&nothing, aspect);
        assert!(camera.half_height.is_finite() && camera.half_height > 0.0);
    }
}
