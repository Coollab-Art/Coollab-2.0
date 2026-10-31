//! Bringing into the project's `assets` folder the files its stored assets
//! name: an asset an edit added, or one an update overwrote, names a file the
//! folder does not hold yet. Edits never touch files, so this is what does,
//! off the UI thread (`208-Project Assets.md`).

use crate::document::{AssetFile, AssetId, Document};
use crate::editor_state::EditorState;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result, ResultExt};

/// The stored assets of `document` not checked yet this session, at their
/// revision: what [`CopyAssetFiles`] brings in. `checked` remembers them, so
/// each is checked once.
pub fn files_to_check(
    document: &Document,
    folder: &Path,
    checked: &mut BTreeSet<(AssetId, u64)>,
) -> Vec<AssetFileCopy> {
    let mut files = Vec::new();
    for (id, asset) in document.assets() {
        let (AssetFile::Stored { .. }, Some(origin), Some(content_hash)) =
            (&asset.file, &asset.origin, asset.content_hash)
        else {
            continue;
        };
        if checked.insert((*id, asset.revision)) {
            files.push(AssetFileCopy {
                target: folder.join(asset.path(*id)),
                origin: origin.clone(),
                content_hash,
            });
        }
    }
    files
}

/// The file of an asset the project stores, and where it comes from.
#[derive(Debug)]
pub struct AssetFileCopy {
    target: PathBuf,
    origin: PathBuf,
    /// What `target` holds when it is up to date.
    content_hash: u64,
}

#[derive(Debug)]
pub struct CopyAssetFiles {
    pub files: Vec<AssetFileCopy>,
}

impl Task for CopyAssetFiles {
    type Output = ();

    fn name(&self) -> String {
        "Copy the project's files".to_owned()
    }

    /// Until it is done, the nodes using them show no image.
    fn family(&self) -> Family {
        Family::Visible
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

    async fn run(self, task: TaskContext) -> Result<()> {
        let copied = task.blocking(move || copy(&self.files)).await??;
        if copied {
            // The nodes read their files when the preview compiles.
            task.main(|editor: &mut EditorState| editor.recompile())
                .await?;
        }
        Ok(())
    }
}

/// Copies each file whose target does not hold its content yet. Whether one
/// was copied; an error for each that could not be, once all were tried.
fn copy(files: &[AssetFileCopy]) -> Result<bool> {
    let mut copied = false;
    let mut errors = Vec::new();
    for file in files {
        let up_to_date = std::fs::read(&file.target)
            .is_ok_and(|bytes| utils::stable_hash_of_bytes(&bytes) == file.content_hash);
        if up_to_date {
            continue;
        }
        let result = std::fs::read(&file.origin)
            .with_context(|| format!("could not read '{}'", file.origin.display()))
            .and_then(|bytes| persistence::write(&file.target, &bytes));
        match result {
            Ok(()) => copied = true,
            Err(error) => errors.push(error),
        }
    }
    match Error::merged("some files could not be copied into the project", errors) {
        Some(error) => Err(error.fix("check the files they come from are still there")),
        None => Ok(copied),
    }
}
