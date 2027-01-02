//! Colours of the window.

use eframe::egui::{self, Color32, Stroke, Visuals, vec2};

/// Behind a molecule.
pub(super) fn background(white: bool) -> [f32; 3] {
    if white {
        [1.0; 3]
    } else {
        [0.078, 0.090, 0.110]
    }
}

pub(super) fn apply(ui: &mut egui::Ui, white: bool) {
    if ui.visuals().dark_mode != white && ui.data(|data| data.get_temp::<bool>(id())).is_some() {
        return;
    }
    ui.data_mut(|data| data.insert_temp(id(), true));
    let mut visuals = if white {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    if white {
        visuals.panel_fill = Color32::from_rgb(244, 245, 247);
        visuals.weak_text_color = Some(Color32::from_rgb(80, 88, 100));
    } else {
        visuals.panel_fill = Color32::from_rgb(27, 31, 38);
        visuals.weak_text_color = Some(Color32::from_rgb(160, 168, 180));
        visuals.override_text_color = Some(Color32::from_rgb(222, 226, 232));
        visuals.selection.bg_fill = Color32::from_rgb(36, 74, 122);
    }
    visuals.selection.stroke = Stroke::new(1.0, strong(white));
    let theme = if white {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    ui.ctx().set_theme(theme);
    ui.ctx()
        .all_styles_mut(|style| style.spacing.button_padding = vec2(9.0, 5.0));
    ui.ctx().set_visuals_of(theme, visuals.clone());
    *ui.visuals_mut() = visuals;
}

fn id() -> egui::Id {
    egui::Id::unique("theme was set")
}

fn strong(white: bool) -> Color32 {
    if white {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

pub(super) fn error(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 138, 128)
    } else {
        Color32::from_rgb(176, 0, 32)
    }
}

pub(super) fn note(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 202, 105)
    } else {
        Color32::from_rgb(130, 80, 0)
    }
}
