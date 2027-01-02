//! The folder that keeps the molecules of a piece of work.
//!
//! Each molecule has a folder of its own with the file as it was opened. `workspace.json` holds
//! the order, the names and what was typed in.

use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

use meta_mol::{MolError, Molecule, read_file};
use meta_view::Camera;
use serde::{Deserialize, Serialize};

use crate::AppError;

const FORMAT: u64 = 1;
const LIST: &str = "workspace.json";
const LOCK: &str = ".lock";
/// Removed molecules are kept here until the workspace is opened again.
const REMOVED: &str = ".removed";
/// Folders with a meaning of their own.
const RESERVED: [&str; 2] = ["files", "scripts"];
/// Names of devices, which Windows does not allow for files.
const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];
/// The ends of names of files that hold a molecule.
const KINDS: [&str; 3] = ["sdf", "mol", "xyz"];

/// Names a molecule for good: a number is never used again within a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MoleculeId(u32);

impl MoleculeId {
    pub fn number(self) -> u32 {
        self.0
    }
}

/// A molecule of the workspace, without its atoms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: MoleculeId,
    pub name: String,
    /// Such as C47H51NO14; empty if the file has not been read yet.
    #[serde(default)]
    pub formula: String,
    /// Within the workspace.
    pub folder: String,
    /// Within `folder`.
    pub file: String,
    /// Replaces the charge in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge: Option<i32>,
    /// Without it, the lowest one that is possible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiplicity: Option<u32>,
    /// The molecule this one was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<MoleculeId>,
    /// From where it was last seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<Camera>,
}

#[derive(Debug, Serialize, Deserialize)]
struct List {
    format: u64,
    /// The number of the next molecule.
    next: u32,
    molecules: Vec<Entry>,
}

/// An open workspace. Changes are written at once.
#[derive(Debug)]
pub struct Workspace {
    folder: PathBuf,
    list: List,
    /// Held as long as this window may write. The system drops it, however the program ends.
    lock: Option<File>,
}

impl Workspace {
    /// Makes a workspace of a new or empty folder.
    pub fn create(folder: &Path) -> Result<Self, AppError> {
        fs::create_dir_all(folder).map_err(AppError::disk("make", folder))?;
        let mut content = fs::read_dir(folder).map_err(AppError::disk("read", folder))?;
        if content.next().is_some() {
            return Err(AppError::NotEmpty(folder.to_path_buf()));
        }
        let workspace = Self {
            folder: folder.to_path_buf(),
            list: List::default(),
            lock: lock(folder),
        };
        if workspace.lock.is_none() {
            return Err(AppError::ReadOnly);
        }
        workspace.save()?;
        Ok(workspace)
    }

    /// Opens a workspace, and says what the user should know about its state.
    ///
    /// A lost or damaged list is made anew from the folders.
    pub fn open(folder: &Path) -> Result<(Self, Vec<String>), AppError> {
        let found = molecule_folders(folder);
        let is_workspace = folder.join(LIST).exists() || folder.join(LOCK).exists();
        if !is_workspace && found.is_empty() {
            return Err(AppError::NotAWorkspace(folder.to_path_buf()));
        }
        // Before the lock, as nothing may be changed in a newer workspace.
        read_list(folder)?;
        let lock = lock(folder);
        // Again, because another window may have written until now.
        let read = read_list(folder)?;

        let mut messages = Vec::new();
        if lock.is_none() {
            messages.push(format!(
                "Nothing can be changed here: {}.",
                AppError::ReadOnly
            ));
        } else {
            empty_removed(folder, &mut messages);
        }
        let whole = matches!(read, Read::Whole(_));
        let mut workspace = Self {
            folder: folder.to_path_buf(),
            list: List::default(),
            lock,
        };
        match read {
            Read::Whole(list) => workspace.list = list,
            Read::Damaged if !workspace.read_only() => {
                let kept = workspace.keep_damaged()?;
                messages.push(format!(
                    "The list of this workspace was damaged and has been made anew from its \
                     folders. {} The damaged list is kept as {kept}.",
                    WHAT_IS_LOST
                ));
            }
            Read::Damaged | Read::Missing if found.is_empty() => {}
            Read::Damaged | Read::Missing => messages.push(format!(
                "The list of this workspace was missing and has been made anew from its folders. \
                 {WHAT_IS_LOST}"
            )),
        }
        let back = workspace.take_in(found);
        if whole && !back.is_empty() {
            messages.push(format!(
                "Found in the folder of this workspace but not in its list, and added: {}.",
                back.join(", ")
            ));
        }
        if !workspace.read_only() && (!whole || !back.is_empty()) {
            workspace.save()?;
        }
        Ok((workspace, messages))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether another window has the workspace open, or its folder cannot be written.
    pub fn read_only(&self) -> bool {
        self.lock.is_none()
    }

    /// The molecules, in the order in which they are shown.
    pub fn entries(&self) -> &[Entry] {
        &self.list.molecules
    }

    pub fn entry(&self, id: MoleculeId) -> Result<&Entry, AppError> {
        let entry = self.list.molecules.iter().find(|e| e.id == id);
        entry.ok_or(AppError::NoSuchMolecule)
    }

    /// Copies a molecule file into the workspace, if it can be read.
    pub fn add(&mut self, file: &Path) -> Result<MoleculeId, AppError> {
        self.check_writable()?;
        self.take(Incoming::read(file)?)
    }

    /// Writes a file that has been read into the workspace.
    pub(crate) fn take(&mut self, file: Incoming) -> Result<MoleculeId, AppError> {
        self.check_writable()?;
        let Incoming {
            stem,
            formula,
            kind,
            content,
        } = file;
        let inside = format!("molecule.{kind}");

        let (folder, path) = self.new_folder(&stem)?;
        let id = MoleculeId(self.list.next);
        let entry = Entry {
            id,
            name: self.free_name(&stem),
            formula,
            folder,
            file: inside.clone(),
            charge: None,
            multiplicity: None,
            origin: None,
            camera: None,
        };
        let copy = path.join(inside);
        let written = write_whole(&copy, &content).map_err(AppError::disk("write", &copy));
        self.list.molecules.push(entry);
        self.list.next += 1;
        if let Err(error) = written.and_then(|()| self.save()) {
            self.list.molecules.pop();
            // Made above, so it holds nothing else. If this fails too, the first error matters.
            let _ = fs::remove_dir_all(&path);
            return Err(error);
        }
        Ok(id)
    }

    /// Changes what the list says about a molecule.
    ///
    /// If the list cannot be written, the change stays in memory and is written with the next.
    pub fn change(
        &mut self,
        id: MoleculeId,
        change: impl FnOnce(&mut Entry),
    ) -> Result<(), AppError> {
        self.check_writable()?;
        let index = self.index(id)?;
        change(&mut self.list.molecules[index]);
        self.save()
    }

    /// Takes a molecule off the list. Its folder is kept until the workspace is opened again.
    pub fn remove(&mut self, id: MoleculeId) -> Result<(), AppError> {
        self.check_writable()?;
        let index = self.index(id)?;
        let entry = self.list.molecules.remove(index);
        if let Err(error) = self.save() {
            self.list.molecules.insert(index, entry);
            return Err(error);
        }
        let from = self.folder.join(&entry.folder);
        let removed = self.folder.join(REMOVED);
        let moved = fs::create_dir_all(&removed)
            .and_then(|()| fs::rename(&from, removed.join(id.0.to_string())));
        match moved {
            Err(error) if from.exists() => {
                self.list.molecules.insert(index, entry);
                self.save()?;
                Err(AppError::disk("remove", &from)(error))
            }
            // A folder that was gone already leaves nothing to keep.
            _ => Ok(()),
        }
    }

    /// Reads a molecule, and says what the user should know about it.
    pub fn molecule(&self, id: MoleculeId) -> Result<(Molecule, Vec<String>), AppError> {
        self.reader(id)?.read()
    }

    /// Notes the formula of a molecule whose folder was found without an entry.
    ///
    /// It is written with the next change, as it can be found again.
    pub(crate) fn note_formula(&mut self, id: MoleculeId, molecule: &Molecule) {
        if let Ok(index) = self.index(id)
            && self.list.molecules[index].formula.is_empty()
        {
            self.list.molecules[index].formula = molecule.formula();
        }
    }

    /// What another thread needs to read a molecule.
    pub(crate) fn reader(&self, id: MoleculeId) -> Result<Reader, AppError> {
        let entry = self.entry(id)?.clone();
        let path = self.folder.join(&entry.folder).join(&entry.file);
        Ok(Reader { entry, path })
    }

    fn index(&self, id: MoleculeId) -> Result<usize, AppError> {
        let index = self.list.molecules.iter().position(|e| e.id == id);
        index.ok_or(AppError::NoSuchMolecule)
    }

    fn check_writable(&self) -> Result<(), AppError> {
        if self.read_only() {
            return Err(AppError::ReadOnly);
        }
        Ok(())
    }

    fn save(&self) -> Result<(), AppError> {
        let path = self.folder.join(LIST);
        serde_json::to_vec_pretty(&self.list)
            .map_err(std::io::Error::from)
            .and_then(|text| write_whole(&path, &text))
            .map_err(AppError::disk("write", &path))
    }

    /// Makes a folder for a molecule. Returns its name and path.
    fn new_folder(&self, name: &str) -> Result<(String, PathBuf), AppError> {
        for folder in numbered(&folder_name(name)) {
            let path = self.folder.join(&folder);
            match fs::create_dir(&path) {
                Ok(()) => return Ok((folder, path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(AppError::disk("make", &path)(error)),
            }
        }
        unreachable!("there is always a higher number")
    }

    fn free_name(&self, name: &str) -> String {
        let taken = |name: &String| self.list.molecules.iter().any(|e| &e.name == name);
        let mut names = numbered(name).skip_while(taken);
        names.next().unwrap_or_default()
    }

    /// Adds the folders that the list does not have. Returns their names.
    fn take_in(&mut self, found: Vec<(String, String)>) -> Vec<String> {
        let mut added = Vec::new();
        for (folder, file) in found {
            if self.list.molecules.iter().any(|e| e.folder == folder) {
                continue;
            }
            self.list.molecules.push(Entry {
                id: MoleculeId(self.list.next),
                name: self.free_name(&folder),
                formula: String::new(),
                folder: folder.clone(),
                file,
                charge: None,
                multiplicity: None,
                origin: None,
                camera: None,
            });
            self.list.next += 1;
            added.push(folder);
        }
        added
    }

    /// Renames the damaged list. Returns its new name.
    fn keep_damaged(&self) -> Result<String, AppError> {
        let path = self.folder.join(LIST);
        let mut names = numbered(&format!("{LIST}.damaged"));
        let free = names.find(|name| !self.folder.join(name).exists());
        let name = free.unwrap_or_default();
        fs::rename(&path, self.folder.join(&name)).map_err(AppError::disk("rename", &path))?;
        Ok(name)
    }
}

const WHAT_IS_LOST: &str = "All molecules are there. Names, charges and measurements that were \
                            typed in are missing.";

impl Default for List {
    fn default() -> Self {
        Self {
            format: FORMAT,
            next: 1,
            molecules: Vec::new(),
        }
    }
}

impl List {
    /// Whether the list can have been written by this program.
    fn is_sound(&self) -> bool {
        let plain = |name: &str| {
            !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
        };
        self.molecules.iter().enumerate().all(|(k, entry)| {
            let earlier = &self.molecules[..k];
            plain(&entry.folder)
                && plain(&entry.file)
                && entry.id.0 < self.next
                && !earlier
                    .iter()
                    .any(|e| e.id == entry.id || e.folder == entry.folder)
        })
    }
}

enum Read {
    Whole(List),
    Damaged,
    Missing,
}

fn read_list(folder: &Path) -> Result<Read, AppError> {
    #[derive(Deserialize)]
    struct Head {
        format: u64,
    }
    let path = folder.join(LIST);
    let text = match fs::read(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Read::Missing),
        Err(error) => return Err(AppError::disk("read", &path)(error)),
    };
    if let Ok(Head { format: found }) = serde_json::from_slice(&text)
        && found > FORMAT
    {
        let path = folder.to_path_buf();
        return Err(AppError::TooNew { path, found });
    }
    Ok(match serde_json::from_slice::<List>(&text) {
        Ok(mut list) if list.is_sound() => {
            for entry in &mut list.molecules {
                entry.camera = entry.camera.filter(Camera::is_usable);
            }
            Read::Whole(list)
        }
        _ => Read::Damaged,
    })
}

/// Folders that hold a molecule, and the name of its file, in the order of their names.
fn molecule_folders(workspace: &Path) -> Vec<(String, String)> {
    let Ok(content) = fs::read_dir(workspace) else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = content
        .flatten()
        .filter_map(|folder| {
            let name = folder.file_name().into_string().ok()?;
            let file = KINDS
                .map(|kind| format!("molecule.{kind}"))
                .into_iter()
                .find(|file| folder.path().join(file).is_file())?;
            (!name.starts_with('.')).then_some((name, file))
        })
        .collect();
    found.sort();
    found
}

/// The lock, unless another window has it or the folder cannot be written.
fn lock(folder: &Path) -> Option<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(LOCK))
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(TryLockError::WouldBlock | TryLockError::Error(_)) => None,
    }
}

fn empty_removed(folder: &Path, messages: &mut Vec<String>) {
    let removed = folder.join(REMOVED);
    if removed.exists()
        && let Err(error) = fs::remove_dir_all(&removed)
    {
        let error = AppError::disk("empty", &removed)(error);
        messages.push(format!("Removed molecules still take space: {error}."));
    }
}

/// `name`, `name-2`, `name-3` and so on.
fn numbered(name: &str) -> impl Iterator<Item = String> + use<> {
    let name = name.to_string();
    (1_u32..).map(move |k| match k {
        1 => name.clone(),
        k => format!("{name}-{k}"),
    })
}

/// A name for a molecule's folder that Windows, macOS and Linux all allow.
#[doc(hidden)]
pub fn folder_name(name: &str) -> String {
    let allowed = |c: char| match c {
        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
        c if c.is_control() => '-',
        c => c,
    };
    // 60 letters of at most four bytes stay below every limit.
    let name: String = name.to_lowercase().chars().map(allowed).take(60).collect();
    let name = name
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "molecule".to_string();
    }
    let first = name.split('.').next().unwrap_or_default().trim_end();
    let numbered_device = ["com", "lpt"].iter().any(|device| {
        let rest = first.strip_prefix(device).map(|rest| rest.chars().count());
        rest == Some(1)
    });
    if numbered_device || DEVICES.contains(&first) {
        return format!("{}-", name.replace('.', "-"));
    }
    if RESERVED.contains(&name) {
        return format!("{name}-");
    }
    name.to_string()
}

/// Writes a file so that it is either the old one or the new one, also if the program ends.
pub fn write_whole(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(".new");
    let mut file = File::create(&temporary)?;
    file.write_all(content)?;
    // Without this, a power cut could leave the new name with nothing in it.
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

/// A file that holds a molecule and is to be added to the workspace.
pub(crate) struct Incoming {
    /// Its name without the end.
    stem: String,
    /// The end of its name.
    formula: String,
    kind: String,
    content: Vec<u8>,
}

impl Incoming {
    pub fn read(file: &Path) -> Result<Self, AppError> {
        let molecule = read_molecule(file, None, None).map_err(|error| AppError::Molecule {
            file: file_name(file),
            error,
        })?;
        let text = |part: Option<&std::ffi::OsStr>| {
            part.unwrap_or_default().to_string_lossy().into_owned()
        };
        Ok(Self {
            stem: text(file.file_stem()),
            formula: molecule.formula(),
            kind: text(file.extension()).to_lowercase(),
            content: fs::read(file).map_err(AppError::disk("read", file))?,
        })
    }
}

/// One molecule of the list and where its file is.
pub(crate) struct Reader {
    pub entry: Entry,
    path: PathBuf,
}

impl Reader {
    pub fn read(&self) -> Result<(Molecule, Vec<String>), AppError> {
        let entry = &self.entry;
        let molecule = read_molecule(&self.path, entry.charge, entry.multiplicity);
        let molecule = molecule.map_err(|error| AppError::Molecule {
            file: entry.name.clone(),
            error,
        })?;
        let mut notes = Vec::new();
        if entry.multiplicity.is_none() && molecule.multiplicity() > 1 {
            notes.push(format!(
                "With charge {} the number of electrons is odd, so this is taken as a radical \
                 with multiplicity {}. If it is an ion, set its charge.",
                molecule.charge(),
                molecule.multiplicity()
            ));
        }
        let (molecule, unclear) = molecule.with_likely_connectivity();
        if let Some(reason) = unclear {
            notes.push(format!("Which atoms are charged is unclear: {reason}."));
        }
        Ok((molecule, notes))
    }
}

/// Reads a file. Without a multiplicity, the lowest possible one is taken.
fn read_molecule(
    path: &Path,
    charge: Option<i32>,
    multiplicity: Option<u32>,
) -> Result<Molecule, MolError> {
    match read_file(path, charge, multiplicity.unwrap_or(1)) {
        Err(MolError::BadMultiplicity { .. }) if multiplicity.is_none() => {
            read_file(path, charge, 2)
        }
        result => result,
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}
