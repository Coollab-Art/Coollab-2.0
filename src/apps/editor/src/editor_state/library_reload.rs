//! Applying the library files a reload read: hot reload, and the statuses it leaves.

use super::EditorState;
use crate::errors::{Errors, Location, StatusKey};
use crate::scene_library::apply_library_file_changes;
use coollab_scenes::{ImportIndex, LibraryFileChange, LibraryModules};
use std::sync::Arc;
use utils::Error;

impl EditorState {
    /// Applies the library files read and parsed since the last time, added,
    /// changed or removed on disk, and records whether the folder could be
    /// watched as the `LibraryFolder` status; the project's copies current
    /// with the entries just before take their new versions - hot reload
    /// (`314-Library Hot Reload.md`). What `StartWatchingLibraryFiles` and
    /// `ReloadLibraryFiles` do on the Main lane, once the slow part is done.
    pub fn apply_library_reload(
        &mut self,
        changes: Vec<LibraryFileChange>,
        watch_failure: Option<Error>,
    ) {
        self.errors
            .set_status_from(StatusKey::LibraryFolder, watch_failure.map_or(Ok(()), Err));
        if changes.is_empty() {
            return;
        }
        self.set_library_file_statuses(&changes);
        let moved = apply_library_file_changes(&mut self.scene_library, changes);
        self.set_library_ids_status();
        // The project runs its own copies: a library file it copied shows an
        // update on the UiNodes using it, which the user accepts or not - unless
        // the copy was current with it until now.
        if !moved.is_empty() {
            self.hot_reload(&moved);
        }
        // What waited for an entry the library did not hold yet - a layer's transition and blend,
        // a default function - is placed now, off the undo history.
        let converged =
            (self.document).converge_placements_and_tables_unrecorded(Some(&self.scene_library));
        if let Err(error) = converged {
            let error = error.context("placing the defaults the library now holds");
            self.errors.report(error, None);
        }
    }

    /// The status each of `changes` leaves its file ([`LibraryFileChange::problem`]): a file that
    /// does not load - an entry's, its sidecar's - is also a toast; a file that loads with
    /// warnings is only a status.
    fn set_library_file_statuses(&mut self, changes: &[LibraryFileChange]) {
        type SetStatus = fn(&mut Errors, StatusKey, Error, Option<Location>);
        for change in changes {
            let (key, set): (StatusKey, SetStatus) = match change {
                LibraryFileChange::Upsert { entry, .. } => (
                    StatusKey::LibraryFile(entry.location().clone()),
                    Errors::set_status,
                ),
                LibraryFileChange::Remove(location) => {
                    (StatusKey::LibraryFile(location.clone()), Errors::set_status)
                }
                LibraryFileChange::Invalid { location, .. } => (
                    StatusKey::LibraryFile(location.clone()),
                    Errors::set_status_with_toast,
                ),
                LibraryFileChange::Sidecar { location, .. } => (
                    StatusKey::LibrarySidecar(location.clone()),
                    Errors::set_status_with_toast,
                ),
                LibraryFileChange::Misnamed { path, .. } => (
                    StatusKey::MisnamedLibraryFile(path.clone()),
                    Errors::set_status_with_toast,
                ),
            };
            match change.problem() {
                Some(problem) => set(&mut self.errors, key, problem, None),
                None => self.errors.clear_status(&key),
            }
        }
    }

    /// The `LibraryIds` status: the ids two library entries share.
    fn set_library_ids_status(&mut self) {
        (self.errors).set_status_from(StatusKey::LibraryIds, self.scene_library.verify_ids());
    }

    /// What a reload reads the library's entries against: a snapshot of its
    /// modules and of who imports them (`SceneLibrary::modules`,
    /// `SceneLibrary::import_index`).
    pub fn library_imports(&self) -> (Arc<LibraryModules>, Arc<ImportIndex>) {
        (
            self.scene_library.modules().clone(),
            self.scene_library.import_index().clone(),
        )
    }
}
