use std::path::{Path, PathBuf};

use meta_mol::MolError;
use thiserror::Error;

/// What went wrong, in words for the person at the window: what happened, and what to do.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum AppError {
    #[error("cannot {action} {}: {reason}", path.display())]
    Disk {
        action: &'static str,
        path: PathBuf,
        reason: String,
    },
    #[error(
        "{} was made by a newer version of MeTA Studio (format {found}); open it with that version",
        path.display()
    )]
    TooNew { path: PathBuf, found: u64 },
    #[error("{} is not a workspace; choose another folder, or make a new workspace", .0.display())]
    NotAWorkspace(PathBuf),
    #[error("{} is not empty; choose an empty folder or a new name", .0.display())]
    NotEmpty(PathBuf),
    #[error(
        "this workspace is open for reading only, because another window has it open or its folder \
         cannot be written; close the other window and open the workspace again"
    )]
    ReadOnly,
    #[error("{file}: {error}")]
    Molecule { file: String, error: MolError },
    #[error("this molecule is no longer in the workspace")]
    NoSuchMolecule,
}

impl AppError {
    pub(crate) fn disk(
        action: &'static str,
        path: &Path,
    ) -> impl FnOnce(std::io::Error) -> Self + use<> {
        let path = path.to_path_buf();
        move |error| Self::Disk {
            action,
            path,
            reason: error.to_string(),
        }
    }
}
