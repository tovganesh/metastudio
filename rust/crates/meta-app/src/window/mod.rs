//! What is on the screen. Every change goes to the session as a [`Command`].

mod choose;
mod details;
mod messages;
mod settings;
mod theme;
mod tree;
mod view;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, Key, RichText};
use eframe::egui_wgpu::RenderState;

pub use choose::{Choice, Chooser, system_chooser};
pub use settings::Settings;

use crate::{AppError, Command, MoleculeId, Session, Workspace};
use details::Details;
use messages::Messages;
use view::View;

/// What a part of the window asks for. It is done after all parts have been drawn.
enum Action {
    Run(Command),
    Choose(Choice),
    OpenWorkspace(PathBuf),
    CloseWorkspace,
    AskToRemove(MoleculeId),
    SetWhite(bool),
}

/// The whole content of the window.
pub struct Window {
    session: Option<Session>,
    settings: Settings,
    choose: Chooser,
    /// A question for files that the user has not answered yet.
    asked: Option<(Choice, Receiver<Vec<PathBuf>>)>,
    /// Files to open as soon as there is a workspace.
    waiting: Vec<PathBuf>,
    messages: Messages,
    details: Details,
    view: View,
    /// The molecule whose removal needs a yes.
    removing: Option<MoleculeId>,
}

impl Window {
    /// Without graphics, everything works except that no molecule is drawn.
    pub fn new(settings: Settings, graphics: Option<RenderState>, choose: Chooser) -> Self {
        Self {
            session: None,
            settings,
            choose,
            asked: None,
            waiting: Vec::new(),
            messages: Messages::default(),
            details: Details::default(),
            view: View::new(graphics),
            removing: None,
        }
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn open_workspace(&mut self, folder: &Path) {
        // The old one is closed first, as it may be the same.
        self.close_workspace();
        match Workspace::open(folder) {
            Ok((workspace, notes)) => {
                for note in notes {
                    self.messages.note(note);
                }
                self.start(workspace);
            }
            Err(error) => self.messages.error(&error),
        }
    }

    /// Opens molecule files, or keeps them until there is a workspace.
    pub fn open_files(&mut self, files: Vec<PathBuf>) {
        if self.session.is_none() {
            self.waiting.extend(files);
            return;
        }
        for file in files {
            self.run(Command::Open(file));
        }
    }

    /// Carries out a command, and shows its error.
    pub fn run(&mut self, command: Command) {
        let result = match &mut self.session {
            Some(session) => session.run(command),
            None => Err(AppError::NothingOpen),
        };
        if let Err(error) = result {
            self.messages.error(&error);
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        theme::apply(ui, self.settings.white());
        self.take_answers(ui.ctx());
        let mut actions = Vec::new();
        self.top(ui, &mut actions);
        self.messages.show(ui);
        match &self.session {
            None => self.welcome(ui, &mut actions),
            Some(session) => {
                egui::Panel::left("workspace")
                    .default_size(230.0)
                    .min_size(160.0)
                    .show(ui, |ui| tree::show(ui, session, &mut actions));
                egui::Panel::right("details")
                    .default_size(290.0)
                    .min_size(240.0)
                    .show(ui, |ui| self.details.show(ui, session, &mut actions));
                let white = self.settings.white();
                egui::CentralPanel::no_frame()
                    .show(ui, |ui| self.view.show(ui, session, white, &mut actions));
            }
        }
        self.ask_to_remove(ui.ctx(), &mut actions);
        // What an action changes is shown by the next frame.
        if !actions.is_empty() {
            ui.ctx().request_repaint();
        }
        for action in actions {
            self.act(action);
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Run(command) => self.run(command),
            Action::Choose(choice) => {
                if self.asked.is_none() {
                    self.asked = Some((choice, (self.choose)(choice)));
                }
            }
            Action::OpenWorkspace(folder) => self.open_workspace(&folder),
            Action::CloseWorkspace => self.close_workspace(),
            Action::AskToRemove(id) => self.removing = Some(id),
            Action::SetWhite(white) => {
                if let Err(error) = self.settings.set_white(white) {
                    self.messages.error(&error);
                }
            }
        }
    }

    fn start(&mut self, workspace: Workspace) {
        if let Err(error) = self.settings.add_recent(workspace.folder()) {
            self.messages.error(&error);
        }
        self.session = Some(Session::new(workspace));
        let waiting = std::mem::take(&mut self.waiting);
        self.open_files(waiting);
    }

    fn close_workspace(&mut self) {
        // Saves the view and gives the lock back.
        self.session = None;
        self.removing = None;
    }

    /// Takes what has arrived from files, other threads and questions since the last frame.
    fn take_answers(&mut self, ctx: &egui::Context) {
        let answer = self
            .asked
            .as_ref()
            .map(|(choice, from)| (*choice, from.try_recv()));
        match answer {
            Some((_, Err(TryRecvError::Empty))) => {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Some((_, Err(TryRecvError::Disconnected))) => self.asked = None,
            Some((choice, Ok(paths))) => {
                self.asked = None;
                self.use_answer(choice, paths);
            }
            None => {}
        }
        let dropped = ctx.input(|input| {
            let files = input.raw.dropped_files.iter();
            files.map(|file| file.path().to_path_buf()).collect()
        });
        self.open_files(dropped);

        let Some(session) = &mut self.session else {
            return;
        };
        session.update();
        for error in session.take_errors() {
            self.messages.error(&error);
        }
        if session.is_busy().is_some() {
            ctx.request_repaint_after(Duration::from_millis(30));
        } else if session.is_unsaved() {
            ctx.request_repaint_after(Session::REST);
        }
    }

    fn use_answer(&mut self, choice: Choice, paths: Vec<PathBuf>) {
        match choice {
            Choice::Molecules => self.open_files(paths),
            // Nothing was chosen if there is no path.
            Choice::Workspace => {
                if let Some(folder) = paths.first() {
                    self.open_workspace(folder);
                }
            }
            Choice::NewWorkspace => {
                if let Some(folder) = paths.first() {
                    match Workspace::create(folder) {
                        Ok(workspace) => self.start(workspace),
                        Err(error) => self.messages.error(&error),
                    }
                }
            }
        }
    }

    fn top(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("MeTA Studio").strong().size(16.0));
                if let Some(session) = &self.session {
                    if session.workspace().read_only() {
                        ui.separator();
                        ui.label(RichText::new("Reading only").strong());
                    }
                    if let Some(name) = session.is_busy() {
                        ui.separator();
                        ui.label(format!("Reading {name}…"));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.session.is_some() && ui.button("Close workspace").clicked() {
                        actions.push(Action::CloseWorkspace);
                    }
                    let mut white = self.settings.white();
                    if ui.checkbox(&mut white, "White background").changed() {
                        actions.push(Action::SetWhite(white));
                    }
                });
            });
            ui.add_space(6.0);
        });
    }

    /// The first screen, as long as there is no workspace.
    fn welcome(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.heading("Choose a workspace");
                ui.add_space(6.0);
                ui.label("A workspace is a folder that keeps your molecules and all work on them.");
                if !self.waiting.is_empty() {
                    let names = self.waiting.iter().map(|path| file_name(path));
                    let names = names.collect::<Vec<_>>().join(", ");
                    ui.add_space(6.0);
                    ui.label(format!("Opened as soon as you have chosen one: {names}"));
                }
                ui.add_space(18.0);
                if ui.button("New workspace…").clicked() {
                    actions.push(Action::Choose(Choice::NewWorkspace));
                }
                ui.add_space(4.0);
                if ui.button("Open workspace…").clicked() {
                    actions.push(Action::Choose(Choice::Workspace));
                }
                if self.settings.recent().is_empty() {
                    return;
                }
                ui.add_space(24.0);
                ui.label(RichText::new("Used before").strong());
                ui.add_space(4.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for folder in self.settings.recent() {
                        if ui.button(folder.display().to_string()).clicked() {
                            actions.push(Action::OpenWorkspace(folder.clone()));
                        }
                    }
                });
            });
        });
    }

    fn ask_to_remove(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (Some(id), Some(session)) = (self.removing, &self.session) else {
            return;
        };
        let Ok(entry) = session.workspace().entry(id) else {
            self.removing = None;
            return;
        };
        let modal = egui::Modal::new(egui::Id::unique("remove")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(format!("Remove {}?", entry.name));
            ui.add_space(6.0);
            ui.label(format!(
                "Everything done with this molecule goes too. Its folder is kept in .removed, \
                 under the number {}, until the workspace is opened again.",
                id.number()
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let keep = ui.button("Keep it").clicked();
                let remove = ui.button(format!("Remove {}", entry.name)).clicked();
                if remove {
                    actions.push(Action::Run(Command::Remove(id)));
                }
                keep || remove
            })
            .inner
        });
        if modal.inner || modal.should_close() || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.removing = None;
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// What to say if the window cannot be opened at all.
pub fn start_error(reason: impl std::fmt::Display) -> String {
    format!(
        "MeTA Studio cannot open its window: {reason}. Update the graphics driver. On a remote \
         computer, start the program on the computer itself. The command line program works \
         without graphics."
    )
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}
