//! Switching the editor to another project, and the steps of saving it that
//! need the editor: what the tasks in `project` call on the Main lane.

use super::PreviewClock;
use super::{EditorState, NEW_PROJECT_TEMPLATE};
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
use crate::settings::SaveSettingsFile;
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
    /// playing as it did.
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
        let mut document = Document::from_loro(loro, derived)?;
        let written = document.own_change_count();
        // Who this session is, for the others; a scene to place UiNodes in,
        // which a project always has; and the filters its UiNodes do not
        // take cleared. Made after `written`, so they are saved, and off the
        // history, so they can't be undone.
        let session_name = session(document.loro());
        let cleared = document.edits_clearing_untaken_filters();
        let mut first = vec![Edit::RecordSession {
            session: session_name.clone(),
            person: self.me(),
        }];
        first.extend(cleared.edits);
        if document.authored_scene_count() == 0 {
            let (id, name) = (new_scene_id()?, "Scene 1".to_owned());
            first.extend(graph_scene_edits(
                id,
                name,
                NEW_PROJECT_TEMPLATE,
                &mut self.node_ids,
            ));
        }
        document.apply_unrecorded(first)?;
        document.converge_owned_nodes_and_tables_unrecorded(Some(&self.scene_library))?;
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
            folder,
            folder_state,
            is_untitled,
            id,
            session,
            written,
            self.tasks.now(),
        );
        // A project not on disk is not one to open again yet.
        if on_disk {
            self.settings.remember_project(project.folder(), None)?;
        }
        self.flush_view();
        self.end_session();
        self.history = History::new(&document);
        self.document = document;
        // What it showed was the other project's.
        self.node_graph = NodeGraphState::new();
        // Its first compile takes no state from the other project's, and
        // happens even when the same project is opened again.
        self.drop_simulation();
        let PreviewView {
            time_in_nanoseconds,
            playback,
        } = view.preview;
        self.gpu_lane.clock = PreviewClock::starting_at(time_in_nanoseconds, playback);
        self.saved_view = view;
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
    fn view(&self) -> ProjectView {
        let clock = &self.gpu_lane.clock;
        ProjectView {
            preview: PreviewView {
                time_in_nanoseconds: clock.time_in_nanoseconds(),
                playback: clock.playback,
            },
        }
    }

    /// Where the open project's view goes, and its content: `None` while its folder is not
    /// created.
    pub(super) fn encoded_view(&self) -> Result<Option<(PathBuf, Vec<u8>)>> {
        let Some(path) = self.projects.view_file() else {
            return Ok(None);
        };
        Ok(Some((path, encode_view(&self.view())?)))
    }

    /// Has the open project's view saved when it changed. Once a frame. A playing preview's time
    /// is no change of its own: armed again each frame it moves, the save never settled, which
    /// held the app's exit and every test waiting for the editor to settle. That time is saved
    /// with the next change, a pause included, and when the project closes or the app quits.
    pub(super) fn save_view_soon(&mut self) {
        if self.is_quitting() {
            if !self.view_flushed_on_quit {
                self.view_flushed_on_quit = true;
                self.flush_view();
            }
            return;
        }
        let view = self.view();
        // Armed again once the folder is created, the view differing still.
        if same_but_for_a_playing_time(view, self.saved_view)
            || self.projects.view_file().is_none()
        {
            return;
        }
        self.saved_view = view;
        if let Err(error) = self.view_saver.arm() {
            self.errors.report(
                error.internal_context("the view of the project could not be scheduled for saving"),
                None,
            );
        }
    }

    /// Writes the view of the project being closed now, when it differs from what was saved or a
    /// save is pending: the saver writes the file of the project open when it runs.
    fn flush_view(&mut self) {
        if self.view() == self.saved_view && !self.view_saver.is_armed() {
            return;
        }
        let flushed = self.encoded_view().and_then(|encoded| {
            let Some((path, bytes)) = encoded else {
                return Ok(());
            };
            let save = SaveSettingsFile::holding("view of the project", path, bytes);
            self.tasks.spawn(save).map(drop)
        });
        self.saved_view = self.view();
        if let Err(error) = flushed {
            self.errors.report(
                error.context("could not save where the preview was in the project closed"),
                None,
            );
        }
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
            folder,
            FolderState::Created,
            false,
            id,
            session,
            written,
            self.tasks.now(),
        ));
        // A copy is a project of its own, whose view no file holds yet.
        self.view_saver
            .arm()
            .internal_context("the view of the project could not be scheduled for saving")?;
        Ok(())
    }

    /// The files the preview reads by a relative path are relative to the
    /// open project's folder.
    fn make_current(&mut self, project: Project) {
        self.gpu_lane.runtime.set_files_root(project.folder());
        self.projects.current = Some(project);
    }
}

/// Whether `view` differs from `saved` only by the time of a preview playing in both.
fn same_but_for_a_playing_time(view: ProjectView, saved: ProjectView) -> bool {
    let playing = view.preview.playback.playing && saved.preview.playback.playing;
    let mut at_the_saved_time = view;
    at_the_saved_time.preview.time_in_nanoseconds = saved.preview.time_in_nanoseconds;
    view == saved || (playing && at_the_saved_time == saved)
}
