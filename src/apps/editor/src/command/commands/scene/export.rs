use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{SceneFile, SceneId};
#[cfg(not(target_arch = "wasm32"))]
use crate::project::write_scene_package;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::Result;

/// Write a scene to a `.coollab-scene` file, with the scenes its nodes run
/// and the files they use: to share it, or add it to another
/// project with `scene.import`.
/// Replaces a file at `path`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub scene: SceneId,
    pub path: PathBuf,
}

impl Command for Export {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = SceneFile::of(ctx.document, self.scene, project_folder(ctx))?;
        let handle = ctx.tasks.spawn(WriteSceneFile {
            path: self.path,
            scene,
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
    scene: SceneFile,
}

impl Task for WriteSceneFile {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!(
            "Export the scene to {}",
            utils::display_filename(&self.path)
        )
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

    #[cfg(not(target_arch = "wasm32"))]
    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        write_scene_package(&self.path, &self.scene)?;
        Ok(CommandOutput::Nothing)
    }

    #[cfg(target_arch = "wasm32")]
    async fn run(self, _task: TaskContext) -> Result<CommandOutput> {
        Err(utils::unsupported_in_browser!("Exporting a scene"))
    }
}
