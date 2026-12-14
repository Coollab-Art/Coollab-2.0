use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Make the audio file at `path` what the project hears: copied into the project - shared with a
/// file it already stores of the same bytes -, then played on the speakers in sync with the
/// preview, as `audio.set_source` sets it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportFile {
    pub path: PathBuf,
}

impl Command for ImportFile {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let handle = ctx.tasks.spawn(task::HashAudioFile { path: self.path })?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Importing an audio file"))
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Import an audio file to hear".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It leads to `audio.add_hashed_file`, which undo takes back; the file it copies in is the
/// project's to collect once unused.
impl StaticRisk for ImportFile {
    const RISK: Risk = Risk::NonDestructive;
}

#[cfg(not(target_arch = "wasm32"))]
mod task {
    use super::*;
    use crate::command::CommandOutput;
    use crate::command::commands::audio::AddHashedFile;
    use crate::editor_state::EditorState;
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::{OptionExt, ResultExt};

    /// Hashes the file off the UI thread - what tells the project's copy of it, and a file it
    /// already stores -, then adds it through `audio.add_hashed_file`.
    #[derive(Debug)]
    pub struct HashAudioFile {
        pub path: PathBuf,
    }

    impl Task for HashAudioFile {
        type Output = CommandOutput;

        fn name(&self) -> String {
            "Import an audio file".to_owned()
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
            let path = self.path;
            let content_hash = task
                .blocking({
                    let path = path.clone();
                    move || utils::hash_file(&path)
                })
                .await??
                .with_context(|| format!("there is no file '{}'", path.display()))
                .fix("check the path")?;
            task.main(move |editor: &mut EditorState| {
                editor.push_command(AddHashedFile { path, content_hash });
            })
            .await?;
            Ok(CommandOutput::Nothing)
        }
    }
}
