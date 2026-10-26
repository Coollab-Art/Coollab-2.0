use super::folder::{self, Manifest};
use crate::command::CommandOutput;
use crate::editor_state::EditorState;
use loro::LoroDoc;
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
    /// The one that was open last, or a new one when there is none or it
    /// can't be opened: what the editor starts with.
    Reopen(Option<PathBuf>),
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
}

impl Task for SwitchProject {
    type Output = CommandOutput;

    fn name(&self) -> String {
        match &self.switch {
            Switch::New => "Start a new project".to_owned(),
            Switch::Open(folder) | Switch::Reopen(Some(folder)) => {
                format!("Open {}", utils::display_filename(folder))
            }
            Switch::Reopen(None) => "Start a project".to_owned(),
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
            Switch::Open(folder) => open(&task, folder, self.untitled_folder).await?,
            Switch::Reopen(last) => {
                if let Some(folder) = last {
                    match open(&task, folder, self.untitled_folder.clone()).await {
                        Ok(()) => return Ok(CommandOutput::Nothing),
                        Err(error) if is_cancelled(&error) => return Err(error),
                        Err(error) => {
                            let error = error.context(
                                "could not reopen the last project, so a new one was started",
                            );
                            task.main(move |editor: &mut EditorState| {
                                editor.errors.report(error, None)
                            })
                            .await?;
                        }
                    }
                }
                new(&task, self.untitled_folder).await?;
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
        editor.install_project(folder, true, id, LoroDoc::new(), Vec::new())
    })
    .await?
}

async fn open(task: &TaskContext, folder: PathBuf, untitled_folder: PathBuf) -> Result<()> {
    let opened = task
        .blocking({
            let folder = folder.clone();
            move || folder::open(&folder)
        })
        .await??;
    let is_untitled = folder.parent() == Some(untitled_folder.as_path());
    task.main(move |editor: &mut EditorState| {
        editor.install_project(folder, is_untitled, opened.id, opened.loro, opened.warnings)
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
                folder::remove(&from).context(
                    "the project was saved, but its untitled folder could not be removed",
                )?;
            }
            Ok::<_, utils::Error>(())
        }
    })
    .await??;
    task.main(move |editor: &mut EditorState| {
        editor.saved_as(saving.from, folder, id, saving.version)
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
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).context("could not draw a random id for the project")?;
    Ok(format!("{:016x}", u64::from_le_bytes(bytes)))
}
