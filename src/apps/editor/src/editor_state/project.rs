//! Switching the editor to another project, and the steps of saving it that
//! need the editor: what the tasks in `project` call on the Main lane.

use super::EditorState;
use crate::command::History;
use crate::document::{Document, Edit, SceneId};
use crate::import_prompt::LargeImport;
use crate::node_graph::NodeGraphState;
use crate::project::PlaceAt;
use crate::project::{CopyAssetFiles, Project, SavingAs, UnsavedChanges, files_to_check};
use compiler_frontend::scene_library::NodeDefinition;
use loro::{LoroDoc, VersionVector};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{Error, Result};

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
