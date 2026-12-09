//! Applying the library files a reload read: hot reload, and the statuses it leaves.

use super::EditorState;
use crate::errors::StatusKey;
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
    }

    /// The status each of `changes` leaves its file: a file that loads with warnings keeps them,
    /// as one that does not load keeps its error, also shown as a toast - the user is writing it
    /// in another window; a sidecar has a status of its own.
    fn set_library_file_statuses(&mut self, changes: &[LibraryFileChange]) {
        for change in changes {
            let is_toasted = matches!(
                change,
                LibraryFileChange::Invalid { .. } | LibraryFileChange::Misnamed { .. }
            );
            let (key, problem) = match change {
                LibraryFileChange::Upsert { entry, warnings } => (
                    StatusKey::LibraryFile(entry.location().clone()),
                    Error::merged(
                        format!(
                            "the library file '{}' loaded with warnings",
                            entry.location()
                        ),
                        warnings.clone(),
                    ),
                ),
                LibraryFileChange::Remove(location) => {
                    (StatusKey::LibraryFile(location.clone()), None)
                }
                LibraryFileChange::Invalid {
                    location, error, ..
                } => (
                    StatusKey::LibraryFile(location.clone()),
                    Some(error.clone()),
                ),
                LibraryFileChange::Sidecar { location, sidecar } => (
                    StatusKey::LibrarySidecar(location.clone()),
                    sidecar.as_ref().err().cloned(),
                ),
                LibraryFileChange::Misnamed { path, error } => {
                    (StatusKey::LibraryFileName(path.clone()), error.clone())
                }
            };
            match problem {
                Some(problem) if is_toasted => {
                    self.errors.set_status_with_toast(key, problem, None);
                }
                Some(problem) => self.errors.set_status(key, problem, None),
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
