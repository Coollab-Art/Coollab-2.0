//! Linked files in a shared project: publishing the ones this machine
//! misses, claiming to copy in those others miss and this machine has, and
//! copying them once the claim settled (`project::shared_files`).

use super::EditorState;
use crate::document::{Asset, AssetFile, AssetId, Claim, Edit, Person};
use crate::project::{CLAIM_SETTLES_AFTER, CopyClaimed, SettleClaim};
use std::path::Path;
use std::time::Duration;

impl EditorState {
    /// Publishes which linked files this machine misses, and claims to copy
    /// in those others miss that it has. Looked at again when either may
    /// have changed: a check of the project's files taken, others' changes
    /// merged.
    pub(super) fn share_missing_files(&mut self) {
        // Until the first check, which files are here is not known.
        if self.projects.current.is_none() || !self.origins.has_checked() {
            return;
        }
        let me = self.me();
        let mut edits = Vec::new();
        let mut claimed = Vec::new();
        for (id, asset) in self.document.assets() {
            if !matches!(asset.file, AssetFile::Linked { .. }) {
                continue;
            }
            let misses_it = self.origins.missing.contains(id);
            let missing_for = self.document.missing_for(*id);
            let published = missing_for.is_some_and(|missing| missing.contains_key(&me.machine_id));
            if misses_it != published {
                edits.push(Edit::SetMissing {
                    asset: *id,
                    machine_id: me.machine_id.clone(),
                    person: misses_it.then(|| me.name.clone()),
                });
            }
            let others_miss_it = missing_for
                .is_some_and(|missing| missing.keys().any(|machine| *machine != me.machine_id));
            if others_miss_it && !misses_it && self.document.claim(*id).is_none() {
                edits.push(Edit::SetClaim {
                    asset: *id,
                    claim: Some(Claim {
                        person: me.clone(),
                        at_unix_seconds: utils::now_unix_seconds(),
                    }),
                });
                claimed.push(*id);
            }
        }
        if let Err(error) = self.document.apply_unrecorded(edits) {
            self.errors.report(
                error.context("could not tell the others which files are missing"),
                None,
            );
            return;
        }
        for asset in claimed {
            self.settle_claim(asset, CLAIM_SETTLES_AFTER);
        }
    }

    /// Copies in the files this machine claimed and a session of it left
    /// before the claim settled: once it has. As the project opens.
    pub(super) fn resume_claims(&mut self) {
        let now = utils::now_unix_seconds();
        let mine: Vec<(AssetId, Duration)> = self
            .document
            .assets()
            .keys()
            .filter_map(|id| Some((*id, self.document.claim(*id)?)))
            .filter(|(_, claim)| claim.person.machine_id == self.settings.machine_id)
            .map(|(id, claim)| {
                let age = Duration::from_secs(now.saturating_sub(claim.at_unix_seconds));
                (id, CLAIM_SETTLES_AFTER.saturating_sub(age))
            })
            .collect();
        for (asset, settles_in) in mine {
            self.settle_claim(asset, settles_in);
        }
    }

    /// Copies the file of `asset` in once its claim settled, in `settles_in`.
    fn settle_claim(&mut self, asset: AssetId, settles_in: Duration) {
        let Some(project) = &self.projects.current else {
            return;
        };
        let settle = SettleClaim {
            folder: project.folder().to_owned(),
            asset,
            settles_in,
        };
        if let Err(error) = self.tasks.spawn(settle) {
            self.errors.report(error, None);
        }
    }

    /// The claim of `asset`, in the project in `folder`, settled: its file is
    /// copied in. Not when the project is another one by now, or the claim
    /// went to someone else - theirs to copy; withdrawn when the file is gone
    /// from this machine too.
    pub fn claim_settled(&mut self, folder: &Path, asset: AssetId) {
        let is_open = self
            .projects
            .current
            .as_ref()
            .is_some_and(|project| project.folder() == folder);
        let is_mine = self
            .document
            .claim(asset)
            .is_some_and(|claim| claim.person.machine_id == self.settings.machine_id);
        if !is_open || !is_mine {
            return;
        }
        if self.origins.missing.contains(&asset) {
            let withdrawn = self
                .document
                .apply_unrecorded(vec![Edit::SetClaim { asset, claim: None }]);
            if let Err(error) = withdrawn {
                self.errors.report(error, None);
            }
            return;
        }
        let Some(linked) = self.document.asset(asset) else {
            return;
        };
        let AssetFile::Linked { relative, absolute } = &linked.file else {
            return;
        };
        let stored = Asset {
            file: AssetFile::stored_like(absolute),
            ..linked.clone()
        };
        let copy = CopyClaimed {
            folder: folder.to_owned(),
            asset,
            from: folder.join(relative),
            to: folder.join(stored.path(asset)),
        };
        if let Err(error) = self.tasks.spawn(copy) {
            self.errors.report(error, None);
        }
    }

    /// The linked file of `asset` is in the project in `folder` now, holding
    /// `content_hash`: the asset is stored, and nobody misses it any more.
    pub fn claimed_copied(&mut self, folder: &Path, asset: AssetId, content_hash: u64) {
        let is_open = self
            .projects
            .current
            .as_ref()
            .is_some_and(|project| project.folder() == folder);
        let Some(linked) = self.document.asset(asset).filter(|_| is_open) else {
            return;
        };
        let AssetFile::Linked { absolute, .. } = &linked.file else {
            return;
        };
        let stored = Asset {
            file: AssetFile::stored_like(absolute),
            copy_from: None,
            content_hash: Some(content_hash),
            revision: linked.revision + 1,
            refreshed_by: Some(self.me().name),
        };
        let mut edits = vec![
            Edit::UpdateAsset {
                id: asset,
                asset: stored,
            },
            Edit::SetClaim { asset, claim: None },
        ];
        for machine_id in self
            .document
            .missing_for(asset)
            .into_iter()
            .flatten()
            .map(|(machine, _)| machine)
        {
            edits.push(Edit::SetMissing {
                asset,
                machine_id: machine_id.clone(),
                person: None,
            });
        }
        if let Err(error) = self.document.apply_unrecorded(edits) {
            self.errors.report(
                error.context("could not tell the others a missing file is in the project now"),
                None,
            );
        }
    }

    /// Who this session is, as it tells the others.
    pub(super) fn me(&self) -> Person {
        Person {
            name: self.settings.person(),
            machine_id: self.settings.machine_id.clone(),
        }
    }
}
