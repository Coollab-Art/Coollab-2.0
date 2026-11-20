use super::{csv_table_of, require_csv_table, scene_or_shown};
use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use table::RowsLocation;
#[cfg(target_arch = "wasm32")]
use utils::unsupported_in_browser;
use utils::{OptionExt, Result, internal_error};

/// Make the cells of a table read from a CSV file - one imported - editable
/// in the project: its rows are read off the UI thread, then held in the
/// project, each cell its own (`table.made_editable`, one undo step). The
/// file it came from still offers its updates, which replace the edits.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeEditable {
    /// The table the Table tab shows when left out.
    #[serde(default)]
    pub scene: Option<SceneId>,
}

impl Command for MakeEditable {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = scene_or_shown(ctx, self.scene)?;
        let table = csv_table_of(ctx.document, scene)?;
        let RowsLocation::Csv(rows) = &table.rows else {
            return Err(internal_error!("table {scene} is not read from a CSV file"));
        };
        let asset = ctx.document.asset(*rows).with_internal_context(|| {
            format!("the rows of table {scene} are not in the project")
        })?;
        let folder =
            project_folder(ctx).internal_context("reading a table's rows with no project open")?;
        let handle = ctx.tasks.spawn(task::ReadRows {
            scene,
            path: folder.join(asset.path(*rows)),
            columns: table.columns.clone(),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(unsupported_in_browser!("Editing a table read from a file"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_csv_table(ctx, self.scene)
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
    use super::super::{MadeEditable, new_id};
    use crate::command::CommandOutput;
    use crate::document::SceneId;
    use crate::editor_state::EditorState;
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use table::{AuthoredTable, ColumnDeclaration, CsvCells};
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::{OptionExt, Result, ResultExt, read_file};

    /// Reads a table's rows, which must be a CSV of text, into the cells of
    /// `columns`.
    #[derive(Debug)]
    pub struct ReadRows {
        pub scene: SceneId,
        pub path: PathBuf,
        pub columns: Vec<ColumnDeclaration>,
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
            let Self {
                scene,
                path,
                columns,
            } = self;
            let table = task.blocking(move || read_rows(&path, &columns)).await??;
            task.main(move |editor: &mut EditorState| {
                editor.push_command(MadeEditable { scene, table })
            })
            .await?;
            Ok(CommandOutput::Nothing)
        }
    }

    /// The CSV at `path`, the cells of `columns` read from it, each column
    /// named by the header it was declared from.
    fn read_rows(path: &Path, columns: &[ColumnDeclaration]) -> Result<AuthoredTable> {
        let bytes = read_file(path)?
            .with_context(|| format!("'{}' does not exist", path.display()))
            .fix("put the table's file back, or import it again")?;
        let cells = CsvCells::parse(&bytes)
            .with_context(|| format!("reading the table '{}'", path.display()))?;
        AuthoredTable::from_csv(&cells, columns, new_id)
    }
}
