use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::{AssetFile, AssetId};
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Find a missing file again at `path`: a stored asset is copied in from
/// there, a linked one reads it there. The other missing files that sit in
/// the same folder under the names they had come back with it, as when a
/// folder of clips moved. One undo step (`asset.relinked`).
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Relink {
    pub asset: AssetId,
    pub path: PathBuf,
}

impl Command for Relink {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // The other missing files, by the name they had.
        let others = ctx
            .origins
            .missing
            .iter()
            .filter(|asset| **asset != self.asset)
            .filter_map(|asset| {
                let file = ctx.document.asset(*asset)?;
                let previous = match &file.file {
                    AssetFile::Linked { absolute, .. } => absolute.clone(),
                    AssetFile::Stored { .. } => file.origin.clone()?,
                };
                Some((
                    *asset,
                    previous.file_name()?.to_owned(),
                    is_link(&file.file),
                ))
            })
            .collect();
        let is_linked = ctx
            .document
            .asset(self.asset)
            .is_some_and(|asset| is_link(&asset.file));
        let folder = ctx
            .projects
            .current
            .as_ref()
            .map(|project| project.folder().to_owned());
        let handle = ctx.tasks.spawn(task::FindFiles {
            asset: (self.asset, self.path, is_linked),
            others,
            project_folder: folder,
        })?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Relinking a file"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.document.asset(self.asset) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: format!("asset {} is no longer in the project", self.asset),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Relink to {}", utils::display_filename(&self.path))
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only reads: the change is `asset.relinked`'s, undoable.
impl StaticRisk for Relink {
    const RISK: Risk = Risk::NonDestructive;
}

fn is_link(file: &AssetFile) -> bool {
    matches!(file, AssetFile::Linked { .. })
}

#[cfg(not(target_arch = "wasm32"))]
mod task {
    use super::super::Relinked;
    use crate::command::CommandOutput;
    use crate::document::AssetId;
    use crate::editor_state::EditorState;
    use crate::project::FoundFile;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };
    use utils::{Result, ResultExt};

    /// Reads the file found, and looks next to it for the other missing ones.
    #[derive(Debug)]
    pub struct FindFiles {
        /// The asset relinked, where to, and whether it is a link.
        pub asset: (AssetId, PathBuf, bool),
        /// The other missing assets, by the name their file had.
        pub others: Vec<(AssetId, OsString, bool)>,
        pub project_folder: Option<PathBuf>,
    }

    impl Task for FindFiles {
        type Output = CommandOutput;

        fn name(&self) -> String {
            "Relink files".to_owned()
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
            let found = task.blocking(move || find(self)).await??;
            task.main(move |editor: &mut EditorState| editor.push_command(Relinked { found }))
                .await?;
            Ok(CommandOutput::Nothing)
        }
    }

    fn find(files: FindFiles) -> Result<Vec<FoundFile>> {
        let (asset, path, is_linked) = files.asset;
        let folder = files.project_folder.as_deref();
        let mut found = vec![found_file(asset, &path, is_linked, folder)?];
        if let Some(beside) = path.parent() {
            for (other, name, is_linked) in files.others {
                let candidate = beside.join(name);
                if candidate.is_file() {
                    found.push(found_file(other, &candidate, is_linked, folder)?);
                }
            }
        }
        Ok(found)
    }

    fn found_file(
        asset: AssetId,
        path: &Path,
        is_linked: bool,
        project_folder: Option<&Path>,
    ) -> Result<FoundFile> {
        let bytes =
            std::fs::read(path).with_context(|| format!("could not read '{}'", path.display()))?;
        let relative = is_linked
            .then(|| project_folder.and_then(|folder| pathdiff::diff_paths(path, folder)))
            .flatten();
        Ok(FoundFile {
            asset,
            path: path.to_owned(),
            content_hash: utils::stable_hash_of_bytes(&bytes),
            relative,
        })
    }
}
