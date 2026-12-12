//! What one user last saw of a project, kept on their machine and never in its document, which
//! its collaborators share: where the preview's time stood and how it played. Reopening the
//! project comes back to it. Per machine: the same person on two machines finds each one's own.

use crate::editor_state::Playback;
use persistence::Migration;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use utils::Result;

const MIGRATIONS: &[Migration] = &[];

/// The home of every view state a project keeps per user: the canvas's pan and zoom can join it
/// (`354-Preview Playback.md`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ProjectView {
    pub preview: PreviewView,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PreviewView {
    pub time_in_nanoseconds: i64,
    pub playback: Playback,
}

/// The view of the project `project_id` saved under `views_folder`; `None` for a project never
/// opened on this machine.
pub fn read_view(views_folder: &Path, project_id: &str) -> Result<Option<ProjectView>> {
    persistence::read_versioned(&view_file(views_folder, project_id), MIGRATIONS)
}

pub fn encode_view(view: &ProjectView) -> Result<Vec<u8>> {
    persistence::encode_versioned(MIGRATIONS, view)
}

/// Named by a hash of the id, which a manifest edited by hand could make any text, a path
/// separator included.
pub fn view_file(views_folder: &Path, project_id: &str) -> PathBuf {
    views_folder.join(format!("{:016x}.json5", utils::stable_hash(project_id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The format of the first version, which every later one must read.
    #[test]
    fn version_1_still_reads() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        let view: ProjectView =
            persistence::read_versioned(&fixtures.join("project_view.v1.json5"), MIGRATIONS)
                .unwrap()
                .unwrap();
        assert_eq!(
            view,
            ProjectView {
                preview: PreviewView {
                    time_in_nanoseconds: 821_280_000_000,
                    playback: Playback {
                        playing: false,
                        speed: 0.5,
                    },
                },
            }
        );
    }
}
