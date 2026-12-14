use super::add_imported::AddImported;
use crate::command::commands::project_folder;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::placeable::PlaceAt;
use crate::project::ImportMode;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Bring files into the project: each file of a format we read becomes a
/// scene of it, the first audio file what the project hears, and a folder
/// brings the ones it holds, filed under folders named after its own. A file
/// is copied into the project's `assets`, except an image, a video, a table or
/// an audio file bigger than the user's limit
/// (`import_ask_above_in_megabytes`): that one follows `large_files`, and
/// without it the user is asked. With `place_at`, a node is placed for each:
/// the first as `place_at` says - wired, when it names a wire - the others
/// beside it. The files left out, and why, are a warning; an error when none
/// came in.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub paths: Vec<PathBuf>,
    #[serde(default)]
    pub large_files: Option<ImportMode>,
    #[serde(default)]
    pub place_at: Option<PlaceAt>,
}

impl Command for Import {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        use utils::OptionExt;
        let folder = project_folder(ctx)
            .internal_context("importing with no project open, which availability refuses")?
            .to_owned();
        let handle = ctx.tasks.spawn(task::ImportFiles {
            paths: self.paths,
            large_files: self.large_files,
            place_at: self.place_at,
            folder,
            limit_in_bytes: ctx.settings.import_ask_above_in_bytes(),
            machine_id: ctx.settings.machine_id.clone(),
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Importing files"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_open_project(ctx)
    }

    fn display_name(&self) -> String {
        match self.paths.len() {
            1 => "Import a file".to_owned(),
            count => format!("Import {count} files"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Moving a file takes the user's original away, to the recycle bin.
impl StaticRisk for Import {
    const RISK: Risk = Risk::Destructive;
}

#[cfg(not(target_arch = "wasm32"))]
mod task {
    use super::*;
    use crate::editor_state::EditorState;
    use crate::project::{find_candidates, import, large, not_imported};
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };

    /// Reads and copies the files off the UI thread, then adds what they make
    /// through `project.add_imported`, one undo step - or asks the user what
    /// to do with the big ones first.
    #[derive(Debug)]
    pub struct ImportFiles {
        pub paths: Vec<PathBuf>,
        pub large_files: Option<ImportMode>,
        pub place_at: Option<PlaceAt>,
        /// The project's.
        pub folder: PathBuf,
        pub limit_in_bytes: u64,
        /// This machine's: what a link records.
        pub machine_id: String,
    }

    impl Task for ImportFiles {
        type Output = CommandOutput;

        fn name(&self) -> String {
            "Import files".to_owned()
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
            Visibility::ProgressBar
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
                paths,
                large_files,
                place_at,
                folder,
                limit_in_bytes,
                machine_id,
            } = self;
            let found = task
                .blocking({
                    let paths = paths.clone();
                    move || find_candidates(&paths)
                })
                .await??;
            let (candidates, mut not_brought_in) = found;
            let large_files = match large_files {
                Some(large_files) => large_files,
                None => {
                    let large = large(&candidates, limit_in_bytes);
                    if !large.is_empty() {
                        task.main(move |editor: &mut EditorState| {
                            editor.ask_about_large_files(paths, large, place_at);
                        })
                        .await?;
                        return Ok(CommandOutput::Nothing);
                    }
                    // Nothing is big: what to do with big files never comes up.
                    ImportMode::Copy
                }
            };
            let (scenes, audio, failed) = task
                .blocking(move || {
                    import(
                        candidates,
                        &folder,
                        limit_in_bytes,
                        large_files,
                        &machine_id,
                    )
                })
                .await?;
            not_brought_in.extend(failed);
            let warning = match not_imported(not_brought_in) {
                Some(error) if scenes.is_empty() && audio.is_none() => return Err(error),
                warning => warning,
            };
            task.main(move |editor: &mut EditorState| {
                editor.push_command(AddImported {
                    scenes,
                    audio,
                    place_at,
                });
                if let Some(warning) = warning {
                    editor.errors.report(warning, None);
                }
            })
            .await?;
            Ok(CommandOutput::Nothing)
        }
    }
}
