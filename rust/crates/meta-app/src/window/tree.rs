//! The molecules of the workspace.

use eframe::egui::{self, AtomExt as _, RichText};

use super::{Action, Choice, file_name};
use crate::{Command, Session};

const LONGEST_FORMULA: usize = 14;

pub(super) fn show(ui: &mut egui::Ui, session: &Session, actions: &mut Vec<Action>) {
    let workspace = session.workspace();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Workspace").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let name = file_name(workspace.folder());
            let path = workspace.folder().display().to_string();
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(path);
        });
    });
    ui.add_space(4.0);
    egui::Panel::bottom("open")
        .show_separator_line(false)
        .show(ui, |ui| {
            ui.add_space(6.0);
            ui.add_enabled_ui(!workspace.read_only(), |ui| {
                if ui.button("Open molecule…").clicked() {
                    actions.push(Action::Choose(Choice::Molecules));
                }
            });
            ui.add_space(6.0);
        });
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if workspace.entries().is_empty() {
                ui.label("No molecules yet. Open a file, or drop one here.");
            }
            for entry in workspace.entries() {
                // A longer formula would leave no room for the name. The details have it too.
                let formula = match entry.formula.len() {
                    0..=LONGEST_FORMULA => entry.formula.as_str(),
                    _ => "",
                };
                let selected = session.selected() == Some(entry.id);
                let row = (
                    egui::Atom::from(entry.name.as_str()).atom_shrink(true),
                    egui::Atom::grow(),
                    RichText::new(formula).weak(),
                );
                let size = egui::vec2(ui.available_width(), 26.0);
                let row = ui.add(
                    egui::Button::selectable(selected, row)
                        .truncate()
                        .min_size(size),
                );
                ui.ctx().accesskit_node_builder(row.id, |node| {
                    node.set_label(entry.name.as_str());
                    node.set_description(entry.formula.as_str());
                });
                if row.clicked() {
                    actions.push(Action::Run(Command::Select(entry.id)));
                }
            }
        });
}
