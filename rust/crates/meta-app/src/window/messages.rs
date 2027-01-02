//! Errors and notes, which stay until they are dismissed.

use eframe::egui::{self, RichText};

use super::theme;
use crate::AppError;

struct Message {
    text: String,
    is_error: bool,
}

#[derive(Default)]
pub(super) struct Messages(Vec<Message>);

impl Messages {
    pub fn error(&mut self, error: &AppError) {
        let mut text = error.to_string();
        // Errors start with a small letter, as they can follow others, unless a name comes first.
        if !matches!(error, AppError::Molecule { .. })
            && let Some(first) = text.get_mut(..1)
        {
            first.make_ascii_uppercase();
        }
        self.add(text, true);
    }

    pub fn note(&mut self, text: String) {
        self.add(text, false);
    }

    fn add(&mut self, text: String, is_error: bool) {
        // The same again tells nothing new.
        if self.0.iter().all(|message| message.text != text) {
            self.0.push(Message { text, is_error });
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.0.is_empty() {
            return;
        }
        let mut dismissed = None;
        egui::Panel::top("messages").show(ui, |ui| {
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (k, message) in self.0.iter().enumerate() {
                        if show_one(ui, message) {
                            dismissed = Some(k);
                        }
                    }
                });
            ui.add_space(4.0);
        });
        if let Some(k) = dismissed {
            self.0.remove(k);
            ui.ctx().request_repaint();
        }
    }
}

/// Returns whether the message was dismissed.
fn show_one(ui: &mut egui::Ui, message: &Message) -> bool {
    ui.horizontal_top(|ui| {
        let dismissed = ui.button("Dismiss").clicked();
        let (word, colour) = if message.is_error {
            ("Error", theme::error(ui))
        } else {
            ("Note", theme::note(ui))
        };
        ui.label(RichText::new(word).color(colour).strong());
        let text = ui.add(egui::Label::new(&message.text).wrap());
        // Screen readers say a new message without being asked.
        ui.ctx().accesskit_node_builder(text.id, |node| {
            node.set_live(egui::accesskit::Live::Assertive);
        });
        dismissed
    })
    .inner
}
