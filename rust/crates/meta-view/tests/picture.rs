//! Drawn pictures, compared with stored ones that a person has looked at.
//!
//! A picture that differs is written to `target/pictures/`.

use std::path::Path;

use meta_mol::{Molecule, read_file, read_sdf, read_xyz};
use meta_view::glam::{Quat, Vec3, vec3};
use meta_view::{Camera, Look, RgbaImage, Scene, Stick, ViewError, picture};

const SIZE: [u32; 2] = [320, 240];
const DARK: [f32; 3] = [0.078, 0.090, 0.110];

/// The picture, or nothing on a computer without graphics.
fn draw(scene: &Scene, camera: &Camera, background: Option<[f32; 3]>) -> Option<RgbaImage> {
    match picture(scene, camera, SIZE, background) {
        Ok(picture) => Some(picture),
        Err(error @ ViewError::NoGraphics(_)) => {
            assert!(
                std::env::var_os("METASTUDIO_NEEDS_GRAPHICS").is_none(),
                "{error}"
            );
            println!("skipped: no graphics");
            None
        }
        Err(error) => panic!("{error}"),
    }
}

fn compare(name: &str, drawn: &RgbaImage) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stored = image::open(root.join(format!("tests/pictures/{name}.png")))
        .map(|picture| picture.to_rgba8())
        .unwrap_or_default();
    let differs = |(a, b): &(&image::Rgba<u8>, &image::Rgba<u8>)| {
        a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 24)
    };
    let different = stored.pixels().zip(drawn.pixels()).filter(differs).count();
    let most = drawn.pixels().len() / 200;
    if stored.dimensions() != drawn.dimensions() || different > most {
        let folder = root.join("../../target/pictures");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{name}.png"));
        drawn.save(&path).unwrap();
        panic!("{different} pixels differ from the stored picture; see {path:?}");
    }
}

fn taxol() -> Molecule {
    let molecules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../metastudio/benchmarks");
    read_file(&molecules.join("molecules/taxol.sdf"), None, 1).unwrap()
}

fn taxol_scene(picked: &[usize]) -> (Scene, Camera) {
    let mut marks = [false; 113];
    for &i in picked {
        marks[i] = true;
    }
    let look = Look {
        visible: &[],
        picked: &marks,
    };
    let scene = Scene::new(&taxol(), &look);
    let camera = Camera::fitting(&scene, 4.0 / 3.0);
    (scene, camera)
}

/// Benzene, ethene and ethyne side by side, with bonds of every order.
fn bond_orders() -> Scene {
    let (mut atoms, mut bonds) = (Vec::new(), Vec::new());
    for k in 0..6 {
        let (y, x) = (f64::from(k) * 60.0).to_radians().sin_cos();
        atoms.push(("C", 1.39 * x, 1.39 * y));
        bonds.push((k + 1, (k + 1) % 6 + 1, 4));
    }
    for k in 0..6 {
        let (y, x) = (f64::from(k) * 60.0).to_radians().sin_cos();
        atoms.push(("H", 2.48 * x, 2.48 * y));
        bonds.push((k + 1, k + 7, 1));
    }
    for (symbol, x, y) in [("C", 4.5, 0.67), ("C", 4.5, -0.67)] {
        atoms.push((symbol, x, y));
    }
    for (x, y) in [(3.57, 1.24), (5.43, 1.24), (3.57, -1.24), (5.43, -1.24)] {
        atoms.push(("H", x, y));
    }
    bonds.extend([
        (13, 14, 2),
        (13, 15, 1),
        (13, 16, 1),
        (14, 17, 1),
        (14, 18, 1),
    ]);
    for (symbol, y) in [("C", 0.6), ("C", -0.6), ("H", 1.66), ("H", -1.66)] {
        atoms.push((symbol, 7.0, y));
    }
    bonds.extend([(19, 20, 3), (19, 21, 1), (20, 22, 1)]);

    let mut text = format!(
        "\n\n\n{:3}{:3}  0  0  0  0  0  0  0  0999 V2000\n",
        atoms.len(),
        bonds.len()
    );
    for (symbol, x, y) in atoms {
        text += &format!("{x:10.4}{y:10.4}    0.0000 {symbol:<3} 0  0\n");
    }
    for (i, j, order) in bonds {
        text += &format!("{i:3}{j:3}{order:3}  0\n");
    }
    let m = read_sdf(&(text + "M  END\n"), 1).unwrap();
    Scene::new(
        &m,
        &Look {
            visible: &[],
            picked: &[],
        },
    )
}

#[test]
fn taxol_looks_as_stored() {
    let (scene, camera) = taxol_scene(&[]);
    if let Some(drawn) = draw(&scene, &camera, Some(DARK)) {
        compare("taxol", &drawn);
    }
}

#[test]
fn bond_orders_look_as_stored() {
    let scene = bond_orders();
    let camera = Camera::fitting(&scene, 4.0 / 3.0);
    let closer = Camera {
        half_height: 4.0,
        ..camera
    };
    if let Some(drawn) = draw(&scene, &closer, Some(DARK)) {
        compare("bond-orders", &drawn);
    }
    // Sticks seen from the side and from one end.
    let turned = Camera {
        turn: Quat::from_rotation_x(1.2),
        ..closer
    };
    if let Some(drawn) = draw(&scene, &turned, Some(DARK)) {
        compare("bond-orders-turned", &drawn);
    }
}

#[test]
fn picked_atoms_are_outlined() {
    // The stored picture allows more differences than four outlines make, so they are counted.
    let orange = |p: &&image::Rgba<u8>| p.0[0] > 230 && (120..180).contains(&p.0[1]) && p.0[2] < 60;
    let (scene, camera) = taxol_scene(&[3, 9, 40, 80]);
    let (plain, _) = taxol_scene(&[]);
    if let Some(drawn) = draw(&scene, &camera, Some(DARK)) {
        assert!(drawn.pixels().filter(orange).count() > 30);
        compare("taxol-picked", &drawn);
    }
    if let Some(drawn) = draw(&plain, &camera, Some(DARK)) {
        assert_eq!(drawn.pixels().filter(orange).count(), 0);
    }
}

/// An aromatic bond has one full stick and four dashes.
#[test]
fn sticks_tell_the_order() {
    let sticks = bond_orders().sticks;
    let aromatic = 6 * (1 + 4) + 6;
    let (double, triple) = (2 + 4, 3 + 2);
    assert_eq!(sticks.len(), aromatic + double + triple);
    // Those of a multiple bond lie side by side as first seen.
    for (bond, count) in [(4.5, 2), (7.0, 3)] {
        let along = |s: &&Stick| (s.from.x - bond).abs() < 0.3 && s.radius < 0.1;
        let mut places: Vec<f32> = sticks.iter().filter(along).map(|s| s.from.x).collect();
        places.sort_by(f32::total_cmp);
        assert_eq!(places.len(), count);
        assert!(places.windows(2).all(|p| p[1] - p[0] > 0.15), "{places:?}");
    }
}

#[test]
fn white_background() {
    let (scene, camera) = taxol_scene(&[3, 9, 40, 80]);
    if let Some(drawn) = draw(&scene, &camera, Some([1.0; 3])) {
        assert_eq!(drawn.get_pixel(0, 0).0, [255; 4]);
        compare("taxol-white", &drawn);
    }
}

#[test]
fn no_background() {
    let (scene, camera) = taxol_scene(&[]);
    if let Some(drawn) = draw(&scene, &camera, None) {
        assert_eq!(drawn.get_pixel(0, 0).0, [0; 4]);
        compare("taxol-no-background", &drawn);
    }
}

/// Oxygen, which is red, and nitrogen, which is blue, at these places in Å.
fn atoms(places: &[(&str, Vec3)]) -> Scene {
    let mut text = format!("{}\n\n", places.len());
    for (symbol, p) in places {
        text += &format!("{symbol} {} {} {}\n", p.x, p.y, p.z);
    }
    let electrons = places.iter().map(|p| if p.0 == "O" { 8 } else { 7 });
    let multiplicity = electrons.sum::<u32>() % 2 + 1;
    let look = Look {
        visible: &[],
        picked: &[],
    };
    Scene::new(&read_xyz(&text, 0, multiplicity).unwrap(), &look)
}

const FRONT: (&str, Vec3) = ("O", vec3(0.0, 0.0, 2.0));
const BACK: (&str, Vec3) = ("N", vec3(0.0, 0.0, -2.0));

#[test]
fn front_atom_hides_the_one_behind() {
    for both in [[FRONT, BACK], [BACK, FRONT]] {
        let scene = atoms(&both);
        let camera = Camera::fitting(&scene, 4.0 / 3.0);
        let behind = Camera {
            turn: Quat::from_rotation_y(std::f32::consts::PI),
            ..camera
        };
        for (camera, red) in [(camera, true), (behind, false)] {
            if let Some(drawn) = draw(&scene, &camera, Some([0.0; 3])) {
                let [r, _, b, _] = drawn.get_pixel(160, 120).0;
                assert_eq!(r > b, red, "{r} {b}");
            }
        }
    }
}

/// Only a part of a large scene is in sight, far from its middle.
#[test]
fn a_close_look_cuts_nothing_off() {
    let scene = atoms(&[FRONT, BACK, ("O", vec3(500.0, 0.0, 300.0))]);
    let camera = Camera {
        turn: Quat::IDENTITY,
        centre: vec3(500.0, 0.0, -900.0),
        half_height: 2.0,
    };
    if let Some(drawn) = draw(&scene, &camera, Some([0.0; 3])) {
        assert!(drawn.get_pixel(160, 120).0[0] > 60);
    }
}

#[test]
fn nothing_to_draw_is_background() {
    let camera = Camera::fitting(&Scene::default(), 1.0);
    if let Some(drawn) = draw(&Scene::default(), &camera, Some([1.0; 3])) {
        assert_eq!(drawn.dimensions(), (320, 240));
        assert!(drawn.pixels().all(|p| p.0 == [255; 4]));
    }
}

#[test]
fn too_large_is_an_error() {
    let scene = atoms(&[FRONT, BACK]);
    let camera = Camera {
        turn: Quat::IDENTITY,
        centre: Vec3::ZERO,
        half_height: 2.0,
    };
    match picture(&scene, &camera, [100_000, 10], None) {
        Err(error @ ViewError::TooLarge { .. }) => {
            assert!(error.to_string().contains("100000 × 10"), "{error}");
        }
        Err(ViewError::NoGraphics(_)) => println!("skipped: no graphics"),
        Ok(_) => panic!("no error"),
    }
}
