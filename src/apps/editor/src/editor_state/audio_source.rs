//! The project's audio source, driven each frame: a file of the project played on the output
//! device - its playback moved where the preview's clock is moved, and the clock following the
//! time heard while it plays (`AudioPlayback::advance_clock`) -, or the live input.

use super::EditorState;
use crate::audio_window;
use crate::document::AudioSource;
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
        let history = self.audio_history_read().unwrap_or_default();
        let file = self.audio_file();
        let playback = self.controllers.devices_mut().audio_playback_mut();
        playback.set_file(&self.tasks, file.as_ref());
        if let AudioSource::File { ending, .. } = self.document.audio_source() {
            playback.set_ending((*ending).into());
        }
        let clock = &mut self.gpu_lane.clock;
        playback.drive(clock.is_playing(), speed.get(), history);
        let now = Instant::now();
        playback.advance_clock(now, clock.take_moved_to(), |heard| {
            match heard {
                Some(heard) => {
                    clock.next_following(now, heard);
                }
                None => {
                    clock.next(now, speed);
                }
            }
            clock.time_in_nanoseconds()
        });
    }

    /// The project's audio file, as the playback opens it: `None` when the project hears the live
    /// input, or names a file it does not hold. A file still being copied in is opened once it
    /// landed, as the preview compiles once it did, rather than shown missing on its way: until
    /// then, the revision before it keeps playing.
    fn audio_file(&self) -> Option<AudioFile> {
        let asset = self.document.audio_source().asset()?;
        let folder = self.projects.current.as_ref()?.folder();
        let file = self.document.asset(asset)?;
        let path = file.path_in(folder, asset);
        let landed = self.brought_in_assets.get(&asset) == Some(&file.revision)
            && !(self.bringing_in_assets.iter()).any(|(assets, _)| assets.contains(&asset));
        if file.copied_in_from().is_some() && !landed {
            let playing = self.controllers.devices().audio_playback().file();
            return playing.filter(|playing| playing.path == path).cloned();
        }
        Some(AudioFile {
            path,
            revision: file.revision,
        })
    }

    /// How much of the audio anything reads, if anything does: the simulations stepped with the
    /// preview, the Audio window's level meter.
    pub(super) fn audio_history_read(&self) -> Option<Duration> {
        (self.stepped_audio_history()).max(audio_window::history_read(
            self.controllers.audio_window_open,
        ))
    }

    /// Keeps the audio input open while something hears it - the preview's simulation, a widget
    /// render's, or the Audio window's level meter - holding the longest window any reads, from
    /// the device this machine's settings name; closed while the project hears a file.
    pub(super) fn keep_audio_input_open(&mut self) {
        let window_open = self.controllers.audio_window_open;
        let history = (self.audio_history_read()).filter(|_| self.hears_live_input());
        let devices = self.controllers.devices_mut();
        devices.set_audio_input(&self.tasks, &self.settings.machine.audio_input);
        devices.set_audio_input_listing(window_open);
        devices.keep_audio_input_open(&self.tasks, history);
    }

    /// What keeps the project's audio from being heard: the input's problem, or the output's
    /// while a file plays, and the file's own.
    pub(super) fn audio_problems(&self) -> (Result<()>, Result<()>) {
        let devices = self.controllers.devices();
        let playback = devices.audio_playback();
        match self.document.audio_source() {
            AudioSource::Live => (devices.audio_input_problem().map_or(Ok(()), Err), Ok(())),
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
    // TODO(Perf) its argument is keyed by hashing its samples (`runtime::audio_argument`), each
    // step: key a file's window by its asset's revision, its end frame and its length instead,
    // once histories grow to seconds.
    devices.heard_audio(
        source.heard_device(),
        clock.current_time_in_nanoseconds,
        history,
    )
}
