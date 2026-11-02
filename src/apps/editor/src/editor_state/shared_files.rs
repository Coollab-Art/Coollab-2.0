//! Linked files in a shared project: publishing the ones this machine
//! misses, and copying in those others miss that this machine linked
//! (`project::shared_files`).

use super::EditorState;
use crate::document::{Asset, AssetFile, AssetId, Edit, Person};
use crate::project::copy_in;
use std::path::Path;
use utils::Error;

impl EditorState {
    /// Publishes which linked files this machine misses, and copies in those
    /// others miss that it linked and has. Looked at again when either may
    /// have changed: the project opened, a check of its files taken, others'
    /// changes merged.
    pub(super) fn share_missing_files(&mut self) {
        let Some(project) = &self.projects.current else {
            return;
        };
        // Until the first check, which files are here is not known.
        if !self.origins.has_checked() {
            return;
        }
        let folder = project.folder().to_owned();
        let me = self.me();
        let mut edits = Vec::new();
        let mut copies = Vec::new();
        for (id, asset) in self.document.assets() {
            let AssetFile::Linked { linked_on, .. } = &asset.file else {
                continue;
            };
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
            let linked_here = linked_on.as_deref() == Some(me.machine_id.as_str());
            if others_miss_it && linked_here && !misses_it && !self.failed_copies_in.contains(id) {
                copies.push(*id);
            }
        }
        if let Err(error) = self.document.apply_unrecorded(edits) {
            self.errors.report(
                error.context("could not tell the others which files are missing"),
                None,
            );
        }
        for asset in copies {
            let spawned = copy_in(&self.document, &folder, asset)
                .map(|copy| self.tasks.spawn(copy))
                .transpose();
            if let Err(error) = spawned {
                self.errors.report(error, None);
            }
        }
    }

    /// The linked file of `asset` is in the project in `folder` now, holding
    /// `content_hash`: the asset is stored, and nobody misses it any more.
    pub fn linked_file_copied_in(&mut self, folder: &Path, asset: AssetId, content_hash: u64) {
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
        let mut edits = vec![Edit::UpdateAsset {
            id: asset,
            asset: stored,
        }];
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

    /// Copying the linked file of `asset` in failed: reported once, not tried
    /// again by itself this session.
    pub fn copying_in_failed(&mut self, asset: AssetId, error: Error) {
        self.failed_copies_in.insert(asset);
        self.errors.report(
            error
                .context("could not copy a file into the project for those who miss it")
                .fix("copy it in by hand from the Project tab, once the problem is fixed"),
            None,
        );
    }

    /// Who this session is, as it tells the others.
    pub(super) fn me(&self) -> Person {
        Person {
            name: self.settings.person(),
            machine_id: self.settings.machine_id.clone(),
        }
    }
}
