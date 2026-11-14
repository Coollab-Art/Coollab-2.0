use super::AddExported;
use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::editor_state::EditorState;
#[cfg(not(target_arch = "wasm32"))]
use crate::project::read_scene_package;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{OptionExt, Result};

/// Add the scene a `.coollab-scene` file holds to the project: reads the
/// file, then runs `scene.add_exported` with it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub path: PathBuf,
}

impl Command for Import {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let project_folder = project_folder(ctx)
            .internal_context("importing a scene with no project open, which availability refuses")?
            .to_owned();
        let handle = ctx.tasks.spawn(ReadSceneFile {
            path: self.path,
            project_folder,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match project_folder(ctx) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "no project is open yet".to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Import the scene {}", utils::display_filename(&self.path))
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only reads: the scene is added by `scene.add_exported`, undoable.
impl StaticRisk for Import {
    const RISK: Risk = Risk::NonDestructive;
}

/// The scene file, read off the UI thread, its files unpacked into the
/// project.
#[derive(Debug)]
struct ReadSceneFile {
    path: PathBuf,
    project_folder: PathBuf,
}

impl Task for ReadSceneFile {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Import the scene {}", utils::display_filename(&self.path))
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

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

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    #[cfg(target_arch = "wasm32")]
    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        Err(utils::unsupported_in_browser!("Importing a scene"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let scene = read_scene_package(&self.path, &self.project_folder)?;
        // Through a command, so it is one undo step like any other.
        task.main(move |editor: &mut EditorState| editor.push_command(AddExported { scene }))
            .await?;
        Ok(CommandOutput::Nothing)
    }
}
