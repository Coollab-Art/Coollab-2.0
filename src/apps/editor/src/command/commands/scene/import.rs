use super::AddExported;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{SCENE_FILE_MIGRATIONS, SceneFile};
use crate::editor_state::EditorState;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Result, user_error};

/// Add the scene a `.coollab-scene` file holds to the project: reads the
/// file, then runs `scene.add_exported` with it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub path: PathBuf,
}

impl Command for Import {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let handle = ctx.tasks.spawn(ReadSceneFile { path: self.path })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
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

/// The scene file, read off the UI thread.
#[derive(Debug)]
struct ReadSceneFile {
    path: PathBuf,
}

impl Task for ReadSceneFile {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Import the scene {}", utils::display_filename(&self.path))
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

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let scene: SceneFile = persistence::read_versioned(&self.path, SCENE_FILE_MIGRATIONS)?
            .ok_or_else(|| {
                user_error!("there is no scene file at {}", self.path.display())
                    .fix("choose another file")
            })?;
        // Through a command, so it is one undo step like any other.
        task.main(move |editor: &mut EditorState| editor.push_command(AddExported { scene }))
            .await?;
        Ok(CommandOutput::Nothing)
    }
}
