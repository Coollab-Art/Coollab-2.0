//! Where the editor keeps what it remembers between runs, named by whom it
//! belongs to rather than by the operating system's names for the folders.

use std::path::{Path, PathBuf};
use utils::{OptionExt, Result, user_error};

#[derive(Clone, Debug)]
pub struct Directories {
    /// Follows the person from machine to machine - roaming on Windows: their
    /// settings, the debug options.
    pub user: PathBuf,
    /// This computer only: its own settings (its id among them), the recent
    /// projects, the untitled projects (`projects/`), the logs.
    pub machine: PathBuf,
    /// The user's library: the scene files they add, read next to the ones we
    /// ship. In their documents, where they can find it and put it in a
    /// shared folder (`212-Settings Files and App Folders.md`).
    pub library: PathBuf,
    // TODO(Serialization) a `cache` folder (`cache_dir`), with its first
    // user: compiled shaders, thumbnails.
}

impl Directories {
    /// A debug build keeps everything in the repository (`user-data/`,
    /// gitignored), so what is switched on while developing never reaches an
    /// installed Coollab, and two checkouts do not share it.
    pub fn of_this_build() -> Result<Self> {
        if cfg!(debug_assertions) {
            // `src/apps/editor` -> the repository root.
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(3)
                .internal_context("the editor crate is not three folders deep in the repository")?;
            return Ok(Self::in_folder(&root.join("user-data")));
        }
        let app = |directory: Option<PathBuf>, what: &str| {
            directory
                .map(|directory| directory.join(editor_session::APP_FOLDER_NAME))
                .ok_or_else(|| {
                    user_error!("no {what} directory to keep Coollab's files in")
                        .fix("set the HOME environment variable")
                })
        };
        Ok(Self {
            user: app(dirs::config_dir(), "user configuration")?,
            // Linux has a place for state that stays on the machine; elsewhere
            // the local (never roaming) application data is it.
            machine: app(
                dirs::state_dir().or_else(dirs::data_local_dir),
                "local application data",
            )?,
            library: dirs::document_dir()
                .map(|documents| documents.join("Coollab").join("Library"))
                .ok_or_else(|| {
                    user_error!("no documents folder to keep the user's library in")
                        .fix("set the HOME environment variable")
                })?,
        })
    }

    /// The folders side by side in `root`: a debug build's, and a test's.
    pub fn in_folder(root: &Path) -> Self {
        Self {
            user: root.join("user"),
            machine: root.join("machine"),
            library: root.join("library"),
        }
    }

    pub fn logs(&self) -> PathBuf {
        self.machine.join("logs")
    }
}
