//! Switching the editor to another project, and the steps of saving it that
//! need the editor: what the tasks in `project` call on the Main lane.

use super::EditorState;
use crate::cleanup_prompt::Cleanup;
use crate::command::{FOLLOWED_ORIGIN, History};
use crate::document::{
    AssetId, Document, Edit, NewVersion, Scene, SceneDefinition, SceneId,
};
use crate::errors::{Location, StatusKey};
use crate::import_prompt::LargeImport;
use crate::node_graph::NodeGraphState;
use crate::project::PlaceAt;
use crate::project::{
    Check, CopyAssetFiles, Project, SavingAs, UnsavedChanges, files_to_copy, gather,
};
use loro::{LoroDoc, VersionVector};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use utils::{Error, Result, user_error};

impl EditorState {
    /// Replaces the document with the project in `folder`, which holds
    /// `loro`, and tells the user `warnings`.
    pub fn install_project(
        &mut self,
        folder: PathBuf,
        is_untitled: bool,
        id: String,
        loro: LoroDoc,
        definitions: BTreeMap<SceneId, SceneDefinition>,
        warnings: Vec<Error>,
    ) -> Result<()> {
        let mut document = Document::from_loro(loro, definitions)?;
        let written = document.loro().oplog_vv();
        // A project always has a scene to place nodes in. Made after
        // `written`, so it is saved, and before the history, so it can't be
        // undone.
        if document.graph_scene_count() == 0 {
            Edit::AddScene {
                id: SceneId::new()?,
                name: "Scene 1".to_owned(),
            }
            .apply(&mut document)?;
            document.commit(None);
        }
        let project = Project::new(folder, is_untitled, id, &document, written);
        self.settings.remember_project(project.folder(), None)?;
        self.history = History::new(&document);
        self.document = document;
        // What it showed was the other project's.
        self.node_graph = NodeGraphState::new();
        self.copied_assets.clear();
        self.copies_looked_for_at = None;
        self.projects.current = Some(project);
        for warning in warnings {
            self.errors.report(warning, None);
        }
        Ok(())
    }

    /// Copies into the project the files its stored assets name, those added
    /// or updated since the last look: what an edit that adds or updates one
    /// leaves to do. Looks again only once the document changed, or a file
    /// went missing.
    pub(super) fn copy_asset_files(&mut self) {
        self.copying_asset_files
            .retain(|copying| !copying.is_finished());
        let Some(project) = &self.projects.current else {
            return;
        };
        let revision = self.document.revision();
        if self.copies_looked_for_at == Some(revision) {
            return;
        }
        self.copies_looked_for_at = Some(revision);
        let files = files_to_copy(&self.document, project.folder(), &mut self.copied_assets);
        if files.is_empty() {
            return;
        }
        match self.tasks.spawn(CopyAssetFiles { files }) {
            Ok(copying) => self.copying_asset_files.push(copying),
            Err(error) => self.errors.report(error, None),
        }
    }

    /// Forgets that `assets` were copied in, so the next look tries again.
    pub fn copies_failed(&mut self, assets: Vec<AssetId>) {
        for asset in assets {
            self.copied_assets.remove(&asset);
        }
    }

    /// Asks the user what to do with the `large` files of an import of
    /// `paths`, which the answer resumes.
    pub fn ask_about_large_files(
        &mut self,
        paths: Vec<PathBuf>,
        large: Vec<PathBuf>,
        place_at: Option<PlaceAt>,
    ) {
        self.large_import = Some(LargeImport {
            paths,
            large,
            place_at,
        });
    }

    /// What the next check of the project's files looks at; `None` with no
    /// project open.
    pub fn origins_to_check(&self) -> Option<Check> {
        let project = self.projects.current.as_ref()?;
        Some(gather(&self.document, project.folder()))
    }

    /// Takes what a check of the project's files found: the newer versions of
    /// the files scenes came from, and the files gone. A linked file that
    /// changed is read again.
    pub fn origins_checked(
        &mut self,
        (file_updates, missing): (BTreeMap<SceneId, NewVersion>, BTreeSet<AssetId>),
        links_changed: bool,
    ) {
        if links_changed {
            self.recompile();
        }
        self.report_missing_files(&missing);
        self.origins.files_checked(file_updates, missing);
    }

    /// Brings the updates on offer in line with the document, the library and
    /// the files, and takes those of the scenes that follow their origin.
    pub(super) fn refresh_origins(&mut self) {
        if self.origins.refresh(&self.document, &self.scene_library) {
            self.follow_origins();
        }
    }

    /// Updates each scene that follows its origin to the newer version on
    /// offer, off the undo history: undo never steps through each save of
    /// an image being painted. One that fails is reported once per version.
    fn follow_origins(&mut self) {
        let following: Vec<(SceneId, NewVersion)> = self
            .origins
            .updates
            .iter()
            .filter(|(scene, version)| {
                self.document
                    .scene(**scene)
                    .is_some_and(Scene::follows_origin)
                    && !self
                        .failed_follows
                        .contains(&(**scene, version.origin.content_hash()))
            })
            .map(|(scene, version)| (*scene, version.clone()))
            .collect();
        for (scene, version) in following {
            let content_hash = version.origin.content_hash();
            let before = self.document.loro().oplog_frontiers();
            let applied = self
                .document
                .update_edits(scene, version)
                .and_then(|edits| {
                    edits
                        .into_iter()
                        .try_for_each(|edit| edit.apply(&mut self.document))
                });
            match applied {
                Ok(()) => self.document.commit(Some(FOLLOWED_ORIGIN)),
                Err(error) => {
                    self.failed_follows.insert((scene, content_hash));
                    let name = self
                        .document
                        .scene(scene)
                        .map_or_else(String::new, |scene| scene.name().to_owned());
                    let error = match self.document.revert_to(&before, FOLLOWED_ORIGIN) {
                        Ok(()) => error,
                        Err(revert_error) => revert_error,
                    };
                    self.errors.report(
                        error.context(format!("could not follow the newer version of '{name}'")),
                        None,
                    );
                }
            }
        }
    }

    /// A status on each node whose file is nowhere, and none on the others.
    fn report_missing_files(&mut self, missing: &BTreeSet<AssetId>) {
        let mut missing_nodes = BTreeMap::new();
        for (node, graph_node) in self.document.nodes() {
            for scene in graph_node.payload.scenes() {
                let gone = self
                    .document
                    .assets_of(scene)
                    .into_iter()
                    .any(|asset| missing.contains(&asset));
                if gone {
                    let name = self.document.catalog().name(scene).to_owned();
                    missing_nodes.insert(node, name);
                }
            }
        }
        let cleared: Vec<StatusKey> = self
            .errors
            .statuses()
            .filter_map(|(key, _)| match key {
                StatusKey::MissingFile(node) if !missing_nodes.contains_key(node) => {
                    Some(key.clone())
                }
                _ => None,
            })
            .collect();
        for key in cleared {
            self.errors.clear_status(&key);
        }
        for (node, name) in missing_nodes {
            let key = StatusKey::MissingFile(node);
            if self.errors.status(&key).is_none() {
                self.errors.set_status(
                    key,
                    user_error!("the file '{name}' uses is missing")
                        .fix("put it back, or find where it went: Locate... in the Project tab"),
                    Some(Location::Node(node)),
                );
            }
        }
    }

    /// Opens the cleanup dialog, with the size of each asset's file.
    pub fn open_cleanup(&mut self, sizes: BTreeMap<AssetId, u64>) {
        self.cleanup = Some(Cleanup::new(sizes));
    }

    /// Compiles the preview again, however unchanged its graph is: the files
    /// it reads changed.
    pub fn recompile(&mut self) {
        self.last_compiled = None;
    }

    pub fn take_unsaved_changes(&mut self) -> Result<Option<UnsavedChanges>> {
        self.projects.take_unsaved(&self.document)
    }

    pub fn saving_failed(&mut self, segment: &Path, written_before: VersionVector) {
        self.projects.saving_failed(segment, written_before);
    }

    pub fn prepare_save_as(&self) -> Result<SavingAs> {
        self.projects.prepare_save_as(&self.document)
    }

    /// The project now lives in `folder`, which holds the document up to
    /// `written`; what changed since is saved there. `moved_from` is the
    /// untitled folder it left, if it was one.
    pub fn saved_as(
        &mut self,
        moved_from: Option<PathBuf>,
        folder: PathBuf,
        id: String,
        written: VersionVector,
    ) -> Result<()> {
        self.settings
            .remember_project(&folder, moved_from.as_deref())?;
        self.projects.current = Some(Project::new(folder, false, id, &self.document, written));
        Ok(())
    }
}
