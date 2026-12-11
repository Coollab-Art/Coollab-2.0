use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AssetFile, AssetId, Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::Path;
use utils::Result;

/// Remove scenes and assets from the project - what `project.cleanup_dialog`
/// offers, those nothing uses - and move the files the project stores for
/// those assets to the recycle bin. A linked file is the user's and stays.
/// Undo brings the scenes and assets back, not the files: those come back
/// from the recycle bin.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CleanUp {
    pub scenes: Vec<SceneId>,
    pub assets: Vec<AssetId>,
}

impl Command for CleanUp {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let folder = project_folder(ctx).map(Path::to_owned);
        let mut files = Vec::new();
        for scene in self.scenes {
            ctx.apply(Edit::RemoveScene(scene))?;
        }
        for id in self.assets {
            if let (Some(asset), Some(folder)) = (ctx.document.asset(id), &folder)
                && matches!(asset.file, AssetFile::Stored { .. })
            {
                files.push(asset.path_in(folder, id));
            }
            ctx.apply(Edit::RemoveAsset(id))?;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !files.is_empty() {
            ctx.tasks.spawn(task::TrashFiles { files })?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let Some(scene) = self
            .scenes
            .iter()
            .find(|scene| !ctx.document.contains_scene(**scene))
        {
            return Availability::unavailable(format!("scene {scene} is no longer in the project"));
        }
        // A UiNode of a scene removed with them places nothing once removed.
        let still_placing = (ctx.document.nodes_placing(&self.scenes).into_iter()).find(|node| {
            (ctx.document.scene_of(*node)).is_none_or(|scene| !self.scenes.contains(&scene))
        });
        if let Some(node) = still_placing {
            return Availability::unavailable(format!(
                "node {node} still places one of the scenes: delete it first"
            ));
        }
        match self
            .assets
            .iter()
            .find(|asset| ctx.document.asset(**asset).is_none())
        {
            Some(asset) => {
                Availability::unavailable(format!("asset {asset} is no longer in the project"))
            }
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Clean up the project".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The files go to the recycle bin, which undo does not bring back.
impl StaticRisk for CleanUp {
    const RISK: Risk = Risk::Destructive;
}

#[cfg(not(target_arch = "wasm32"))]
mod task {
    use std::path::PathBuf;
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::{Error, Result, ResultExt};

    /// Off the UI thread, as everything touching files.
    #[derive(Debug)]
    pub struct TrashFiles {
        pub files: Vec<PathBuf>,
    }

    impl Task for TrashFiles {
        type Output = ();

        fn name(&self) -> String {
            "Move the unused files to the recycle bin or trash".to_owned()
        }

        fn family(&self) -> Family {
            Family::Background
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
            OnQuit::Finish
        }

        fn user_cancel(&self) -> UserCancel {
            UserCancel::Allowed
        }

        fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
            None
        }

        async fn run(self, task: TaskContext) -> Result<()> {
            task.blocking(move || {
                let errors: Vec<Error> = self
                    .files
                    .iter()
                    // Already gone: nothing to throw away.
                    .filter(|file| file.exists())
                    .filter_map(|file| {
                        trash::delete(file)
                            .with_context(|| {
                                format!("could not move '{}' to the recycle bin", file.display())
                            })
                            .err()
                    })
                    .collect();
                match Error::merged("some unused files are still in the project", errors) {
                    Some(error) => {
                        Err(error.fix("delete them by hand, from the project's assets folder"))
                    }
                    None => Ok(()),
                }
            })
            .await?
        }
    }
}
