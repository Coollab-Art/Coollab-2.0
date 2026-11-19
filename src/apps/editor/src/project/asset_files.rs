//! Bringing into the project's `assets` folder the files its stored assets
//! name: an asset an edit added, or one an update overwrote, names a file the
//! folder does not hold yet, and a file deleted from the folder comes back
//! from where it was copied from. An authored asset's file is written from
//! the text the document holds, again after each edit of it. Edits never
//! touch files, so this is what does, off the UI thread
//! (`208-Project Assets.md`).

use crate::document::{AssetFile, AssetId, Document};
use crate::editor_state::EditorState;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{Error, Result};

/// The assets of `document` whose file to bring in - a stored one's to copy
/// in, an authored one's to write - each whose version (its revision, or its
/// text) is not the one `copied` says it was last brought in at. `copied`
/// takes them; a copy that fails forgets them again (`copies_failed`), so
/// the next look tries again.
pub fn files_to_copy(
    document: &Document,
    folder: &Path,
    copied: &mut BTreeMap<AssetId, u64>,
) -> Vec<AssetFileCopy> {
    let mut files = Vec::new();
    for (id, asset) in document.assets() {
        let bytes = match (&asset.file, &asset.copy_from, asset.content_hash) {
            (AssetFile::Stored { .. }, Some(copy_from), Some(content_hash)) => Bytes::CopiedFrom {
                path: copy_from.clone(),
                content_hash,
            },
            (AssetFile::Authored { text, .. }, _, _) => Bytes::Text(text.clone()),
            _ => continue,
        };
        // Compared within a session only, so a hasher that is not stable
        // across Rust versions is fine.
        let version = {
            let mut hasher = std::hash::DefaultHasher::new();
            match &bytes {
                Bytes::CopiedFrom { .. } => asset.revision.hash(&mut hasher),
                Bytes::Text(text) => text.hash(&mut hasher),
            }
            hasher.finish()
        };
        if copied.insert(*id, version) != Some(version) {
            files.push(AssetFileCopy {
                asset: *id,
                path: asset.path(*id),
                target: folder.join(asset.path(*id)),
                bytes,
            });
        }
    }
    files
}

/// The file of an asset the project stores, and where its bytes come from.
#[derive(Debug)]
pub struct AssetFileCopy {
    asset: AssetId,
    /// Relative to the project's folder, as the runtime reads it.
    path: PathBuf,
    target: PathBuf,
    bytes: Bytes,
}

#[derive(Debug)]
enum Bytes {
    CopiedFrom {
        path: PathBuf,
        /// What the file holds when it is up to date.
        content_hash: u64,
    },
    /// An authored asset's.
    Text(String),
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
        let (copied, written, failed) = task.blocking(move || copy(self.files)).await?;
        let failure = failed.as_ref().map(|(_, error)| error.clone());
        task.main(move |editor: &mut EditorState| {
            if copied {
                // The nodes read their files when the preview compiles.
                editor.recompile();
            }
            // Read by version: read again, with no recompile.
            editor.runtime_files_changed(written);
            if let Some((assets, _)) = failed {
                editor.copies_failed(assets);
            }
        })
        .await?;
        failure.map_or(Ok(()), Err)
    }
}

/// The assets that could not be written, and why.
type FailedCopies = (Vec<AssetId>, Error);

/// Copies or writes each file whose target does not hold its content yet, so
/// a sync client sees no change to upload. Whether one was copied, the
/// paths written, and those that could not be, with why, once all were
/// tried.
fn copy(files: Vec<AssetFileCopy>) -> (bool, Vec<PathBuf>, Option<FailedCopies>) {
    let mut copied = false;
    let mut written = Vec::new();
    let mut failed = Vec::new();
    let mut errors = Vec::new();
    for file in files {
        let result = match &file.bytes {
            Bytes::CopiedFrom { path, content_hash } => {
                let up_to_date =
                    utils::hash_file(&file.target).is_ok_and(|hash| hash == Some(*content_hash));
                if up_to_date {
                    continue;
                }
                utils::copy_atomically(path, &file.target).map(|()| copied = true)
            }
            Bytes::Text(text) => {
                let up_to_date = utils::read_file(&file.target)
                    .is_ok_and(|bytes| bytes.as_deref() == Some(text.as_bytes()));
                if up_to_date {
                    continue;
                }
                utils::write_atomically(&file.target, text.as_bytes())
                    .map(|()| written.push(file.path.clone()))
            }
        };
        if let Err(error) = result {
            failed.push(file.asset);
            errors.push(error);
        }
    }
    let failure =
        Error::merged("some files could not be copied into the project", errors).map(|error| {
            (
                failed,
                error.fix("check the files they come from are still there"),
            )
        });
    (copied, written, failure)
}
