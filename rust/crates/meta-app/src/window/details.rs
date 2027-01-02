//! What is known of the selected molecule, and what can be done with it.

use eframe::egui::{self, Key, RichText};
use meta_mol::{BOHR_IN_ANGSTROM, Molecule};
use meta_view::Camera;

use super::{Action, theme};
use crate::{Command, Entry, Loaded, MoleculeId, Picking, Session};

/// More picked atoms than this are only counted.
const MOST_LISTED: usize = 200;

/// What has been typed but not used yet.
#[derive(Default)]
pub(super) struct Details {
    of: Option<(MoleculeId, String, i32, u32)>,
    name: String,
    charge: i32,
    multiplicity: u32,
}

impl Details {
    pub fn show(&mut self, ui: &mut egui::Ui, session: &Session, actions: &mut Vec<Action>) {
        let entry = session.selected().map(|id| session.workspace().entry(id));
        let Some(Ok(entry)) = entry else {
            return;
        };
        let writable = !session.workspace().read_only();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.add_space(8.0);
                let Some(loaded) = session.current() else {
                    ui.add_enabled_ui(writable, |ui| remove_button(ui, entry, actions));
                    return;
                };
                self.follow(entry, &loaded.molecule);
                ui.label(format!(
                    "{}, {} atoms",
                    loaded.molecule.formula(),
                    loaded.molecule.atoms().len()
                ));
                ui.add_space(6.0);
                ui.add_enabled_ui(writable, |ui| {
                    self.name(ui, entry, actions);
                    self.charge(ui, loaded, actions);
                    ui.add_space(6.0);
                    remove_button(ui, entry, actions);
                });
                for note in &loaded.notes {
                    ui.add_space(8.0);
                    ui.label(RichText::new("Note").color(theme::note(ui)).strong());
                    ui.label(note);
                }
                ui.add_space(8.0);
                ui.separator();
                show_picked(ui, session, loaded, actions);
            });
    }

    /// Starts from the molecule's values when another one is selected or they have changed.
    fn follow(&mut self, entry: &Entry, molecule: &Molecule) {
        let (charge, multiplicity) = (molecule.charge(), molecule.multiplicity());
        let now = Some((entry.id, entry.name.clone(), charge, multiplicity));
        if self.of != now {
            self.name.clone_from(&entry.name);
            (self.charge, self.multiplicity) = (charge, multiplicity);
            self.of = now;
        }
    }

    fn name(&mut self, ui: &mut egui::Ui, entry: &Entry, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let label = ui.label("Name");
            let field = ui.text_edit_singleline(&mut self.name);
            if field.labelled_by(label.id).lost_focus() && self.name != entry.name {
                // Shows the old name again after Escape, and if the new one is refused.
                self.of = None;
                if ui.input(|input| input.key_pressed(Key::Escape)) {
                    return;
                }
                let name = std::mem::take(&mut self.name);
                actions.push(Action::Run(Command::Rename(entry.id, name)));
            }
        });
    }

    fn charge(&mut self, ui: &mut egui::Ui, loaded: &Loaded, actions: &mut Vec<Action>) {
        egui::Grid::new("charge").num_columns(2).show(ui, |ui| {
            let label = ui.label("Charge");
            ui.add(egui::DragValue::new(&mut self.charge).range(-999..=999))
                .labelled_by(label.id);
            ui.end_row();
            let label = ui.label("Multiplicity");
            ui.add(egui::DragValue::new(&mut self.multiplicity).range(1..=999))
                .labelled_by(label.id);
            ui.end_row();
        });
        let (charge, multiplicity) = (self.charge, self.multiplicity);
        let molecule = &loaded.molecule;
        let changed = (charge, multiplicity) != (molecule.charge(), molecule.multiplicity());
        let button = ui.add_enabled(changed, egui::Button::new("Set charge"));
        if button.clicked() {
            actions.push(Action::Run(Command::SetCharge {
                id: loaded.id,
                charge,
                multiplicity,
            }));
        }
    }
}

fn remove_button(ui: &mut egui::Ui, entry: &Entry, actions: &mut Vec<Action>) {
    if ui.button("Remove…").clicked() {
        actions.push(Action::AskToRemove(entry.id));
    }
}

fn show_picked(ui: &mut egui::Ui, session: &Session, loaded: &Loaded, actions: &mut Vec<Action>) {
    let count = loaded.picked.len();
    let hidden = loaded.visible.iter().filter(|&&visible| !visible).count();
    ui.label(RichText::new(format!("Picked atoms: {count}")).strong());
    if count == 0 {
        ui.label("Click an atom. Shift adds more, and Shift with dragging picks a box.");
    }
    let mut run = |command| actions.push(Action::Run(command));
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(count > 0, |ui| {
            if ui.button("Zoom to them").clicked() {
                run(Command::ShowPicked);
            }
            if ui.button("Hide them").clicked() {
                run(Command::Hide(loaded.picked.clone()));
            }
            if ui.button("Clear").clicked() {
                run(Command::Pick(Picking::Clear));
            }
        });
        if ui.button("Invert").clicked() {
            run(Command::Pick(Picking::Invert));
        }
    });
    ui.horizontal_wrapped(|ui| {
        if let Some(scene) = session.scene()
            && ui.button("Show it all").clicked()
        {
            run(Command::SetCamera(Camera {
                turn: loaded.camera.turn,
                ..Camera::fitting(scene, 1.0)
            }));
        }
        let text = format!("Show hidden atoms ({hidden})");
        if ui
            .add_enabled(hidden > 0, egui::Button::new(text))
            .clicked()
        {
            run(Command::ShowAll);
        }
    });
    if count == 0 {
        return;
    }
    ui.add_space(6.0);
    egui::Grid::new("picked")
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for heading in ["Atom", "x / Å", "y / Å", "z / Å"] {
                ui.label(heading);
            }
            ui.end_row();
            for &atom in loaded.picked.iter().take(MOST_LISTED) {
                ui.label(atom_name(&loaded.molecule, atom));
                for x in loaded.molecule.atoms()[atom].position {
                    ui.monospace(format!("{:.4}", x * BOHR_IN_ANGSTROM));
                }
                ui.end_row();
            }
        });
    if count > MOST_LISTED {
        ui.label(format!("and {} more", count - MOST_LISTED));
    }
}

/// An atom as the user sees it: its symbol and its number from 1.
fn atom_name(molecule: &Molecule, atom: usize) -> String {
    format!("{}{}", molecule.atoms()[atom].element.symbol(), atom + 1)
}
