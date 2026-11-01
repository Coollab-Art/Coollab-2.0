//! Linked files in a shared project: publishing the ones this machine
//! misses, claiming to copy in those others miss and this machine has, and
//! copying them once the claim settled (`project::shared_files`).

use super::EditorState;
use crate::command::SHARED_FILES_ORIGIN;
use crate::document::{Asset, AssetFile, AssetId, Edit, Person};
use crate::project::CopyClaimed;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

impl EditorState {
    /// Publishes which linked files this machine misses, and claims to copy
    /// in those others miss that it has. Looked at again once the document
    /// or the files changed.
    pub(super) fn share_missing_files(&mut self) {
        let Some(project) = &self.projects.current else {
            return;
        };
        let now = (self.document.revision(), self.origins.checks());
        if self.shared_files_checked_at == Some(now) {
            return;
        }
        self.shared_files_checked_at = Some(now);
        let me = self.me();
        let folder = project.folder().to_owned();
        let mut edits = Vec::new();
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
            if others_miss_it
                && !misses_it
                && self.document.claim(*id).is_none()
                && local_file(asset, &folder).is_some()
            {
                edits.push(Edit::SetClaim {
                    asset: *id,
                    claim: Some(me.clone()),
                });
                self.claimed.insert(*id, Instant::now());
            }
        }
        self.apply_shared(edits);
    }

    /// Copies in the files whose claim is this machine's and has settled.
    /// One whose claim went to someone else is theirs to copy.
    pub(super) fn copy_claimed_files(&mut self) {
        let Some(project) = &self.projects.current else {
            return;
        };
        let machine_id = &self.settings.machine_id;
        let folder = project.folder().to_owned();
        let mut settled = BTreeSet::new();
        self.claimed.retain(|asset, since| {
            let is_mine = self
                .document
                .claim(*asset)
                .is_some_and(|claim| claim.machine_id == *machine_id);
            if is_mine && since.elapsed() >= self.claim_settles_after {
                settled.insert(*asset);
            }
            is_mine && !settled.contains(asset)
        });
        for id in settled {
            let Some(asset) = self.document.asset(id) else {
                continue;
            };
            let Some(from) = local_file(asset, &folder) else {
                continue;
            };
            let stored = Asset {
                file: AssetFile::stored_like(&from),
                ..asset.clone()
            };
            let to = folder.join(stored.path(id));
            if let Err(error) = self.tasks.spawn(CopyClaimed {
                asset: id,
                from,
                to,
            }) {
                self.errors.report(error, None);
            }
        }
    }

    /// The linked file of `asset` is in the project now, holding
    /// `content_hash`: the asset is stored, and nobody misses it any more.
    pub fn claimed_copied(&mut self, asset: AssetId, content_hash: u64) {
        let Some(linked) = self.document.asset(asset) else {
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
        self.apply_shared(edits);
    }

    /// Who this session is, as it tells the others.
    fn me(&self) -> Person {
        Person {
            name: self.settings.person(),
            machine_id: self.settings.machine_id.clone(),
        }
    }

    /// Applies what sharing the files changes, off the undo history: nobody
    /// asked for it.
    fn apply_shared(&mut self, edits: Vec<Edit>) {
        if edits.is_empty() {
            return;
        }
        let applied = edits
            .into_iter()
            .try_for_each(|edit| edit.apply(&mut self.document));
        self.document.commit(Some(SHARED_FILES_ORIGIN));
        if let Err(error) = applied {
            self.errors.report(
                error.context("could not tell the others which files are missing"),
                None,
            );
        }
    }

    /// How long a claim waits before its file is copied: shortened by tests.
    #[cfg(test)]
    pub fn set_claim_settles_after(&mut self, wait: std::time::Duration) {
        self.claim_settles_after = wait;
    }
}

/// Where the linked asset's file is on this machine: relative to the project
/// folder `folder`, else at its absolute path; `None` when neither is there.
fn local_file(asset: &Asset, folder: &std::path::Path) -> Option<PathBuf> {
    let AssetFile::Linked { relative, absolute } = &asset.file else {
        return None;
    };
    [folder.join(relative), absolute.clone()]
        .into_iter()
        .find(|path| path.is_file())
}
