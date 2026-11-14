//! Bringing into the project's `assets` folder the files its stored assets
//! name: an asset an edit added, or one an update overwrote, names a file the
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

/// The stored assets of `document` to copy in: those whose revision is not
/// the one `copied` says each was last brought in at. `copied` takes them; a
/// copy that fails forgets them again (`copies_failed`), so the next look
/// tries again.
pub fn files_to_copy(
    document: &Document,
    folder: &Path,
    copied: &mut BTreeMap<AssetId, u64>,
) -> Vec<AssetFileCopy> {
    let mut files = Vec::new();
    for (id, asset) in document.assets() {
        let (AssetFile::Stored { .. }, Some(copy_from), Some(content_hash)) =
            (&asset.file, &asset.copy_from, asset.content_hash)
        else {
            continue;
        };
        if copied.insert(*id, asset.revision) != Some(asset.revision) {
            files.push(AssetFileCopy {
                asset: *id,
                target: folder.join(asset.path(*id)),
                copy_from: copy_from.clone(),
                content_hash,
            });
        }
    }
    files
}

/// The file of an asset the project stores, and where it is copied from.
#[derive(Debug)]
pub struct AssetFileCopy {
    asset: AssetId,
    target: PathBuf,
    copy_from: PathBuf,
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

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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
        let (copied, failed) = task.blocking(move || copy(self.files)).await?;
        let failure = failed.as_ref().map(|(_, error)| error.clone());
        task.main(move |editor: &mut EditorState| {
            if copied {
                // The nodes read their files when the preview compiles.
                editor.recompile();
            }
            if let Some((assets, _)) = failed {
                editor.copies_failed(assets);
            }
        })
        .await?;
        failure.map_or(Ok(()), Err)
    }
}

/// Copies each file whose target does not hold its content yet. Whether one
/// was copied, and those that could not be, with why, once all were tried.
fn copy(files: Vec<AssetFileCopy>) -> (bool, Option<(Vec<AssetId>, Error)>) {
    let mut copied = false;
    let mut failed = Vec::new();
    let mut errors = Vec::new();
    for file in files {
        let up_to_date =
            utils::hash_file(&file.target).is_ok_and(|hash| hash == Some(file.content_hash));
        if up_to_date {
            continue;
        }
        match utils::copy_atomically(&file.copy_from, &file.target) {
            Ok(()) => copied = true,
            Err(error) => {
                failed.push(file.asset);
                errors.push(error);
            }
        }
    }
    let failure =
        Error::merged("some files could not be copied into the project", errors).map(|error| {
            (
                failed,
                error.fix("check the files they come from are still there"),
            )
        });
    (copied, failure)
}
