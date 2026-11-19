//! Bringing into the project's `assets` folder the files its assets name: a
//! stored asset an edit added, or one an update overwrote, names a file the
//! folder does not hold yet, and a file deleted from the folder comes back
//! from where it was copied from. Edits never touch files, so this is what
//! does, off the UI thread (`208-Project Assets.md`).

use crate::document::{AssetFile, AssetId, Document};
use crate::editor_state::EditorState;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result};

/// The stored assets of `document` whose file to copy in, each whose
/// revision is not the one `brought_in` says it was last brought in at.
/// `brought_in` takes them; a file that fails to come in forgets them again (`bringing_in_failed`), so
/// the next look tries again.
pub fn files_to_bring_in(
    document: &Document,
    folder: &Path,
    brought_in: &mut BTreeMap<AssetId, u64>,
) -> Vec<AssetFileWrite> {
    let mut files = Vec::new();
    for (id, asset) in document.assets() {
        let (AssetFile::Stored { .. }, Some(copy_from), Some(content_hash)) =
            (&asset.file, &asset.copy_from, asset.content_hash)
        else {
            continue;
        };
        if brought_in.insert(*id, asset.revision) == Some(asset.revision) {
            continue;
        }
        files.push(AssetFileWrite {
            asset: *id,
            absolute_path: folder.join(asset.path(*id)),
            copy_from: copy_from.clone(),
            content_hash,
        });
    }
    files
}

/// The file of an asset the project stores, and where it is copied from.
#[derive(Debug)]
pub struct AssetFileWrite {
    asset: AssetId,
    absolute_path: PathBuf,
    copy_from: PathBuf,
    /// What the file holds when it is up to date.
    content_hash: u64,
}

#[derive(Debug)]
pub struct BringInAssetFiles {
    pub files: Vec<AssetFileWrite>,
}

impl Task for BringInAssetFiles {
    type Output = ();

    fn name(&self) -> String {
        "Bring in the project's files".to_owned()
    }

    /// Until it is done, the UiNodes using them show no image.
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
        let (copied, failed) = task.blocking(move || bring_in(self.files)).await?;
        let failure = failed.as_ref().map(|(_, error)| error.clone());
        task.main(move |editor: &mut EditorState| {
            if copied {
                // The UiNodes read their files when the preview compiles.
                editor.recompile();
            }
            if let Some((assets, _)) = failed {
                editor.bringing_in_failed(assets);
            }
        })
        .await?;
        failure.map_or(Ok(()), Err)
    }
}

/// The assets whose file could not be brought in, and why.
type FailedFiles = (Vec<AssetId>, Error);

/// Copies each file whose target does not hold its content yet, so a sync
/// client sees no change to upload. Whether one was copied, and those that
/// could not be, with why, once all were tried.
fn bring_in(files: Vec<AssetFileWrite>) -> (bool, Option<FailedFiles>) {
    let mut copied = false;
    let mut failed = Vec::new();
    let mut errors = Vec::new();
    for file in files {
        let up_to_date =
            utils::hash_file(&file.absolute_path).is_ok_and(|hash| hash == Some(file.content_hash));
        if up_to_date {
            continue;
        }
        match utils::copy_atomically(&file.copy_from, &file.absolute_path) {
            Ok(()) => copied = true,
            Err(error) => {
                errors.push(error);
                failed.push(file.asset);
            }
        }
    }
    let failure = Error::merged("some files could not be copied into the project", errors)
        .map(|error| error.fix("check the files they come from are still there"));
    (copied, failure.map(|error| (failed, error)))
}
