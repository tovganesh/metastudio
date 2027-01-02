//! The program `metastudio-desktop [workspace] [files…]`.

// On Windows, a program with a window should not open a console too.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use eframe::egui::ViewportBuilder;
use meta_app::window::{Settings, Window, start_error, system_chooser};

fn main() -> ExitCode {
    let mut paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // A file alone may come from a double click; its workspace is then asked for.
    let workspace = match paths.first() {
        Some(path) if !path.is_file() => Some(paths.remove(0)),
        _ => None,
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("MeTA Studio")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    let start = move |context: &eframe::CreationContext<'_>| {
        let settings = Settings::read(&Settings::usual_path());
        let graphics = context.wgpu_render_state.clone();
        let mut window = Window::new(settings, graphics, system_chooser());
        if let Some(workspace) = workspace {
            window.open_workspace(&workspace);
        }
        window.open_files(paths);
        Ok(Box::new(window) as Box<dyn eframe::App>)
    };
    match eframe::run_native("metastudio-desktop", options, Box::new(start)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let text = start_error(error);
            eprintln!("{text}");
            // Needs no graphics card, and is the only thing seen after a double click.
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("MeTA Studio")
                .set_description(text)
                .show();
            ExitCode::FAILURE
        }
    }
}
