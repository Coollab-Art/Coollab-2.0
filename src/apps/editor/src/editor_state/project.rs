//! Switching the editor to another project, and the steps of saving it that
//! need the editor: what the tasks in `project` call on the Main lane.

use super::EditorState;
use crate::cleanup_prompt::Cleanup;
use crate::command::History;
use crate::command::commands::scene::UpdateFromOrigin;
use crate::document::AssetId;
use crate::document::{Document, Edit, SceneId};
use crate::errors::{Location, StatusKey};
use crate::import_prompt::LargeImport;
use crate::node_graph::NodeGraphState;
use crate::project::PlaceAt;
use crate::project::{
    Check, CopyAssetFiles, Origins, Project, SavingAs, UnsavedChanges, files_to_check, gather,
};
use compiler_frontend::scene_library::NodeDefinition;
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
        definitions: BTreeMap<u64, Result<NodeDefinition>>,
        warnings: Vec<Error>,
    ) -> Result<()> {
        let mut document = Document::from_loro(loro, definitions)?;
        let written = document.loro().oplog_vv();
        // A project always has a scene to place nodes in. Made after
        // `written`, so it is saved, and before the history, so it can't be
        // undone.
        if document.scene_count() == 0 {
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
        self.checked_asset_files.clear();
        self.projects.current = Some(project);
        for warning in warnings {
            self.errors.report(warning, None);
        }
        Ok(())
    }

    /// Copies into the project the files its stored assets name, those not
    /// checked yet: what an edit that adds or updates one leaves to do.
    pub(super) fn copy_asset_files(&mut self) {
        self.copying_asset_files
            .retain(|copying| !copying.is_finished());
        let Some(project) = &self.projects.current else {
            return;
        };
        let files = files_to_check(
            &self.document,
            project.folder(),
            &mut self.checked_asset_files,
        );
        if files.is_empty() {
            return;
        }
        match self.tasks.spawn(CopyAssetFiles { files }) {
            Ok(copying) => self.copying_asset_files.push(copying),
            Err(error) => self.errors.report(error, None),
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

    /// Takes what a check of the project's files found: the updates to offer
    /// - taken at once for a scene that follows its origin - and the files
    /// gone. A linked file that changed is read again.
    pub fn origins_checked(&mut self, found: Origins, links_changed: bool) {
        if links_changed {
            self.recompile();
        }
        let library_updates = self.document.outdated_copies(&self.scene_library);
        let following: Vec<SceneId> = found
            .updates
            .keys()
            .chain(&library_updates)
            .filter(|scene| self.document.follows_origin(**scene))
            .copied()
            .collect();
        for scene in following {
            self.push_command(UpdateFromOrigin { scene });
        }
        self.report_missing_files(&found.missing);
        self.origins = found;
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
