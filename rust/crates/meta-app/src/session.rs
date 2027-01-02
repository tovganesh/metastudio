//! An open workspace with what is selected, picked, hidden and turned, and the commands that
//! change it. Buttons, Find and scripts all use these commands.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use meta_mol::Molecule;
use meta_view::{Camera, Look, Scene};

use crate::workspace::{Incoming, Reader};
use crate::{AppError, MoleculeId, Workspace};

/// Everything the user can do. Atoms count from 0.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Adds a molecule file to the workspace and selects it.
    Open(PathBuf),
    Select(MoleculeId),
    Rename(MoleculeId, String),
    Remove(MoleculeId),
    SetCharge {
        id: MoleculeId,
        charge: i32,
        multiplicity: u32,
    },
    Pick(Picking),
    /// Shows these atoms too.
    Show(Vec<usize>),
    Hide(Vec<usize>),
    ShowAll,
    SetCamera(Camera),
    /// Brings the picked atoms to the middle, as large as they fit.
    ShowPicked,
}

/// Changes of the picked atoms. Hidden atoms are left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picking {
    Only(Vec<usize>),
    Toggle(usize),
    Add(Vec<usize>),
    Clear,
    Invert,
}

/// A molecule that has been read, and how it is shown.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub id: MoleculeId,
    pub molecule: Molecule,
    /// What the user should know about it.
    pub notes: Vec<String>,
    /// In the order of picking.
    pub picked: Vec<usize>,
    pub visible: Vec<bool>,
    pub camera: Camera,
}

/// What another thread has finished.
enum Answer {
    Opened(Result<Incoming, AppError>),
    Read(MoleculeId, Box<Result<(Molecule, Vec<String>), AppError>>),
}

pub struct Session {
    workspace: Workspace,
    selected: Option<MoleculeId>,
    loaded: HashMap<MoleculeId, Loaded>,
    scene: Option<Arc<Scene>>,
    /// Counts what the user has asked to see. An opened file is selected if nothing came after it.
    latest: u64,
    /// The number and name of everything that is being read.
    reading: Vec<(u64, String)>,
    /// One thread reads the files to open, so that they keep their order.
    to_open: Sender<(u64, PathBuf)>,
    answers: Receiver<(u64, Answer)>,
    answer: Sender<(u64, Answer)>,
    errors: Vec<AppError>,
    /// When the view was changed last, if that is not saved yet.
    turned: Option<Instant>,
}

impl Session {
    /// A view is saved when it has not changed for this long.
    pub const REST: Duration = Duration::from_millis(700);

    /// Selects the first molecule.
    pub fn new(workspace: Workspace) -> Self {
        let (answer, answers) = channel();
        let (to_open, files) = channel::<(u64, PathBuf)>();
        let opened = answer.clone();
        // Ends when the session, which has the other end, is dropped.
        thread::spawn(move || {
            for (number, path) in files {
                if opened
                    .send((number, Answer::Opened(Incoming::read(&path))))
                    .is_err()
                {
                    return;
                }
            }
        });
        let mut session = Self {
            workspace,
            selected: None,
            loaded: HashMap::new(),
            scene: None,
            latest: 0,
            reading: Vec::new(),
            to_open,
            answers,
            answer,
            errors: Vec::new(),
            turned: None,
        };
        if let Some(first) = session.workspace.entries().first() {
            session.select(first.id);
        }
        session
    }

    /// Carries out a command. An error leaves everything as it was, except that a change which
    /// could not be written to the disk stays in the window and is written with the next one.
    ///
    /// Files are read in the background; their errors come from [`take_errors`](Self::take_errors).
    pub fn run(&mut self, command: Command) -> Result<(), AppError> {
        match command {
            Command::Open(path) => {
                if self.workspace.read_only() {
                    return Err(AppError::ReadOnly);
                }
                self.latest += 1;
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.reading
                    .push((self.latest, name.to_string_lossy().into_owned()));
                // The thread lives as long as the session.
                let _ = self.to_open.send((self.latest, path));
                Ok(())
            }
            Command::Select(id) => {
                self.workspace.entry(id)?;
                self.select(id);
                Ok(())
            }
            Command::Rename(id, name) => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    return Err(AppError::EmptyName);
                }
                self.workspace.change(id, |entry| entry.name = name)
            }
            Command::Remove(id) => self.remove(id),
            Command::SetCharge {
                id,
                charge,
                multiplicity,
            } => self.set_charge(id, charge, multiplicity),
            Command::Pick(picking) => {
                let loaded = self.shown()?;
                let picked = loaded.picking(picking)?;
                if picked != loaded.picked {
                    loaded.picked = picked;
                    self.make_scene();
                }
                Ok(())
            }
            Command::Show(atoms) => self.set_visible(&atoms, true),
            Command::Hide(atoms) => self.set_visible(&atoms, false),
            Command::ShowAll => {
                self.shown()?.visible.fill(true);
                self.make_scene();
                Ok(())
            }
            Command::SetCamera(camera) => {
                let loaded = self.shown()?;
                if !camera.is_usable() {
                    return Err(AppError::BadView);
                }
                if loaded.camera != camera {
                    loaded.camera = camera;
                    self.turned = Some(Instant::now());
                }
                Ok(())
            }
            Command::ShowPicked => {
                let loaded = self.shown()?;
                if loaded.picked.is_empty() {
                    return Err(AppError::NothingPicked);
                }
                let mut visible = vec![false; loaded.visible.len()];
                for &atom in &loaded.picked {
                    visible[atom] = true;
                }
                let look = Look {
                    visible: &visible,
                    picked: &[],
                };
                let camera = Camera {
                    turn: loaded.camera.turn,
                    ..Camera::fitting(&Scene::new(&loaded.molecule, &look), 1.0)
                };
                self.run(Command::SetCamera(camera))
            }
        }
    }

    /// Takes finished background work, and saves the view once it rests.
    ///
    /// Call this for every frame. Returns whether something changed.
    pub fn update(&mut self) -> bool {
        if self.turned.is_some_and(|when| when.elapsed() >= Self::REST) {
            self.save_view();
        }
        let mut changed = false;
        while let Ok((number, answer)) = self.answers.try_recv() {
            changed = true;
            self.reading.retain(|(other, _)| *other != number);
            let wanted = number == self.latest;
            match answer {
                Answer::Opened(incoming) => {
                    match incoming.and_then(|file| self.workspace.take(file)) {
                        Ok(id) if wanted => self.select(id),
                        Ok(_) => {}
                        Err(error) => self.errors.push(error),
                    }
                }
                // Something else is selected by now, or the charge was set in the meantime.
                Answer::Read(id, _)
                    if self.selected != Some(id) || self.loaded.contains_key(&id) => {}
                Answer::Read(id, result) => match *result {
                    Ok((molecule, notes)) => self.show(id, molecule, notes),
                    Err(error) => self.errors.push(error),
                },
            }
        }
        changed
    }

    /// The name of what is being read.
    pub fn is_busy(&self) -> Option<String> {
        self.reading.last().map(|(_, name)| name.clone())
    }

    /// Whether a changed view still has to be saved, by [`update`](Self::update).
    pub fn is_unsaved(&self) -> bool {
        self.turned.is_some()
    }

    /// Errors of work in the background, each given once.
    pub fn take_errors(&mut self) -> Vec<AppError> {
        std::mem::take(&mut self.errors)
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// The selected molecule, which may still have to be read.
    pub fn selected(&self) -> Option<MoleculeId> {
        self.selected
    }

    /// The selected molecule, once it has been read.
    pub fn current(&self) -> Option<&Loaded> {
        self.loaded.get(&self.selected?)
    }

    /// What is drawn of the selected molecule. A new one is made only if something in it changed.
    pub fn scene(&self) -> Option<&Arc<Scene>> {
        self.scene.as_ref()
    }

    fn shown(&mut self) -> Result<&mut Loaded, AppError> {
        self.selected
            .and_then(|id| self.loaded.get_mut(&id))
            .ok_or(AppError::NothingOpen)
    }

    fn select(&mut self, id: MoleculeId) {
        self.save_view();
        self.latest += 1;
        self.selected = Some(id);
        self.make_scene();
        if self.loaded.contains_key(&id) {
            return;
        }
        match self.workspace.reader(id) {
            Ok(reader) => self.read(reader),
            Err(error) => self.errors.push(error),
        }
    }

    fn read(&mut self, reader: Reader) {
        let (number, answer) = (self.latest, self.answer.clone());
        self.reading.push((number, reader.entry.name.clone()));
        thread::spawn(move || {
            let result = Box::new(reader.read());
            // Nobody listens any more if the session has ended.
            let _ = answer.send((number, Answer::Read(reader.entry.id, result)));
        });
    }

    fn show(&mut self, id: MoleculeId, molecule: Molecule, notes: Vec<String>) {
        self.workspace.note_formula(id, &molecule);
        let Ok(entry) = self.workspace.entry(id) else {
            return;
        };
        let visible = vec![true; molecule.atoms().len()];
        let camera = entry.camera.unwrap_or_else(|| {
            let look = Look {
                visible: &visible,
                picked: &[],
            };
            Camera::fitting(&Scene::new(&molecule, &look), 1.0)
        });
        let loaded = Loaded {
            id,
            molecule,
            notes,
            picked: Vec::new(),
            visible,
            camera,
        };
        self.loaded.insert(id, loaded);
        self.make_scene();
    }

    fn remove(&mut self, id: MoleculeId) -> Result<(), AppError> {
        let position = self.workspace.entries().iter().position(|e| e.id == id);
        self.workspace.remove(id)?;
        self.loaded.remove(&id);
        if self.selected == Some(id) {
            self.turned = None;
            let left = self.workspace.entries();
            let next = position.and_then(|k| left.get(k).or(left.last()));
            match next.map(|entry| entry.id) {
                Some(next) => self.select(next),
                None => {
                    self.latest += 1;
                    self.selected = None;
                    self.scene = None;
                }
            }
        }
        Ok(())
    }

    fn set_charge(
        &mut self,
        id: MoleculeId,
        charge: i32,
        multiplicity: u32,
    ) -> Result<(), AppError> {
        let mut reader = self.workspace.reader(id)?;
        if self.workspace.read_only() {
            return Err(AppError::ReadOnly);
        }
        reader.entry.charge = Some(charge);
        reader.entry.multiplicity = Some(multiplicity);
        let (molecule, notes) = reader.read()?;
        let saved = self.workspace.change(id, |entry| {
            entry.charge = Some(charge);
            entry.multiplicity = Some(multiplicity);
        });
        if let Some(loaded) = self.loaded.get_mut(&id) {
            (loaded.molecule, loaded.notes) = (molecule, notes);
        } else if self.selected == Some(id) {
            self.show(id, molecule, notes);
        }
        saved
    }

    fn set_visible(&mut self, atoms: &[usize], visible: bool) -> Result<(), AppError> {
        let loaded = self.shown()?;
        loaded.check(atoms)?;
        for &atom in atoms {
            loaded.visible[atom] = visible;
        }
        loaded.picked.retain(|&atom| loaded.visible[atom]);
        self.make_scene();
        Ok(())
    }

    fn make_scene(&mut self) {
        let scene = self.current().map(|loaded| {
            let mut picked = vec![false; loaded.visible.len()];
            for &atom in &loaded.picked {
                picked[atom] = true;
            }
            let look = Look {
                visible: &loaded.visible,
                picked: &picked,
            };
            Arc::new(Scene::new(&loaded.molecule, &look))
        });
        self.scene = scene;
    }

    fn save_view(&mut self) {
        if self.turned.take().is_none() || self.workspace.read_only() {
            return;
        }
        let Some((id, camera)) = self.current().map(|loaded| (loaded.id, loaded.camera)) else {
            return;
        };
        if let Err(error) = self.workspace.change(id, |e| e.camera = Some(camera)) {
            self.errors.push(error);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.save_view();
    }
}

impl Loaded {
    fn check(&self, atoms: &[usize]) -> Result<(), AppError> {
        match atoms.iter().find(|&&atom| atom >= self.visible.len()) {
            Some(&atom) => Err(AppError::NoSuchAtom {
                atom,
                count: self.visible.len(),
            }),
            None => Ok(()),
        }
    }

    /// The picked atoms after a change.
    fn picking(&self, picking: Picking) -> Result<Vec<usize>, AppError> {
        let (mut picked, more) = match picking {
            Picking::Only(atoms) => (Vec::new(), atoms),
            Picking::Add(atoms) => (self.picked.clone(), atoms),
            Picking::Clear => (Vec::new(), Vec::new()),
            Picking::Toggle(atom) if self.picked.contains(&atom) => {
                let others = self.picked.iter().copied().filter(|&other| other != atom);
                (others.collect(), Vec::new())
            }
            Picking::Toggle(atom) => (self.picked.clone(), vec![atom]),
            Picking::Invert => {
                let mut free = self.visible.clone();
                for &atom in &self.picked {
                    free[atom] = false;
                }
                let free = (0..free.len()).filter(|&atom| free[atom]);
                (Vec::new(), free.collect())
            }
        };
        self.check(&more)?;
        let mut taken = vec![false; self.visible.len()];
        for &atom in &picked {
            taken[atom] = true;
        }
        for atom in more {
            if self.visible[atom] && !taken[atom] {
                taken[atom] = true;
                picked.push(atom);
            }
        }
        Ok(picked)
    }
}
