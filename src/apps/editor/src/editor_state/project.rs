//! Switching the editor to another project, and the steps of saving it that
//! need the editor: what the tasks in `project` call on the Main lane.

use super::EditorState;
use crate::cleanup_prompt::Cleanup;
use crate::command::History;
use crate::document::{AssetId, Document, Edit, Person, SceneDefinition, SceneId};
use crate::import_prompt::LargeImport;
use crate::node_graph::NodeGraphState;
use crate::project::{Opened, Origins, PlaceAt, Project, SavingAs, UnsavedChanges, session};
use loro::VersionVector;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::Result;

impl EditorState {
    /// Replaces the document with the project in `folder`, which holds
    /// `loro`, and tells the user `warnings`.
    pub fn install_project(
        &mut self,
        folder: PathBuf,
        is_untitled: bool,
        opened: Opened,
        definitions: BTreeMap<SceneId, SceneDefinition>,
    ) -> Result<()> {
        let Opened {
            id,
            loro,
            warnings,
            snapshots,
            heartbeats,
            consolidation,
        } = opened;
        self.say_goodbye();
        let mut document = Document::from_loro(loro, definitions)?;
        let written = document.loro().oplog_vv();
        // Who this session is, for the others; and a scene to place nodes
        // in, which a project always has. Made after `written`, so they are
        // saved, and before the history, so they can't be undone.
        Edit::RecordSession {
            session: session(document.loro()),
            person: Person {
                name: self.settings.person(),
                machine_id: self.settings.machine_id.clone(),
            },
        }
        .apply(&mut document)?;
        if document.graph_scene_count() == 0 {
            Edit::AddScene {
                id: SceneId::new()?,
                name: "Scene 1".to_owned(),
            }
            .apply(&mut document)?;
        }
        document.commit(None);
        let mut project = Project::new(folder, is_untitled, id, &document, written, snapshots);
        for (session, heartbeat) in heartbeats {
            project.heard_from(session, heartbeat);
        }
        self.consolidations = consolidation.into_iter().collect();
        self.claimed.clear();
        self.shared_files_checked_at = None;
        self.settings.remember_project(project.folder(), None)?;
        self.history = History::new(&document);
        self.document = document;
        // What it showed was the other project's.
        self.node_graph = NodeGraphState::new();
        self.copied_assets.clear();
        self.copies_looked_for_at = None;
        self.project_watch = None;
        self.watch_looked_for_at = None;
        self.origins = Origins::default();
        self.projects.current = Some(project);
        for warning in warnings {
            self.errors.report(warning, None);
        }
        Ok(())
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
        snapshot: String,
    ) -> Result<()> {
        self.settings
            .remember_project(&folder, moved_from.as_deref())?;
        self.consolidations.clear();
        self.projects.current = Some(Project::new(
            folder,
            false,
            id,
            &self.document,
            written,
            vec![snapshot],
        ));
        Ok(())
    }
}
