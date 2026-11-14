//! Linked files in a shared project (`208-Project Assets.md`): each person's
//! editor publishes the linked files it misses, and the machine that linked
//! one - the one most likely to have it - copies it into the project's
//! `assets` once someone misses it, where a sync client carries it to
//! everyone. Only that machine copies by itself, so two never upload the same
//! file at once; anyone else who has it can copy it in by hand
//! (`asset.copy_in`).

use crate::document::{Asset, AssetFile, AssetId, Document};
use crate::editor_state::EditorState;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{OptionExt, Result};

/// What copies the linked file of `asset` into the project in `folder`;
/// `None` for an asset that is not linked.
pub fn copy_in(document: &Document, folder: &Path, asset: AssetId) -> Option<CopyLinkedFileIn> {
    let linked = document.asset(asset)?;
    let AssetFile::Linked {
        relative, absolute, ..
    } = &linked.file
    else {
        return None;
    };
    let stored = Asset {
        file: AssetFile::stored_like(absolute),
        ..linked.clone()
    };
    Some(CopyLinkedFileIn {
        folder: folder.to_owned(),
        asset,
        from: folder.join(relative),
        to: folder.join(stored.path(asset)),
    })
}

/// Copies the linked file of `asset` into the project in `folder`, for those
/// who miss it: the asset is stored from then on.
#[derive(Debug)]
pub struct CopyLinkedFileIn {
    pub folder: PathBuf,
    pub asset: AssetId,
    pub from: PathBuf,
    /// Where it goes: the asset's file once stored.
    pub to: PathBuf,
}

impl Task for CopyLinkedFileIn {
    type Output = ();

    fn name(&self) -> String {
        format!(
            "Copy '{}' into the project for the others",
            utils::display_filename(&self.from)
        )
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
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

    /// The file is still missed: the next session copies it.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    /// Asked for again by every merge until the copy lands.
    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        Some((
            TaskKey(format!(
                "copy_linked_file_in/{}/{}",
                self.folder.display(),
                self.asset
            )),
            KeyPolicy::Dedup,
        ))
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        let Self {
            folder,
            asset,
            from,
            to,
        } = self;
        let copied = task
            .blocking(move || {
                let content_hash = utils::hash_file(&from)?
                    .with_context(|| format!("'{}' is gone", from.display()))?;
                utils::copy_atomically(&from, &to)?;
                Ok::<_, utils::Error>(content_hash)
            })
            .await?;
        task.main(move |editor: &mut EditorState| match copied {
            Ok(content_hash) => editor.linked_file_copied_in(&folder, asset, content_hash),
            Err(error) => editor.copying_in_failed(asset, error),
        })
        .await
    }
}
