use super::table_of;
use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::{AssetFile, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Make the cells of a table read from a CSV file - one imported - editable
/// in the project: its rows are read off the UI thread, then held in the
/// project (`table.made_editable`, one undo step). The file it came from
/// still offers its updates, which replace the edits.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeEditable {
    pub scene: SceneId,
}

impl Command for MakeEditable {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (table, asset) = table_of(ctx.document, self.scene)
            .map_err(|reason| utils::internal_error!("{reason}"))?;
        let folder =
            project_folder(ctx).internal_context("reading a table's rows with no project open")?;
        let handle = ctx.tasks.spawn(task::ReadRows {
            scene: self.scene,
            path: folder.join(asset.path(table.rows)),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!(
            "Editing a table read from a file"
        ))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match table_of(ctx.document, self.scene) {
            Ok((_, asset)) if matches!(asset.file, AssetFile::Authored { .. }) => {
                Availability::Unavailable {
                    reason: format!("the rows of table {} are editable already", self.scene),
                }
            }
            Ok(_) => Availability::Available,
            Err(reason) => Availability::Unavailable { reason },
        }
    }

    fn display_name(&self) -> String {
        "Make a table editable".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only reads: the change is `table.made_editable`'s, undoable.
impl StaticRisk for MakeEditable {
    const RISK: Risk = Risk::NonDestructive;
}

#[cfg(not(target_arch = "wasm32"))]
mod task {
    use super::super::MadeEditable;
    use crate::command::CommandOutput;
    use crate::document::SceneId;
    use crate::editor_state::EditorState;
    use std::path::PathBuf;
    use std::time::Duration;
    use table::CsvCells;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::{OptionExt, Result, ResultExt};

    /// Reads a table's rows, which must be a CSV of text.
    #[derive(Debug)]
    pub struct ReadRows {
        pub scene: SceneId,
        pub path: PathBuf,
    }

    impl Task for ReadRows {
        type Output = CommandOutput;

        fn name(&self) -> String {
            "Read a table's rows".to_owned()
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
            let path = self.path;
            let text = task.blocking(move || read_rows(&path)).await??;
            let scene = self.scene;
            task.main(move |editor: &mut EditorState| {
                editor.push_command(MadeEditable { scene, text })
            })
            .await?;
            Ok(CommandOutput::Nothing)
        }
    }

    fn read_rows(path: &std::path::Path) -> Result<String> {
        let bytes = utils::read_file(path)?
            .with_context(|| format!("'{}' does not exist", path.display()))
            .fix("put the table's file back, or import it again")?;
        let text = String::from_utf8(bytes)
            .with_context(|| format!("'{}' is not text", path.display()))
            .fix("save the table as a CSV in UTF-8")?;
        // Refused now rather than at its first edit.
        CsvCells::parse(text.as_bytes())
            .with_context(|| format!("reading the table '{}'", path.display()))?;
        Ok(text)
    }
}
