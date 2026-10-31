use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{SCENE_FILE_MIGRATIONS, SceneFile, SceneId};
use crate::files;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Write a scene to a `.coollab-scene` file, with the library copies its
/// nodes run: to share it, or add it to another project with `scene.import`.
/// Replaces a file at `path`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub scene: SceneId,
    pub path: PathBuf,
}

impl Command for Export {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let file = SceneFile::of(ctx.document, self.scene, project_folder(ctx))?;
        let bytes = persistence::encode_versioned(SCENE_FILE_MIGRATIONS, &file)?;
        let handle = ctx.tasks.spawn(WriteSceneFile {
            path: self.path,
            bytes,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_scene(ctx, self.scene)
    }

    fn display_name(&self) -> String {
        "Export the scene".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Export {
    const RISK: Risk = Risk::Destructive;
}

/// The scene file, written off the UI thread.
#[derive(Debug)]
struct WriteSceneFile {
    path: PathBuf,
    bytes: Vec<u8>,
}

impl Task for WriteSceneFile {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!(
            "Export the scene to {}",
            utils::display_filename(&self.path)
        )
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

    /// The file asked for, half written otherwise.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Finish
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        files::write_file(&self.path, &self.bytes)?;
        Ok(CommandOutput::Nothing)
    }
}
