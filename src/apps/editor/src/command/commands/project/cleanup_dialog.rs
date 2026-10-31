use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Show what the project holds and nothing uses, with the size of its files,
/// to tick what to remove: see `project.clean_up`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CleanupDialog;

impl Command for CleanupDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        use utils::OptionExt;
        let folder = ctx
            .projects
            .current
            .as_ref()
            .internal_context("cleaning up with no project open, which availability refuses")?
            .folder()
            .to_owned();
        let files = ctx
            .document
            .assets()
            .iter()
            .map(|(id, asset)| (*id, folder.join(asset.path(*id))))
            .collect();
        let handle = ctx.tasks.spawn(task::MeasureFiles { files })?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Cleaning up a project"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match &ctx.projects.current {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "no project is open yet".to_owned(),
            },
        }
    }

    fn display_name(&self) -> String {
        "Clean up the project...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only opens the dialog.
impl StaticRisk for CleanupDialog {
    const RISK: Risk = Risk::NonDestructive;
}

#[cfg(not(target_arch = "wasm32"))]
mod task {
    use crate::command::CommandOutput;
    use crate::document::AssetId;
    use crate::editor_state::EditorState;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::Result;

    /// How big each asset's file is, off the UI thread: a network drive
    /// answers slowly.
    #[derive(Debug)]
    pub struct MeasureFiles {
        pub files: Vec<(AssetId, PathBuf)>,
    }

    impl Task for MeasureFiles {
        type Output = CommandOutput;

        fn name(&self) -> String {
            "Measure the project's files".to_owned()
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
            let sizes: BTreeMap<AssetId, u64> = task
                .blocking(move || {
                    self.files
                        .into_iter()
                        .map(|(id, path)| {
                            (
                                id,
                                std::fs::metadata(path).map_or(0, |metadata| metadata.len()),
                            )
                        })
                        .collect()
                })
                .await?;
            task.main(move |editor: &mut EditorState| editor.open_cleanup(sizes))
                .await?;
            Ok(CommandOutput::Nothing)
        }
    }
}
