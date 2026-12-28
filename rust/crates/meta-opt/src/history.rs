//! The steps of an optimization in a file, so that a run can be continued.
//!
//! The file is JSON Lines: a [`Header`], then one [`Step`] per line, in atomic units.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Seek, SeekFrom, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use meta_mol::{EnergyModel, Molecule};
use serde::{Deserialize, Serialize};

use crate::{OptError, OptOptions, Optimized, Progress, Step, optimize};

/// Which calculation a file belongs to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub program: String,
    pub version: String,
    /// Every setting that changes the energy, separated by "; ".
    pub model: String,
    pub symbols: Vec<String>,
    pub charge: i32,
    pub multiplicity: u32,
}

impl Header {
    pub fn new(m: &Molecule, model: &str) -> Self {
        let symbols = m.atoms().iter().map(|a| a.element.symbol().to_string());
        Self {
            program: "MeTA Studio".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            model: model.to_string(),
            symbols: symbols.collect(),
            charge: m.charge(),
            multiplicity: m.multiplicity(),
        }
    }

    /// Refuses to go on with another calculation. Another version of the program is no obstacle.
    fn check(&self, wanted: &Self) -> Result<(), OptError> {
        let difference = if self.symbols != wanted.symbols {
            "it is for other atoms".to_string()
        } else if self.charge != wanted.charge {
            format!("its charge is {}, not {}", self.charge, wanted.charge)
        } else if self.multiplicity != wanted.multiplicity {
            let (old, new) = (self.multiplicity, wanted.multiplicity);
            format!("its multiplicity is {old}, not {new}")
        } else if self.model != wanted.model {
            let (old, new) = different_parts(&self.model, &wanted.model);
            format!("it used {old}, not {new}")
        } else {
            return Ok(());
        };
        Err(OptError::Mismatch(difference))
    }
}

/// What two lists of settings do not have in common.
fn different_parts(a: &str, b: &str) -> (String, String) {
    let without = |a: &str, b: &str| {
        let parts = a
            .split("; ")
            .filter(|part| !b.split("; ").any(|p| p == *part));
        parts.collect::<Vec<_>>().join(", ")
    };
    match (without(a, b), without(b, a)) {
        (old, new) if old.is_empty() || new.is_empty() => (a.to_string(), b.to_string()),
        parts => parts,
    }
}

/// An open file of steps.
pub struct History {
    file: File,
    path: PathBuf,
}

impl History {
    /// Starts a new file. One that exists is an error.
    pub fn create(path: &Path, h: &Header) -> Result<Self, OptError> {
        let file = OpenOptions::new().write(true).create_new(true).open(path);
        let file = file.map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => failure(
                path,
                "it exists already; resume that run, or choose another name",
            ),
            _ => failure(path, e),
        })?;
        let path = path.to_path_buf();
        let mut history = Self { file, path };
        history.write(h)?;
        Ok(history)
    }

    /// Opens a file to go on with, and reads its steps.
    ///
    /// A last line without a line end was cut off when the run stopped. It is removed.
    pub fn resume(path: &Path, h: &Header) -> Result<(Self, Vec<Step>), OptError> {
        let text = std::fs::read(path).map_err(|e| failure(path, e))?;
        let end = text.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let mut lines = text[..end].split_inclusive(|&b| b == b'\n');
        let first = lines.next().unwrap_or_default();
        let found: Header = serde_json::from_slice(first)
            .map_err(|_| failure(path, "line 1 is not that of an optimization"))?;
        found.check(h)?;
        let steps = lines.enumerate().map(|(i, line)| {
            serde_json::from_slice(line)
                .map_err(|e| failure(path, format!("line {} is damaged: {e}", i + 2)))
        });
        let steps = steps.collect::<Result<Vec<Step>, _>>()?;

        // Windows does not shorten a file that was opened for appending.
        let file = OpenOptions::new().write(true).open(path);
        let mut file = file.map_err(|e| failure(path, e))?;
        file.set_len(end as u64).map_err(|e| failure(path, e))?;
        file.seek(SeekFrom::End(0)).map_err(|e| failure(path, e))?;
        let path = path.to_path_buf();
        Ok((Self { file, path }, steps))
    }

    /// Adds a step. It is on its way to the disk when this returns.
    pub fn append(&mut self, s: &Step) -> Result<(), OptError> {
        self.write(s)
    }

    fn write(&mut self, line: &impl Serialize) -> Result<(), OptError> {
        let mut text = serde_json::to_vec(line).map_err(|e| failure(&self.path, e))?;
        text.push(b'\n');
        // Unbuffered.
        let written = self.file.write_all(&text);
        written.map_err(|e| failure(&self.path, e))
    }
}

fn failure(path: &Path, message: impl ToString) -> OptError {
    OptError::File {
        path: path.display().to_string(),
        message: message.to_string(),
    }
}

/// [`optimize`] that keeps every step in a file, and with `resume` goes on from the one there.
///
/// If not even one energy could be computed, the new file is removed again.
pub fn optimize_with_history(
    m: &Molecule,
    model: &dyn EnergyModel,
    header: &Header,
    o: &OptOptions,
    path: &Path,
    resume: bool,
    watch: &mut dyn FnMut(&Progress) -> ControlFlow<String>,
) -> Result<Optimized, OptError> {
    let (mut history, earlier) = if resume {
        History::resume(path, header)?
    } else {
        (History::create(path, header)?, Vec::new())
    };
    let mut empty = !resume;
    let mut unwritten = None;
    let result = optimize(m, model, o, earlier, &mut |progress| {
        if let Err(error) = history.append(progress.step) {
            unwritten = Some(error);
            return ControlFlow::Break(String::new());
        }
        empty = false;
        watch(progress)
    });
    if empty {
        drop(history);
        // The reason for the failure matters more than a file that stays.
        let _ = std::fs::remove_file(path);
    }
    unwritten.map_or(result, Err)
}
