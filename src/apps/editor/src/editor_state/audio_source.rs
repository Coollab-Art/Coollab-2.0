//! The project's audio source, driven each frame: a file of the project played on the output
//! device - its playback moved where the preview's clock is moved, and the clock following the
//! time heard while it plays -, or the live input.

use super::EditorState;
use crate::audio_window;
use crate::document::{AssetFile, AudioSource};
use control::{AudioFile, AudioSnapshot, Devices};
use runtime::Clock;
use std::time::Duration;
use utils::{Result, user_error};
use web_time::Instant;

impl EditorState {
    /// Moves the preview's clock on, once per frame, the playback of the project's audio file
    /// with it: set to the file, playing or paused at the project's speed, moved where the clock
    /// was moved. While the file plays on an output device, the clock follows the time heard - the
    /// audio is the master clock -; else real time, which a file nothing plays is read at.
    pub(super) fn advance_preview_clock(&mut self) {
        let speed = self.document.playback_speed();
        let file = self.audio_file();
        let history = (self.stepped_audio_history())
            .max(audio_window::history_read(
                self.controllers.audio_window_open,
            ))
            .unwrap_or_default();
        let playback = self.controllers.devices_mut().audio_playback_mut();
        playback.set_file(&self.tasks, file.as_ref());
        let clock = &mut self.gpu_lane.clock;
        playback.drive(clock.is_playing(), speed.get(), history);
        if let Some(moved_to) = clock.take_moved_to() {
            playback.seek(moved_to);
        }
        let now = Instant::now();
        match playback.heard_time_in_nanoseconds(now) {
            Some(heard) => {
                clock.next_following(now, heard);
            }
            None => {
                clock.next(now, speed);
                if file.is_some() {
                    playback.seek(clock.time_in_nanoseconds());
                }
            }
        }
    }

    /// The project's audio file, as the playback opens it: `None` when the project hears the live
    /// input, names a file it does not hold, or one still being copied in - opened once it landed,
    /// as the preview compiles once it did, rather than shown missing on its way.
    fn audio_file(&self) -> Option<AudioFile> {
        let AudioSource::File { asset, ending, .. } = *self.document.audio_source() else {
            return None;
        };
        let folder = self.projects.current.as_ref()?.folder();
        let file = self.document.asset(asset)?;
        // The assets `project::files_to_bring_in` copies in.
        let copied_in = matches!(file.file, AssetFile::Stored { .. })
            && file.copy_from.is_some()
            && file.content_hash.is_some();
        let landed = self.brought_in_assets.get(&asset) == Some(&file.revision)
            && self.bringing_in_assets.is_empty();
        if copied_in && !landed {
            return None;
        }
        Some(AudioFile {
            path: file.path_in(folder, asset),
            revision: file.revision,
            ending,
        })
    }

    /// What keeps the project's audio from being heard: the input's problem, or the output's
    /// while a file plays, and the file's own.
    pub(super) fn audio_problems(&mut self) -> (Result<()>, Result<()>) {
        let input = self.keep_audio_input_open();
        let devices = self.controllers.devices();
        let playback = devices.audio_playback();
        match self.document.audio_source() {
            AudioSource::Live => (input, Ok(())),
            AudioSource::File { asset, .. } => {
                let file = match self.document.asset(*asset) {
                    Some(_) => playback.file_problem().map_or(Ok(()), Err),
                    None => Err(
                        user_error!("the project's audio file is not in the project")
                            .fix("pick its audio file again in the Audio window"),
                    ),
                };
                (playback.output_problem().map_or(Ok(()), Err), file)
            }
        }
    }

    /// Whether the project hears the live input, which the input is opened for.
    pub(super) fn hears_live_input(&self) -> bool {
        *self.document.audio_source() == AudioSource::Live
    }
}

/// The `history` of the audio heard at the step on `clock`, from `source`: the input's latest,
/// or the window of the file ending at the clock's time; and whether it is whole, a file's window
/// being silence where it is not decoded yet.
pub(super) fn heard_snapshot(
    devices: &Devices,
    source: &AudioSource,
    clock: Clock,
    history: Duration,
) -> (AudioSnapshot, bool) {
    match source {
        AudioSource::Live => (devices.audio_snapshot(history), true),
        AudioSource::File { .. } => {
            let playback = devices.audio_playback();
            let end = clock.current_time_in_nanoseconds;
            // Asked first: what it holds only grows until the read-ahead's next round.
            let whole = playback.holds(end, history);
            (playback.snapshot(end, history), whole)
        }
    }
}
