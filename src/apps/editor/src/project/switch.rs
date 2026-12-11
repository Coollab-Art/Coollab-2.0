use super::folder::{self, Manifest, Opened, Snapshot, new_id};
use super::view::{self, ProjectView};
use crate::command::CommandOutput;
use crate::document::{DerivedEntries, derive_entries};
use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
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
    /// Where what the user last saw of each project is (`view`).
    pub views_folder: PathBuf,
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
        let views_folder = self.views_folder;
        match self.switch {
            Switch::New => new(&task, self.untitled_folder).await?,
            Switch::Open(folder) => open(&task, folder, self.untitled_folder, views_folder).await?,
            Switch::Reopen(folder) => {
                let opened = open(&task, folder, self.untitled_folder.clone(), views_folder).await;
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

/// A new project, untitled: named after when it was started, so the recent
/// projects tell several apart. Its folder is created by its first change.
async fn new(task: &TaskContext, untitled_folder: PathBuf) -> Result<()> {
    let id = new_id()?;
    let started = chrono::Local::now().format("%Y-%m-%d %H.%M");
    // The id's start tells apart two started in the same minute.
    let folder = untitled_folder.join(format!(
        "Untitled {started} {}",
        id.chars().take(4).collect::<String>()
    ));
    task.main(move |editor: &mut EditorState| {
        editor.install_project(
            folder,
            true,
            Opened::new(id),
            DerivedEntries::default(),
            ProjectView::default(),
        )
    })
    .await?
}

async fn open(
    task: &TaskContext,
    folder: PathBuf,
    untitled_folder: PathBuf,
    views_folder: PathBuf,
) -> Result<()> {
    let (mut opened, entries, view) = task
        .blocking({
            let folder = folder.clone();
            move || {
                let mut opened = folder::open(&folder)?;
                let entries = derive_entries(&opened.loro)?;
                folder::upgrade_format(&folder, &mut opened)?;
                let view = view::read_view(&views_folder, &opened.id);
                Ok::<_, utils::Error>((opened, entries, view))
            }
        })
        .await??;
    // A view that does not read only loses where the preview was.
    let view = view.unwrap_or_else(|error| {
        let error = error.context("could not read where the preview was when the project closed");
        opened.warnings.push(error);
        None
    });
    let is_untitled = folder.parent() == Some(untitled_folder.as_path());
    task.main(move |editor: &mut EditorState| {
        editor.install_project(
            folder,
            is_untitled,
            opened,
            entries,
            view.unwrap_or_default(),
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
    let manifest = Manifest::new(id.clone());
    task.blocking({
        let folder = folder.clone();
        let (snapshot, from) = (saving.snapshot, saving.from.clone());
        move || {
            folder::create(&folder, &manifest, Some(&snapshot))?;
            folder::bring_assets(&from, &folder, saving.from_untitled)?;
            if saving.from_untitled {
                let _writing = utils::lock(&saving.writes);
                // An untitled project nobody changed was never written.
                utils::remove_if_exists(&from).context(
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
            saving.written,
        )
    })
    .await?
}

/// What saving the open project as another needs from the editor.
pub struct SavingAs {
    pub from: PathBuf,
    pub from_untitled: bool,
    pub id: String,
    pub snapshot: Snapshot,
    /// How many of this session's changes the snapshot holds.
    pub written: i32,
    /// The project's lock on its folder (`Project::writes`).
    pub writes: Arc<Mutex<()>>,
}
