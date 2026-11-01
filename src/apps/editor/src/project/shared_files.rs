//! Linked files in a shared project (`208-Project Assets.md`): each person's
//! editor publishes the linked files it misses; one that has such a file
//! claims to copy it in through the document, waits for the claim to settle -
//! two may have claimed at once, and the document keeps one - then copies it
//! into the project's `assets`, where a sync client carries it to everyone.

use crate::document::AssetId;
use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel, Visibility,
    WhenUnwanted,
};
use utils::{OptionExt, Result};

/// How long a claim waits before its file is copied: long enough for another
/// person's claim made at the same time to arrive, and the document to keep
/// one of the two - twice what Drive took to carry a file.
pub const CLAIM_SETTLES_AFTER: Duration = Duration::from_secs(60);

/// Copies the linked file of `asset` into the project: what a settled claim
/// does.
#[derive(Debug)]
pub struct CopyClaimed {
    pub asset: AssetId,
    pub from: PathBuf,
    /// Where it goes: the asset's file once stored.
    pub to: PathBuf,
}

impl Task for CopyClaimed {
    type Output = ();

    fn name(&self) -> String {
        format!(
            "Copy '{}' into the project for the others",
            utils::display_filename(&self.from)
        )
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

    /// The claim stays: the next session copies it.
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
        let Self { asset, from, to } = self;
        let content_hash = task
            .blocking(move || {
                let content_hash = utils::hash_file(&from)?
                    .with_context(|| format!("'{}' is gone", from.display()))?;
                utils::copy_atomically(&from, &to)?;
                Ok::<_, utils::Error>(content_hash)
            })
            .await??;
        task.main(move |editor: &mut EditorState| editor.claimed_copied(asset, content_hash))
            .await
    }
}
