//! The open project's other sessions: watching their files, merging what
//! they wrote into the document, and ending this session. What
//! `project::sessions`' tasks call on the Main lane.

use super::EditorState;
use crate::project::{DeleteCovered, ReadFromOthers};
use loro::VersionVector;
use std::path::Path;
use utils::foldwatch;

impl EditorState {
    /// Watches the other sessions with `watcher`, unless the session `session`
    /// of the project in `folder` is not the open one any more.
    pub fn watch_sessions(&mut self, folder: &Path, session: &str, watcher: foldwatch::Watcher) {
        let Some(own) = self.projects.session_mut(folder, session) else {
            return;
        };
        if let Err(error) = own.watch(&self.tasks, folder, watcher) {
            self.errors.report(error, None);
        }
    }

    /// Takes what other sessions wrote: their changes show at once and never
    /// join an undo step of ours, what they and we changed at once is offered
    /// to settle, and their heartbeats say who is here.
    pub fn merge_sessions(&mut self, read: ReadFromOthers) {
        let ReadFromOthers {
            records,
            heartbeats,
            failure,
        } = read;
        if let Some(error) = failure {
            self.errors.report(error, None);
        }
        if let Some(project) = &mut self.projects.current {
            for (session, heartbeat) in heartbeats {
                project.session_mut().heard_from(session, heartbeat);
            }
        }
        if !records.is_empty() {
            // TODO(Multi-User) Loro's undo manager closes the open group by
            // itself only when an import overlaps what it holds, so this also
            // ends my gesture for a teammate's change elsewhere: decide
            // whether that change should leave it open.
            self.history.end_gesture();
            match self.document.import_finding_conflicts(&records) {
                Ok(found) => {
                    if let Some(project) = &mut self.projects.current {
                        project.session_mut().found_conflicts(found);
                    }
                }
                Err(error) => self.errors.report(
                    error.fix("the project may need to be opened again to show them"),
                    None,
                ),
            }
            // Merging another session's edits may leave a filter on a rule that became a
            // spawner.
            let cleared = self.document.edits_clearing_untaken_filters();
            match self.document.apply_unrecorded(cleared.edits) {
                Ok(()) => {
                    if let Some(notice) = cleared.notice {
                        self.toasts.notice(notice);
                    }
                }
                Err(error) => self.errors.report(
                    error.context("could not remove the filters merged onto what takes none"),
                    None,
                ),
            }
            // A scene given a Table input by another session, which this one places.
            if let Err(error) = (self.document)
                .converge_owned_nodes_and_tables_unrecorded(Some(&self.scene_library))
            {
                self.errors.report(
                    error.context("could not create the tables of the nodes merged in"),
                    None,
                );
            }
            self.share_missing_files();
        }
        self.update_session();
    }

    /// One of the others may have gone stale since the session `session` of
    /// the project in `folder` last looked.
    pub fn sessions_changed(&mut self, folder: &Path, session: &str) {
        if self.projects.session_mut(folder, session).is_some() {
            self.update_session();
        }
    }

    /// Brings the session up to date with what the others said
    /// (`Project::update_session`), deleting what a finished consolidation
    /// covers.
    pub(super) fn update_session(&mut self) {
        let Some(project) = &mut self.projects.current else {
            return;
        };
        let covered = project
            .update_session(&self.tasks, &self.document)
            .and_then(|covered| match covered {
                Some(files) => self.tasks.spawn(DeleteCovered { files }).map(drop),
                None => Ok(()),
            });
        if let Err(error) = covered {
            self.errors.report(error, None);
        }
    }

    /// The version of the document this session holds: what its heartbeats
    /// acknowledge.
    pub fn document_version(&self) -> VersionVector {
        self.document.loro().oplog_vv()
    }

    /// Ends the open project's session and writes its view (`Project::end`): as the editor
    /// quits, or another project takes its place.
    pub(super) fn end_session(&mut self) {
        let view = self.view();
        let Some(project) = &mut self.projects.current else {
            return;
        };
        if let Err(error) = project.end(&self.tasks, &view) {
            self.errors.report(error, None);
        }
    }
}
