//! Questions for files and folders, in the system's own window.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

/// What the user is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Molecules,
    Workspace,
    NewWorkspace,
}

/// Asks the user. The answer comes later, and is empty if nothing was chosen.
pub type Chooser = Box<dyn Fn(Choice) -> Receiver<Vec<PathBuf>>>;

/// Asks in the system's own window, without stopping ours.
pub fn system_chooser() -> Chooser {
    Box::new(|choice| {
        let (sender, receiver) = channel();
        let dialog = rfd::AsyncFileDialog::new();
        // macOS wants the question to be made on this thread; only the waiting is done elsewhere.
        match choice {
            Choice::Molecules => {
                let files = dialog
                    .set_title("Open molecules")
                    .add_filter("Molecules (XYZ, SDF, MOL)", &["xyz", "sdf", "mol"])
                    .pick_files();
                thread::spawn(move || {
                    let files = pollster::block_on(files).unwrap_or_default();
                    let paths = files.iter().map(|file| file.path().to_path_buf());
                    // The window may have been closed.
                    let _ = sender.send(paths.collect());
                });
            }
            Choice::Workspace | Choice::NewWorkspace => {
                let title = match choice {
                    Choice::NewWorkspace => "Choose an empty folder for the new workspace",
                    _ => "Open a workspace folder",
                };
                let folder = dialog.set_title(title).pick_folder();
                thread::spawn(move || {
                    let folder = pollster::block_on(folder);
                    let path = folder.iter().map(|folder| folder.path().to_path_buf());
                    let _ = sender.send(path.collect());
                });
            }
        }
        receiver
    })
}
