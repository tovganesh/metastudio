//! What is the same for all workspaces: the background, and which workspaces were used.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{AppError, write_whole};

const MOST_RECENT: usize = 10;

/// Changes are written at once.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    white: bool,
    /// The last one used comes first.
    recent: Vec<PathBuf>,
    #[serde(skip)]
    path: PathBuf,
}

impl Settings {
    /// Settings that are missing or damaged are the usual ones.
    pub fn read(path: &Path) -> Self {
        let text = std::fs::read(path).unwrap_or_default();
        let settings = serde_json::from_slice::<Self>(&text).unwrap_or_default();
        Self {
            path: path.to_path_buf(),
            ..settings
        }
    }

    /// Where the system keeps the settings of programs.
    pub fn usual_path() -> PathBuf {
        let variable = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let home = || PathBuf::from(variable("HOME").unwrap_or_default());
        let folder = if let Some(folder) = variable("METASTUDIO_SETTINGS") {
            PathBuf::from(folder)
        } else if cfg!(windows) {
            PathBuf::from(variable("APPDATA").unwrap_or_default()).join("MeTA Studio")
        } else if cfg!(target_os = "macos") {
            home().join("Library/Application Support/MeTA Studio")
        } else {
            variable("XDG_CONFIG_HOME")
                .map_or_else(|| home().join(".config"), PathBuf::from)
                .join("metastudio")
        };
        folder.join("settings.json")
    }

    /// Whether the background is white instead of dark.
    pub fn white(&self) -> bool {
        self.white
    }

    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    pub fn set_white(&mut self, white: bool) -> Result<(), AppError> {
        self.white = white;
        self.save()
    }

    pub fn add_recent(&mut self, folder: &Path) -> Result<(), AppError> {
        // A relative path would mean something else the next time.
        let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
        self.recent.retain(|other| *other != folder);
        self.recent.insert(0, folder);
        self.recent.truncate(MOST_RECENT);
        self.save()
    }

    fn save(&self) -> Result<(), AppError> {
        let folder = self.path.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(folder)
            .and_then(|()| Ok(serde_json::to_vec_pretty(self)?))
            .and_then(|text| write_whole(&self.path, &text))
            .map_err(AppError::disk("write", &self.path))
    }
}
