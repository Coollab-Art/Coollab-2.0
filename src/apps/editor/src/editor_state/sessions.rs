//! The open project's other sessions: watching their segments, and merging
//! what they wrote into the document. What `project::sessions`' tasks call on
//! the Main lane.

use super::EditorState;
use crate::project::{
    DeleteCovered, ReadFromOthers, ReadSessions, SayGoodbye, StartWatchingSessions, WriteHeartbeats,
};
use crate::watching::keep_watching;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::foldwatch;

/// The project folder and session watched, and their watcher once built.
pub(super) type SessionWatch = (PathBuf, String, Option<Arc<foldwatch::Watcher>>);

impl EditorState {
    /// Watches the open project's other sessions, anew when the project or
    /// this session changed: a project opened, saved elsewhere.
    pub(super) fn refresh_session_watch(&mut self) {
        let Some(project) = &self.projects.current else {
            self.session_watch = None;
            return;
        };
        let is_watched = self
            .session_watch
            .as_ref()
            .is_some_and(|(folder, session, _)| {
                folder == project.folder() && session == project.session()
            });
        if is_watched {
            return;
        }
        let (folder, session) = (project.folder().to_owned(), project.session().to_owned());
        // The previous watcher stops with its last owner, the previous
        // heartbeats once they see another session is current.
        self.session_watch = Some((folder.clone(), session.clone(), None));
        let spawned = self
            .tasks
            .spawn(WriteHeartbeats {
                folder: folder.clone(),
                session: session.clone(),
            })
            .and_then(|_| self.tasks.spawn(StartWatchingSessions { folder, session }));
        if let Err(error) = spawned {
            self.errors.report(error, None);
        }
    }

    /// The snapshots the document holds, for the heartbeat of the session
    /// `session` of the project in `folder`; `None` once another project or
    /// session is open.
    pub fn held_snapshots(&self, folder: &Path, session: &str) -> Option<Vec<String>> {
        self.projects
            .current
            .as_ref()
            .filter(|project| project.folder() == folder && project.session() == session)
            .map(|project| project.held_snapshots().to_vec())
    }

    /// Tells the other sessions this one is leaving the open project: once,
    /// as the editor quits or opens another project.
    pub(super) fn say_goodbye(&mut self) {
        let Some(project) = &self.projects.current else {
            return;
        };
        let leaving = (project.folder().to_owned(), project.session().to_owned());
        if self.said_goodbye.as_ref() == Some(&leaving) {
            return;
        }
        let (folder, session) = leaving.clone();
        self.said_goodbye = Some(leaving);
        if let Err(error) = self.tasks.spawn(SayGoodbye { folder, session }) {
            self.errors.report(error, None);
        }
    }

    /// Deletes what a consolidation covers once every other session still
    /// here holds its snapshot. Once a frame: a session going stale lets it
    /// happen as surely as one acknowledging.
    pub(super) fn finish_consolidations(&mut self) {
        let Some(project) = &self.projects.current else {
            return;
        };
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.consolidations)
            .into_iter()
            .partition(|consolidation| project.all_hold(&consolidation.snapshot));
        self.consolidations = waiting;
        for consolidation in done {
            if let Err(error) = self.tasks.spawn(DeleteCovered {
                files: consolidation.covers,
            }) {
                self.errors.report(error, None);
            }
        }
    }

    /// Starts watching the other sessions of the project in `folder` with
    /// `watcher`, unless another project or session is open by now.
    pub fn watch_sessions(
        &mut self,
        folder: PathBuf,
        session: String,
        watcher: foldwatch::Watcher,
    ) {
        let Some((wanted_folder, wanted_session, installed)) = &mut self.session_watch else {
            return;
        };
        if *wanted_folder != folder || *wanted_session != session {
            return;
        }
        let watcher = Arc::new(watcher);
        let watching = keep_watching(
            &self.tasks,
            &watcher,
            "the project's other sessions",
            move |watcher| ReadSessions {
                watcher,
                session: session.clone(),
            },
        );
        match watching {
            Ok(()) => *installed = Some(watcher),
            Err(error) => self.errors.report(error, None),
        }
    }

    /// Takes what other sessions wrote: their changes show at once, never
    /// join an undo step of ours, and are never written into our segment;
    /// their heartbeats say who is here.
    pub fn merge_sessions(&mut self, read: ReadFromOthers) {
        let ReadFromOthers {
            records,
            snapshots,
            heartbeats,
            failure,
        } = read;
        if let Some(error) = failure {
            self.errors.report(error, None);
        }
        if let Some(project) = &mut self.projects.current {
            for (session, heartbeat) in heartbeats {
                project.heard_from(session, heartbeat);
            }
            for snapshot in snapshots {
                project.holds(snapshot);
            }
        }
        if records.is_empty() {
            return;
        }
        self.history.end_gesture();
        match self.document.import_finding_conflicts(&records) {
            Ok(_) => self.projects.others_merged(&self.document),
            Err(error) => self.errors.report(
                error.fix("the project may need to be opened again to show them"),
                None,
            ),
        }
    }
}
