use super::{ExportCsvAndOverwrite, require_table, start_csv_export};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandId, Risk, StaticRisk,
};
use crate::document::SceneId;
use crate::preview_png::WriteMode;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Save a table as a CSV at `path`, which must not exist yet -
/// `table.export_csv_and_overwrite` replaces a file. Each column is headed
/// by its name. Answered once the file is written.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportCsv {
    pub scene: SceneId,
    pub path: PathBuf,
}

impl Command for ExportCsv {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mode = WriteMode::CreateNew {
            replace_command_id: ExportCsvAndOverwrite::ID,
        };
        start_csv_export(ctx, self.scene, &self.path, mode)
    }

    /// Whether the file exists is the export's to find out, off the UI
    /// thread.
    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_table(ctx, Some(self.scene))
    }

    fn display_name(&self) -> String {
        "Export a table as a CSV".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ExportCsv {
    const RISK: Risk = Risk::NonDestructive;
}

pub(super) mod task {
    use crate::command::CommandOutput;
    use crate::files;
    use crate::preview_png::WriteMode;
    use std::path::PathBuf;
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::{AlreadyExists, Result, user_error};

    /// Writes a table's CSV, made on the UI thread from the document, on the
    /// Blocking lane.
    #[derive(Debug)]
    pub struct WriteCsv {
        pub path: PathBuf,
        pub text: String,
        pub mode: WriteMode,
    }

    impl Task for WriteCsv {
        type Output = CommandOutput;

        fn name(&self) -> String {
            format!("Export {}", utils::display_filename(&self.path))
        }

        /// The user or an agent asked for it.
        fn family(&self) -> Family {
            Family::Requested
        }

        fn lane(&self) -> Lane {
            Lane::Blocking
        }

        fn deadline(&self) -> Option<Duration> {
            None
        }

        /// A job: it goes on when the client that asked for it hangs up.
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
            OnQuit::Ask {
                what_is_lost: format!("the table being exported to '{}'", self.path.display()),
            }
        }

        fn user_cancel(&self) -> UserCancel {
            UserCancel::Allowed
        }

        fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
            None
        }

        async fn run(self, task: TaskContext) -> Result<CommandOutput> {
            let Self { path, text, mode } = self;
            task.blocking(move || match mode {
                WriteMode::CreateNew { replace_command_id } => {
                    if files::exists(&path) {
                        return Err(user_error!("'{}' already exists", path.display())
                            .fix(format!(
                                "use `{replace_command_id}` to replace it, or choose another path"
                            ))
                            .attach(AlreadyExists { path }));
                    }
                    files::create_new_file(&path, text.as_bytes())
                }
                WriteMode::Replace => files::write_file(&path, text.as_bytes()),
            })
            .await??;
            Ok(CommandOutput::Nothing)
        }
    }
}
