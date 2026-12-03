//! The files the open project uses: copying in what its stored assets name,
//! watching them and the files its scenes came from, taking the updates the
//! user caused - a file of theirs edited, the library edited while the project
//! is open - and reporting the files it misses.
//! What `project`'s file tasks call on the Main lane.

use super::EditorState;
use super::WatchLookedForAt;
use crate::document::{AssetFile, AssetId, NewVersion, Origin, ParticleChanges, SceneId};
use crate::errors::{Location, StatusKey};
use crate::project::{
    BringInAssetFiles, Check, CheckProjectFiles, Found, StartWatchingProjectFiles,
    files_to_bring_in, files_to_watch, gather,
};
use crate::watching::keep_watching;
use slots::LibraryEntryId;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use utils::{Error, foldwatch, user_error};

impl EditorState {
    /// Copies into the project the files its stored assets name, those added
    /// or updated since the last look: what an edit that adds or updates one
    /// leaves to do. Looks again only once the document changed, or a file
    /// went missing.
    pub(super) fn bring_in_asset_files(&mut self) {
        let Some(project) = &self.projects.current else {
            return;
        };
        let revision = self.document.revision();
        if self.bring_ins_looked_for_at == Some(revision) {
            return;
        }
        self.bring_ins_looked_for_at = Some(revision);
        let files = files_to_bring_in(
            &self.document,
            project.folder(),
            &mut self.brought_in_assets,
        );
        if files.is_empty() {
            return;
        }
        match self.tasks.spawn(BringInAssetFiles { files }) {
            Ok(bring_in) => self.bringing_in_assets.push(bring_in),
            Err(error) => self.errors.report(error, None),
        }
    }

    /// Forgets that `assets` were brought in, so the next look tries again.
    pub fn bringing_in_failed(&mut self, assets: Vec<AssetId>) {
        for asset in assets {
            self.brought_in_assets.remove(&asset);
        }
    }

    /// Watches the files the project uses, anew when they are other files:
    /// looked for once the document changed.
    pub(super) fn refresh_project_watch(&mut self) {
        let Some(project) = &self.projects.current else {
            self.project_watch = None;
            return;
        };
        // What the runtime read with no content hash, a path a stored value
        // gives among them, joins the watch as the graph reads it.
        let looked_for_at = WatchLookedForAt {
            folder: project.folder().to_owned(),
            document_revision: self.document.revision(),
            files_read_revision: self.gpu_lane.runtime.files_read_revision(),
        };
        if self.watch_looked_for_at.as_ref() == Some(&looked_for_at) {
            return;
        }
        let read = self.gpu_lane.runtime.files_read();
        let files = files_to_watch(&self.document, project.folder(), &read);
        self.watch_looked_for_at = Some(looked_for_at);
        if self
            .project_watch
            .as_ref()
            .is_some_and(|(watched, _)| *watched == files)
        {
            return;
        }
        // The previous watcher stops with its last owner.
        self.project_watch = Some((files.clone(), None));
        if let Err(error) = self.tasks.spawn(StartWatchingProjectFiles { files }) {
            self.errors.report(error, None);
        }
    }

    /// Starts watching `files` with `watcher`, unless the project uses other
    /// files by now.
    pub fn watch_project_files(&mut self, files: BTreeSet<PathBuf>, watcher: foldwatch::Watcher) {
        let Some((wanted, installed)) = &mut self.project_watch else {
            return;
        };
        if *wanted != files {
            return;
        }
        let watcher = Arc::new(watcher);
        let watching = keep_watching(&self.tasks, &watcher, "the project's files", |watcher| {
            CheckProjectFiles { watcher }
        });
        match watching {
            Ok(()) => *installed = Some(watcher),
            Err(error) => self.errors.report(error, None),
        }
    }

    /// What a check of the project's `changed` files looks at; `None` with no
    /// project open.
    pub fn project_files_to_check(&self, changed: BTreeSet<PathBuf>) -> Option<Check> {
        let project = self.projects.current.as_ref()?;
        Some(gather(
            &self.document,
            &self.origins,
            project.folder(),
            &self.gpu_lane.runtime.files_read(),
            &changed,
        ))
    }

    /// Takes what a check of the project's files found: the newer versions of
    /// the files scenes came from and those that cannot be read, the files
    /// gone - copied in again when they can be - and the files the runtime
    /// reads with no content hash that changed, which it reads again
    /// (`Runtime::files_changed`).
    pub fn project_files_checked(&mut self, found: Found, watch_failure: Option<Error>) {
        let (lost, files_changed) = self.origins.checked(found);
        self.gpu_lane.runtime.files_changed(files_changed);
        if !lost.is_empty() {
            self.bringing_in_failed(lost);
            self.bring_ins_looked_for_at = None;
        }
        self.report_origin_problems();
        self.share_missing_files();
        if let Some(error) = watch_failure {
            self.errors.report(error, None);
        }
    }

    /// Brings the updates on offer in line with the document, the library and
    /// the files, and takes those of the project's own files whose text changed.
    pub(super) fn refresh_origins(&mut self) {
        if self.origins.refresh(&self.document, &self.scene_library) {
            self.update_own_files();
            // On the UiNodes using them now: a UiNode placed or deleted since,
            // a scene removed, changes which.
            self.report_origin_problems();
        }
    }

    /// The statuses of what the last check of the user's files found: the
    /// files the project misses, the origins that cannot be read.
    fn report_origin_problems(&mut self) {
        self.report_missing_files();
        self.report_unreadable_origins();
    }

    /// One status per origin file that cannot be read, on the UiNodes running
    /// a scene that came from it, and none for the others.
    fn report_unreadable_origins(&mut self) {
        let statuses: Vec<_> = (self.origins.unreadable.iter())
            .filter_map(|(path, error)| {
                let scenes: Vec<SceneId> = (self.document.copies_and_tables())
                    .filter(|(_, scene)| {
                        scene.origin().and_then(Origin::file) == Some(path.as_path())
                    })
                    .map(|(id, _)| id)
                    .collect();
                (!scenes.is_empty()).then(|| {
                    (
                        StatusKey::Origin(path.clone()),
                        error.clone(),
                        Some(Location::Nodes(self.document.nodes_placing(&scenes))),
                    )
                })
            })
            .collect();
        self.errors
            .replace_statuses(|key| matches!(key, StatusKey::Origin(_)), statuses);
    }

    /// Brings each copy of a project's own file whose text changed to the newer version on offer
    /// (`Document::is_own_source_changed`): a file's author changing it is the user acting. A
    /// difference coming only from a library module it imports stays offered, as the library's
    /// own changes are (`314-Library Hot Reload.md`).
    fn update_own_files(&mut self) {
        let updates: Vec<(SceneId, NewVersion)> = (self.origins.updates.iter())
            .filter(|(scene, version)| {
                matches!(version.origin, Origin::File { .. })
                    && !(self.failed_automatic_updates)
                        .contains(&(**scene, version.origin.version_hash()))
                    && self.document.is_own_source_changed(**scene, version)
            })
            .map(|(scene, version)| (*scene, version.clone()))
            .collect();
        for (scene, version) in updates {
            self.update_automatically(scene, version);
        }
    }

    /// Hot reloads the copies of the library's entries the project held at their version just
    /// before the library's latest change (`Document::copies_to_hot_reload`): a library change
    /// made while the project is open is the user acting.
    pub(super) fn hot_reload(&mut self, versions_before: &BTreeMap<LibraryEntryId, u64>) {
        for (scene, version) in
            (self.document).copies_to_hot_reload(&self.scene_library, versions_before)
        {
            self.update_automatically(scene, version);
        }
    }

    /// Brings the copy `scene` to `version`, the newer version of its origin, for every UiNode
    /// running it (`Document::update_edits`), off the undo history: undo never steps through
    /// each save of a file being edited. One that fails is reported once per version.
    fn update_automatically(&mut self, scene: SceneId, version: NewVersion) {
        let version_hash = version.origin.version_hash();
        let mut changes = ParticleChanges::default();
        let applied = self
            .document
            .update_edits(scene, version, &self.scene_library)
            .and_then(|edits| {
                for edit in &edits {
                    self.document.note_particle_change(edit, &mut changes);
                }
                self.document.apply_unrecorded(edits)
            });
        let name = self
            .document
            .scene(scene)
            .map_or_else(String::new, |scene| scene.name().to_owned());
        if let Err(error) = applied {
            self.failed_automatic_updates.insert((scene, version_hash));
            self.errors.report(
                error.context(format!("could not take the newer version of '{name}'")),
                None,
            );
            return;
        }
        // Landed: what fails from here is settling what it leaves the
        // particle scenes, as a command's edits end. A rule changed is the
        // most recent change: what conflicts with its UiNodes is turned off
        // too, and a filter they no longer take - their rule become a
        // spawner - cleared, and the user told - the project then saved as
        // modified, at its opening too.
        let settled = (self.document)
            .settle_particle_changes(&changes, |document, edits| document.apply_unrecorded(edits));
        match settled {
            Ok(notices) => {
                for notice in notices {
                    self.toasts.notice(notice);
                }
            }
            Err(error) => self.errors.report(
                error.context(format!(
                    "could not adapt the particle scenes to the newer version of '{name}'"
                )),
                None,
            ),
        }
    }

    /// One status per file the project misses, on the UiNodes using it, and
    /// none for the others.
    fn report_missing_files(&mut self) {
        let statuses = self.origins.missing.iter().filter_map(|asset| {
            let file = self.document.asset(*asset)?;
            let path = match &file.file {
                AssetFile::Stored { .. } => {
                    file.copy_from.clone().unwrap_or_else(|| file.path(*asset))
                }
                AssetFile::Linked { absolute, .. } => absolute.clone(),
            };
            let users: Vec<SceneId> = self
                .document
                .copies_and_tables()
                .filter(|(_, scene)| scene.assets().contains(asset))
                .map(|(id, _)| id)
                .collect();
            let nodes = self.document.nodes_placing(&users);
            let error = user_error!("the file '{}' is missing", utils::display_filename(&path));
            let linker = match &file.file {
                AssetFile::Linked {
                    linked_on: machine_id,
                    ..
                } if *machine_id != self.settings.machine_id => {
                    self.document.person_on(machine_id)
                }
                _ => None,
            };
            let error = match linker {
                Some(linker) => error.fix(format!(
                    "{} linked it, and copies it into the project once their Coollab sees it is missing",
                    linker.name
                )),
                None => {
                    error.fix("put it back, or find where it went: Locate... in the Project tab")
                }
            };
            Some((
                StatusKey::MissingFile(*asset),
                error,
                Some(Location::Nodes(nodes)),
            ))
        });
        let statuses: Vec<_> = statuses.collect();
        self.errors
            .replace_statuses(|key| matches!(key, StatusKey::MissingFile(_)), statuses);
    }
}
