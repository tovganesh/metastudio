//! How fast the window is: the first picture of one molecule, and turning 50,059 atoms.
//!
//! `cargo run --release -p meta-app --example speed [picture.png]` also saves a picture of the
//! window with its first molecules. Do not touch the mouse while it runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, ColorImage, ViewportBuilder, ViewportCommand};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu::{PollType, PresentMode};
use meta_app::window::{Settings, Window, start_error, system_chooser};
use meta_app::{Command, Workspace};
use meta_mol::{BOHR_IN_ANGSTROM, Molecule, read_file};
use meta_view::glam::vec2;

const TURNING: Duration = Duration::from_secs(10);

struct Speed {
    window: Window,
    began: Instant,
    large: PathBuf,
    graphics: Option<RenderState>,
    picture: Option<PathBuf>,
    stage: Stage,
}

enum Stage {
    First,
    /// Drawn once; the next frame shows that it has reached the screen.
    Drawn,
    Picture(Receiver<Arc<ColorImage>>),
    Reading(Instant),
    Turning {
        since: Instant,
        last: Instant,
        frames: Vec<f64>,
    },
    Done,
}

impl eframe::App for Speed {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let now = Instant::now();
        let atoms = self
            .window
            .session()
            .and_then(|session| session.current())
            .map_or(0, |loaded| loaded.molecule.atoms().len());
        match &mut self.stage {
            Stage::First if atoms > 0 => self.stage = Stage::Drawn,
            Stage::First => {}
            Stage::Drawn => {
                let time = self.began.elapsed().as_secs_f64();
                println!("first picture, {atoms} atoms: {time:.2} s after the start");
                if self.picture.is_some() {
                    let (sender, receiver) = channel();
                    ui.ctx().request_screenshot(move |image| {
                        // The window may have been closed.
                        let _ = sender.send(image);
                    });
                    self.stage = Stage::Picture(receiver);
                } else {
                    self.open_large();
                }
            }
            Stage::Picture(taken) => {
                if let Ok(image) = taken.try_recv()
                    && let Some(path) = &self.picture
                {
                    save(&image, path);
                    self.open_large();
                }
            }
            Stage::Reading(since) if atoms > 50_000 => {
                let time = since.elapsed().as_secs_f64();
                println!("{atoms} atoms: {time:.2} s from the file to the first picture");
                self.stage = Stage::Turning {
                    since: now,
                    last: now,
                    frames: Vec::new(),
                };
            }
            Stage::Reading(_) => {}
            Stage::Done => {}
            Stage::Turning {
                since,
                last,
                frames,
            } => {
                // Otherwise only the time to ask for a frame would be measured.
                if let Some(graphics) = &self.graphics {
                    let wait = PollType::wait_indefinitely();
                    graphics.device.poll(wait).expect("the card answers");
                }
                let now = Instant::now();
                frames.push((now - *last).as_secs_f64() * 1e3);
                *last = now;
                if now - *since > TURNING {
                    // The first picture of the new molecule is not one of turning.
                    let mut times = frames.split_off(2);
                    times.sort_by(f64::total_cmp);
                    let mean = times.iter().sum::<f64>() / times.len() as f64;
                    println!(
                        "{atoms} atoms turning: {:.0} frames/s, 99 of 100 within {:.1} ms, \
                         slowest {:.1} ms",
                        1e3 / mean,
                        times[times.len() * 99 / 100],
                        times[times.len() - 1]
                    );
                    self.finish(ui);
                }
                if let Some(loaded) = self.window.session().and_then(|s| s.current()) {
                    let camera = loaded.camera.dragged(vec2(4.0, 1.0), vec2(800.0, 800.0));
                    self.window.run(Command::SetCamera(camera));
                }
            }
        }
        self.window.show(ui);
        ui.request_repaint();
    }
}

impl Speed {
    /// Also saves a picture of the large molecule, next to the first one.
    fn finish(&mut self, ui: &egui::Ui) {
        self.stage = Stage::Done;
        let ctx = ui.ctx().clone();
        let Some(path) = self.picture.as_ref().map(|p| p.with_extension("large.png")) else {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        };
        ui.ctx().request_screenshot(move |image| {
            save(&image, &path);
            ctx.send_viewport_cmd(ViewportCommand::Close);
        });
    }

    fn open_large(&mut self) {
        self.window.open_files(vec![self.large.clone()]);
        self.stage = Stage::Reading(Instant::now());
    }
}

fn save(image: &ColorImage, path: &Path) {
    let [width, height] = image.resolution().map(|x| x as u32);
    let pixels = image.pixels().iter().flat_map(|p| p.to_array()).collect();
    let image = image::RgbaImage::from_raw(width, height, pixels).expect("the size fits");
    image.save(path).expect("the picture can be written");
}

/// 443 copies, 25 Å apart.
fn copies(m: &Molecule) -> String {
    let mut text = format!("{}\n\n", 443 * m.atoms().len());
    for copy in 0..443 {
        let shift = [copy % 8, copy / 8 % 8, copy / 64].map(|cell| f64::from(cell) * 25.0);
        for atom in m.atoms() {
            let [x, y, z] = [0, 1, 2].map(|k| atom.position[k] * BOHR_IN_ANGSTROM + shift[k]);
            text += &format!("{} {x:.4} {y:.4} {z:.4}\n", atom.element.symbol());
        }
    }
    text
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let benchmarks =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../metastudio/benchmarks/molecules");
    let folder = tempfile::tempdir()?;
    let taxol = benchmarks.join("taxol.sdf");
    let large = folder.path().join("large.xyz");
    std::fs::write(&large, copies(&read_file(&taxol, None, 1)?))?;
    let path = folder.path().join("carotenoids");
    let mut workspace = Workspace::create(&path)?;
    workspace.add(&taxol)?;
    for (name, file) in [
        ("β-Carotin", "beta-carotene.sdf"),
        ("水", "cholesterol.sdf"),
    ] {
        let id = workspace.add(&benchmarks.join(file))?;
        workspace.change(id, |entry| entry.name = name.into())?;
    }
    drop(workspace);

    let picture = std::env::args_os().nth(1).map(PathBuf::from);
    let settings = Settings::read(&folder.path().join("settings.json"));
    let mut options = eframe::NativeOptions {
        viewport: ViewportBuilder::default().with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    // Otherwise the screen decides how many frames there are.
    options.wgpu_options.surface.present_mode = PresentMode::AutoNoVsync;
    // The files above are not part of the start.
    let began = Instant::now();
    let start = move |context: &eframe::CreationContext<'_>| {
        let graphics = context.wgpu_render_state.clone();
        if let Some(graphics) = &graphics {
            let info = graphics.adapter.get_info();
            println!("{}, {:?}", info.name, info.backend);
        }
        let mut window = Window::new(settings, graphics, system_chooser());
        window.open_workspace(&path);
        Ok(Box::new(Speed {
            window,
            began,
            large,
            graphics: context.wgpu_render_state.clone(),
            picture,
            stage: Stage::First,
        }) as Box<dyn eframe::App>)
    };
    eframe::run_native("speed", options, Box::new(start)).map_err(|e| start_error(e).into())
}
