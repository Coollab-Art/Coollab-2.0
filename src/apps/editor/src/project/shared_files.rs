//! Linked files in a shared project (`208-Project Assets.md`): each person's
//! editor publishes the linked files it misses; one that has such a file
//! claims to copy it in through the document, waits for the claim to settle -
//! two may have claimed at once, and the document keeps one - then copies it
//! into the project's `assets`, where a sync client carries it to everyone.
//! The claim records when it was made, so a session that quits before it
//! settled leaves it to the machine's next one.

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
/// one of the two - twice what Google Drive took to carry a file.
pub const CLAIM_SETTLES_AFTER: Duration = Duration::from_secs(60);

/// Waits for this machine's claim of `asset`, in the project in `folder`, to
/// settle, in `settles_in`: then the editor copies its file in, if the claim
/// is still this machine's (`CopyClaimed`).
#[derive(Debug)]
pub struct SettleClaim {
    pub folder: PathBuf,
    pub asset: AssetId,
    pub settles_in: Duration,
}

impl Task for SettleClaim {
    type Output = ();

    fn name(&self) -> String {
        "Wait for a claim to copy a file in to settle".to_owned()
    }

    fn family(&self) -> Family {
        Family::Background
    }

    /// The body only sleeps, then applies.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
    }

    /// A minute of waiting is nothing to show.
    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    /// The claim stays: the machine's next session settles it.
    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    /// One per asset: claimed now, and resumed as the project opens.
    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        Some((
            TaskKey(format!(
                "settle_claim/{}/{}",
                self.folder.display(),
                self.asset
            )),
            KeyPolicy::Dedup,
        ))
    }

    async fn run(self, task: TaskContext) -> Result<()> {
        task.sleep(self.settles_in).await;
        let Self { folder, asset, .. } = self;
        task.main(move |editor: &mut EditorState| editor.claim_settled(&folder, asset))
            .await
    }
}

/// Copies the linked file of `asset` into the project in `folder`: what a
/// settled claim does.
#[derive(Debug)]
pub struct CopyClaimed {
    pub folder: PathBuf,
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

    /// The claim stays: the machine's next session copies it.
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
        let Self {
            folder,
            asset,
            from,
            to,
        } = self;
        let content_hash = task
            .blocking(move || {
                let content_hash = utils::hash_file(&from)?
                    .with_context(|| format!("'{}' is gone", from.display()))?;
                utils::copy_atomically(&from, &to)?;
                Ok::<_, utils::Error>(content_hash)
            })
            .await??;
        task.main(move |editor: &mut EditorState| {
            editor.claimed_copied(&folder, asset, content_hash)
        })
        .await
    }
}
