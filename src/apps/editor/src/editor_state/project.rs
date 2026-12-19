//! Switching the editor to another project, and the steps of saving it that
//! need the editor: what the tasks in `project` call on the Main lane.

use super::graph::paused_by_a_gpu_crash;
use super::{EditorState, NEW_PROJECT_TEMPLATE, PREVIEW_FRAME_RATE_IN_HERTZ};
use crate::cleanup_prompt::Cleanup;
use crate::command::History;
use crate::document::{AssetId, DerivedEntries, Document, Edit, graph_scene_edits, new_scene_id};
#[cfg(test)]
use crate::document::{AuthoredSceneSpec, SceneId};
use crate::import_prompt::LargeImport;
use crate::node_graph::NodeGraphState;
use crate::placeable::PlaceAt;
use crate::project::LargeFile;
use crate::project::{
    FolderState, Opened, Origins, PreviewView, Project, ProjectView, SavingAs, Session,
    UnsavedChanges, encode_view, session,
};
#[cfg(test)]
use scene_format::EntryMetadata;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use utils::{Error, Result, ResultExt};

impl EditorState {
    /// A node graph holding nothing, off the history, shown: what a test
    /// builds a graph of its own in, which no template makes, and the empty
    /// canvas a test places its UiNodes on beside the project's first scene.
    #[cfg(test)]
    pub fn add_blank_graph_scene(&mut self) -> SceneId {
        let id = new_scene_id().unwrap();
        let name = self
            .document
            .unused_scene_name(|number| format!("Scene {number}"));
        let blank = Edit::AddScene {
            id,
            name,
            spec: AuthoredSceneSpec::Graph,
            metadata: EntryMetadata::default(),
        };
        self.document.apply_unrecorded(vec![blank]).unwrap();
        self.node_graph.show_scene(id);
        id
    }

    /// Replaces the document with the project in `folder`, which holds
    /// `loro`, and tells the user `warnings`. Its preview starts over at the time `view` says,
    /// playing as it did - the project open already, as it is now: the view read from its file
    /// predates it.
    pub fn install_project(
        &mut self,
        folder: PathBuf,
        is_untitled: bool,
        opened: Opened,
        derived: DerivedEntries,
        view: ProjectView,
    ) -> Result<()> {
        let Opened {
            id,
            format: _,
            on_disk,
            loro,
            warnings,
            heartbeats,
            consolidation,
        } = opened;
        let view = match &self.projects.current {
            Some(open) if open.id() == id => self.view(),
            _ => view,
        };
        let mut document = Document::from_loro(loro, derived)?;
        let written = document.own_change_count();
        // A project its document holds nothing of yet: anything ever written, its scenes all
        // deleted included, is no new project.
        let is_new = document.loro().len_ops() == 0;
        // Who this session is, for the others; for a new project, a scene to place UiNodes in;
        // and the filters its UiNodes do not take cleared. Made after `written`, so they are
        // saved, and off the history, so they can't be undone.
        let session_name = session(document.loro());
        let cleared = document.edits_clearing_untaken_filters();
        let mut first = vec![Edit::RecordSession {
            session: session_name.clone(),
            person: self.me(),
        }];
        first.extend(cleared.edits);
        if is_new {
            let (id, name) = (new_scene_id()?, "Scene 1".to_owned());
            first.extend(graph_scene_edits(
                id,
                name,
                NEW_PROJECT_TEMPLATE,
                &mut self.node_ids,
            ));
        }
        document.apply_unrecorded(first)?;
        document.converge_placements_and_tables_unrecorded(Some(&self.scene_library))?;
        let mut session = Session::new(session_name, heartbeats, consolidation);
        let folder_state = if on_disk {
            session.start(&self.tasks, &folder)?;
            FolderState::Created
        } else {
            FolderState::NotCreatedYet {
                opened_with: document.own_change_count(),
            }
        };
        let project = Project::new(
            &self.tasks,
            folder,
            folder_state,
            is_untitled,
            id,
            session,
            written,
            self.tasks.now(),
            &self.projects.views_folder,
        );
        // A project not on disk is not one to open again yet.
        if on_disk {
            self.settings.remember_project(project.folder(), None)?;
        }
        self.end_session();
        self.history = History::new(&document);
        self.document = document;
        // What it showed was the other project's.
        self.node_graph = NodeGraphState::new();
        // Its first compile takes no state from the other project's, and
        // happens even when the same project is opened again.
        self.drop_simulation();
        self.gpu_lane.clock = (view.preview).clock(PREVIEW_FRAME_RATE_IN_HERTZ);
        self.preview_gpu_crash = view
            .preview_crashed_the_gpu
            .then(|| paused_by_a_gpu_crash(None));
        self.brought_in_assets.clear();
        self.bring_ins_looked_for_at = None;
        self.show_every_interface_failure();
        self.project_watch = None;
        self.watch_looked_for_at = None;
        self.origins = Origins::default();
        self.failed_copies_in.clear();
        self.make_current(project);
        self.update_session();
        self.share_missing_files();
        for warning in warnings {
            self.errors.report(warning, None);
        }
        if let Some(notice) = cleared.notice {
            self.toasts.notice(notice);
        }
        Ok(())
    }

    /// Asks the user what to do with the `large` files of an import of
    /// `paths`, which the answer resumes.
    pub fn ask_about_large_files(
        &mut self,
        paths: Vec<PathBuf>,
        large: Vec<LargeFile>,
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
        self.projects.take_unsaved(&self.document, self.tasks.now())
    }

    /// The first save of the project in `folder` created it: it starts
    /// being one to open again.
    pub fn project_created(&mut self, folder: &Path) {
        let created = self
            .projects
            .created(&self.tasks, folder)
            .and_then(|is_open| {
                if is_open {
                    self.settings.remember_project(folder, None)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = created {
            self.errors.report(error, None);
        }
    }

    /// A save of the project in `folder` failed with `error`: reported while
    /// that project is the open one (`Projects::saving_failed`).
    pub fn saving_failed(&mut self, folder: &Path, written_before: i32, error: Error) {
        if self.projects.saving_failed(folder, written_before) {
            self.errors.report(error, None);
        }
    }

    /// What the user sees of the open project now (`project::view`).
    pub(super) fn view(&self) -> ProjectView {
        ProjectView {
            preview: PreviewView::of(&self.gpu_lane.clock),
            preview_crashed_the_gpu: self.preview_gpu_crash.is_some(),
        }
    }

    /// What the view file `path` is to hold now: the open project's view, while `path` is its
    /// view file to save (`Projects::view_file_to_save`); otherwise `None`, its project's end
    /// having saved it.
    pub(crate) fn view_to_save(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        if self.projects.view_file_to_save() != Some(path) {
            return Ok(None);
        }
        encode_view(&self.view())
            .internal_context("could not encode the view of the project")
            .map(Some)
    }

    pub fn prepare_save_as(&self) -> Result<SavingAs> {
        self.projects.prepare_save_as(&self.document)
    }

    /// The project now lives in `folder`, which holds this session's first
    /// `written` changes; what changed since is saved there. `moved_from` is
    /// the untitled folder it left, if it was one.
    pub fn saved_as(
        &mut self,
        moved_from: Option<PathBuf>,
        folder: PathBuf,
        id: String,
        written: i32,
    ) -> Result<()> {
        self.settings
            .remember_project(&folder, moved_from.as_deref())?;
        self.end_session();
        let mut session = Session::new(session(self.document.loro()), Vec::new(), None);
        session.start(&self.tasks, &folder)?;
        if let Some(previous) = &mut self.projects.current {
            session.carry_conflicts(previous.session_mut());
        }
        self.make_current(Project::new(
            &self.tasks,
            folder,
            FolderState::Created,
            false,
            id,
            session,
            written,
            self.tasks.now(),
            &self.projects.views_folder,
        ));
        // A copy is a project of its own, whose view no file holds yet.
        self.projects.view_changed()
    }

    /// The files the preview reads by a relative path are relative to the
    /// open project's folder.
    fn make_current(&mut self, project: Project) {
        self.gpu_lane.runtime.set_files_root(project.folder());
        self.projects.current = Some(project);
    }
}
