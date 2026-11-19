//! Bringing into the project's `assets` folder the files its assets name: a
//! stored asset an edit added, or one an update overwrote, names a file the
//! folder does not hold yet, and a file deleted from the folder comes back
//! from where it was copied from. An authored asset's file is written from
//! the text the document holds, again after each edit of it. Edits never
//! touch files, so this is what does, off the UI thread
//! (`208-Project Assets.md`).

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

/// The assets of `document` whose file to bring in - a stored one's to copy
/// in, an authored one's to write - each whose version is not the one
/// `brought_in` says it was last brought in at. `brought_in` takes them; a
/// file that fails to come in forgets them again (`bringing_in_failed`), so
/// the next look tries again.
pub fn files_to_bring_in(
    document: &Document,
    folder: &Path,
    brought_in: &mut BTreeMap<AssetId, BroughtInAt>,
) -> Vec<AssetFileWrite> {
    let mut files = Vec::new();
    for (id, asset) in document.assets() {
        let mut is_new = |version: BroughtInAt| brought_in.insert(*id, version) != Some(version);
        let content = match (&asset.file, &asset.copy_from, asset.content_hash) {
            (AssetFile::Stored { .. }, Some(copy_from), Some(content_hash)) => {
                if !is_new(BroughtInAt::Revision(asset.revision)) {
                    continue;
                }
                FileContent::CopiedFrom {
                    path: copy_from.clone(),
                    content_hash,
                }
            }
            (AssetFile::Authored { text, .. }, _, _) => {
                if !is_new(BroughtInAt::Change(document.asset_changed_at(*id))) {
                    continue;
                }
                FileContent::Text(text.clone())
            }
            _ => continue,
        };
        files.push(AssetFileWrite {
            asset: *id,
            relative_path: asset.path(*id),
            absolute_path: folder.join(asset.path(*id)),
            content,
        });
    }
    files
}

/// The version of an asset its file was last brought in at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BroughtInAt {
    /// A stored asset's `revision`, bumped by a new file.
    Revision(u64),
    /// An authored asset's last change (`Document::asset_changed_at`): its
    /// text's, which an edit changes without bumping its revision.
    Change(Option<u64>),
}

/// The file of an asset the project stores or authors, and what it holds.
#[derive(Debug)]
pub struct AssetFileWrite {
    asset: AssetId,
    /// Relative to the project's folder, as the runtime reads it.
    relative_path: PathBuf,
    absolute_path: PathBuf,
    content: FileContent,
}

#[derive(Debug)]
enum FileContent {
    CopiedFrom {
        path: PathBuf,
        /// What the file holds when it is up to date.
        content_hash: u64,
    },
    /// An authored asset's.
    Text(String),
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
        let (copied, written, failed) = task.blocking(move || bring_in(self.files)).await?;
        let failure = failed.as_ref().map(|(_, error)| error.clone());
        task.main(move |editor: &mut EditorState| {
            if copied {
                // The UiNodes read their files when the preview compiles.
                editor.recompile();
            }
            // Read by version: read again, with no recompile.
            editor.runtime_files_changed(written);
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

/// Copies or writes each file whose target does not hold its content yet, so
/// a sync client sees no change to upload. Whether one was copied, the
/// paths written, and those that could not be, with why, once all were
/// tried.
fn bring_in(files: Vec<AssetFileWrite>) -> (bool, Vec<PathBuf>, Option<FailedFiles>) {
    let mut copied = false;
    let mut written = Vec::new();
    let mut failed = Vec::new();
    let mut copy_errors = Vec::new();
    let mut write_errors = Vec::new();
    for file in files {
        let result = match &file.content {
            FileContent::CopiedFrom { path, content_hash } => {
                let up_to_date = utils::hash_file(&file.absolute_path)
                    .is_ok_and(|hash| hash == Some(*content_hash));
                if up_to_date {
                    continue;
                }
                utils::copy_atomically(path, &file.absolute_path)
                    .map(|()| copied = true)
                    .map_err(|error| copy_errors.push(error))
            }
            FileContent::Text(text) => {
                let up_to_date = utils::read_file(&file.absolute_path)
                    .is_ok_and(|bytes| bytes.as_deref() == Some(text.as_bytes()));
                if up_to_date {
                    continue;
                }
                utils::write_atomically(&file.absolute_path, text.as_bytes())
                    .map(|()| written.push(file.relative_path.clone()))
                    .map_err(|error| write_errors.push(error))
            }
        };
        if result.is_err() {
            failed.push(file.asset);
        }
    }
    let copy_failure = Error::merged(
        "some files could not be copied into the project",
        copy_errors,
    )
    .map(|error| error.fix("check the files they come from are still there"));
    let write_failure = Error::merged(
        "some files the project holds could not be written",
        write_errors,
    )
    .map(|error| error.fix("check the project's folder can be written to"));
    let failure = match (copy_failure, write_failure) {
        (Some(copy), Some(write)) => Error::merged(
            "some of the project's files could not be brought in",
            vec![copy, write],
        ),
        (copy, write) => copy.or(write),
    };
    (copied, written, failure.map(|error| (failed, error)))
}
