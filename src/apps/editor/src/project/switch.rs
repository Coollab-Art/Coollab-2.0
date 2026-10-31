use super::folder::{self, Manifest};
use crate::command::CommandOutput;
use crate::document::parse_copies;
use crate::editor_state::EditorState;
use crate::random::random_id;
use compiler_frontend::scene_library::Library;
use loro::LoroDoc;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted, is_cancelled,
};
use utils::{Result, ResultExt};

/// Which project to have open next.
#[derive(Debug)]
pub enum Switch {
    /// A new, untitled one.
    New,
    Open(PathBuf),
    /// The one that was open last, or a new one when it can't be opened.
    Reopen(PathBuf),
    /// This one, saved into a new folder. An untitled one moves there.
    SaveAs(PathBuf),
}

/// Reads or writes the folder off the UI thread, then hands the editor the
/// project.
#[derive(Debug)]
pub struct SwitchProject {
    pub switch: Switch,
    /// Where a new project goes.
    pub untitled_folder: PathBuf,
    /// Each library's folder, which the relative paths of a project's copies
    /// of its entries resolve against.
    pub library_roots: BTreeMap<Library, PathBuf>,
}

impl Task for SwitchProject {
    type Output = CommandOutput;

    fn name(&self) -> String {
        match &self.switch {
            Switch::New => "Start a new project".to_owned(),
            Switch::Open(folder) | Switch::Reopen(folder) => {
                format!("Open {}", utils::display_filename(folder))
            }
            Switch::SaveAs(folder) => format!("Save as {}", utils::display_filename(folder)),
        }
    }

    /// The user waits for the project to show.
    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    /// Nothing is lost: the project open until then is saved.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        match self.switch {
            Switch::New => new(&task, self.untitled_folder).await?,
            Switch::Open(folder) => {
                open(&task, folder, self.untitled_folder, self.library_roots).await?
            }
            Switch::Reopen(folder) => {
                let opened = open(
                    &task,
                    folder,
                    self.untitled_folder.clone(),
                    self.library_roots,
                )
                .await;
                match opened {
                    Ok(()) => {}
                    Err(error) if is_cancelled(&error) => return Err(error),
                    Err(error) => {
                        let error = error
                            .context("could not reopen the last project, so a new one was started");
                        task.main(move |editor: &mut EditorState| {
                            editor.errors.report(error, None)
                        })
                        .await?;
                        new(&task, self.untitled_folder).await?;
                    }
                }
            }
            Switch::SaveAs(folder) => save_as(&task, folder).await?,
        }
        Ok(CommandOutput::Nothing)
    }
}

async fn new(task: &TaskContext, untitled_folder: PathBuf) -> Result<()> {
    let id = new_id()?;
    let folder = untitled_folder.join(format!("untitled-{id}"));
    let manifest = Manifest { id: id.clone() };
    task.blocking({
        let folder = folder.clone();
        move || folder::create(&folder, &manifest, None)
    })
    .await??;
    task.main(move |editor: &mut EditorState| {
        editor.install_project(
            folder,
            true,
            id,
            LoroDoc::new(),
            BTreeMap::new(),
            Vec::new(),
        )
    })
    .await?
}

async fn open(
    task: &TaskContext,
    folder: PathBuf,
    untitled_folder: PathBuf,
    library_roots: BTreeMap<Library, PathBuf>,
) -> Result<()> {
    let (opened, definitions) = task
        .blocking({
            let folder = folder.clone();
            move || {
                let opened = folder::open(&folder)?;
                let definitions = parse_copies(&opened.loro, &library_roots)?;
                Ok::<_, utils::Error>((opened, definitions))
            }
        })
        .await??;
    let is_untitled = folder.parent() == Some(untitled_folder.as_path());
    task.main(move |editor: &mut EditorState| {
        editor.install_project(
            folder,
            is_untitled,
            opened.id,
            opened.loro,
            definitions,
            opened.warnings,
        )
    })
    .await?
}

async fn save_as(task: &TaskContext, folder: PathBuf) -> Result<()> {
    let saving = task
        .main(|editor: &mut EditorState| editor.prepare_save_as())
        .await??;
    // A copy is a project of its own; a project that only had no name yet
    // keeps being the same one.
    let id = if saving.from_untitled {
        saving.id.clone()
    } else {
        new_id()?
    };
    let manifest = Manifest { id: id.clone() };
    task.blocking({
        let folder = folder.clone();
        let (snapshot, from) = (saving.snapshot, saving.from.clone());
        move || {
            folder::create(&folder, &manifest, Some(&snapshot))?;
            if saving.from_untitled {
                utils::remove_path(&from).context(
                    "the project was saved, but its untitled folder could not be removed",
                )?;
            }
            Ok::<_, utils::Error>(())
        }
    })
    .await??;
    task.main(move |editor: &mut EditorState| {
        editor.saved_as(
            saving.from_untitled.then_some(saving.from),
            folder,
            id,
            saving.version,
        )
    })
    .await?
}

/// What saving the open project as another needs from the editor.
pub struct SavingAs {
    pub from: PathBuf,
    pub from_untitled: bool,
    pub id: String,
    pub snapshot: Vec<u8>,
    pub version: loro::VersionVector,
}

fn new_id() -> Result<String> {
    random_id().context("could not draw a random id for the project")
}
