//! What one user last saw of a project, kept on their machine and never in its document, which
//! its collaborators share: where the preview's time stood, whether it played, and whether a GPU
//! crash paused it. Reopening the project comes back to it. Per machine: the same person on two machines finds each one's own.
//! The speed is the project's, in its document. The shape saved, converted to and from the
//! preview's clock (`runtime::LiveClock`).

use crate::editor_state::EditorState;
use crate::settings::SaveEditorFile;
use persistence::Migration;
use runtime::LiveClock;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{Coalesce, Tasks, Trigger};
use utils::Result;

const MIGRATIONS: &[Migration] = &[];

/// For the save's task name and its errors.
const WHAT: &str = "view of the project";

/// The home of every view state a project keeps per user: the canvas's pan and zoom can join it
/// (`354-Preview Playback.md`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct ProjectView {
    pub preview: PreviewView,
    /// The GPU crashed rendering the preview, which stays paused, the project reopened included,
    /// until the user resumes it: a scene too heavy for the GPU would crash it again at every
    /// launch.
    #[serde(default)]
    pub preview_crashed_the_gpu: bool,
}

/// Where the preview's time stands, and whether it plays.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct PreviewView {
    pub time_in_nanoseconds: i64,
    pub playback: Playback,
}

/// Whether the preview plays.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Playback {
    pub playing: bool,
}

/// A project never opened on this machine plays.
impl Default for Playback {
    fn default() -> Self {
        Self { playing: true }
    }
}

impl PreviewView {
    /// What `clock` shows now.
    pub fn of(clock: &LiveClock) -> Self {
        Self {
            time_in_nanoseconds: clock.time_in_nanoseconds(),
            playback: Playback {
                playing: clock.is_playing(),
            },
        }
    }

    /// Frame 0 of a clock at this time, playing as this says: where a project reopens.
    pub fn clock(&self, frame_rate_in_hertz: f64) -> LiveClock {
        LiveClock::starting_at(
            self.time_in_nanoseconds,
            self.playback.playing,
            frame_rate_in_hertz,
        )
    }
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

/// What saves the view of the project whose view file is `path` once armed - by the user
/// changing it, never by a time playing on: the view as it is when the save runs, while that
/// project is the open one (`EditorState::view_to_save`).
pub fn view_saver(tasks: &Tasks, path: PathBuf) -> Trigger<SaveEditorFile> {
    Trigger::new(
        tasks,
        // Written a second after a change settles - a time scrubbed - and every
        // few seconds while one goes on.
        Coalesce {
            settle: Duration::from_secs(1),
            min_interval: Duration::ZERO,
            max_delay: Duration::from_secs(5),
        },
        move || {
            let read_at = path.clone();
            SaveEditorFile::new(WHAT, path.clone(), move |editor: &EditorState| {
                editor.view_to_save(&read_at)
            })
        },
    )
}

/// Writes `view` at `path` as it is now: what a project's end saves, the project open after it
/// having another view.
pub fn save_view_now(tasks: &Tasks, path: PathBuf, view: &ProjectView) -> Result<()> {
    let bytes = encode_view(view)?;
    tasks.spawn(SaveEditorFile::new(WHAT, path, move |_: &EditorState| {
        Ok(Some(bytes))
    }))?;
    Ok(())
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
                    playback: Playback { playing: false },
                },
                preview_crashed_the_gpu: false,
            }
        );
    }

    /// Development builds kept the speed per user, before it moved into the document.
    #[test]
    fn a_view_holding_a_speed_still_reads() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("view.json5");
        std::fs::write(
            &path,
            "{version: 1, data: {preview: {time_in_nanoseconds: 5, playback: {playing: false, speed: 0.5}}}}",
        )
        .unwrap();
        let view: ProjectView = persistence::read_versioned(&path, MIGRATIONS)
            .unwrap()
            .unwrap();
        assert!(!view.preview.playback.playing);
    }
}
