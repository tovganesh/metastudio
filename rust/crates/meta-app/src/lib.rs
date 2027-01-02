//! The desktop application: a workspace folder, what is selected in it, and the window.

mod error;
mod session;
pub mod window;
mod workspace;

pub use error::AppError;
pub use session::{Command, Loaded, Picking, Session};
pub use workspace::{Entry, MoleculeId, Workspace, folder_name, write_whole};
