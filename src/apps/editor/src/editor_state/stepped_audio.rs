//! The audio the preview hears: the audio input's snapshot, taken once per step, so the step and
//! the renders until the next one hear the same samples, and a pause freezes them.

use super::EditorState;
use crate::audio_window::METER_HISTORY;
use control::AudioSnapshot;
use runtime::operations::Executable;
use runtime::{Clock, Data, audio_argument};
use slots::{InheritedRole, Role};
use std::time::Duration;
use utils::Result;

impl EditorState {
    /// Keeps the audio input open while something hears it - the preview's simulation, or the
    /// Audio window's level meter - holding the longest window either reads, from the device this
    /// machine's settings name. Its problem, if it can't be heard.
    pub(super) fn listen_to_audio(&mut self) -> Result<()> {
        let meter = self.controllers.audio_window_open.then_some(METER_HISTORY);
        let history = self.preview_audio.history().max(meter);
        let devices = self.controllers.devices_mut();
        devices.set_audio_input(&self.tasks, &self.settings.machine.audio_input);
        devices.require_audio(&self.tasks, history);
        devices.audio_problem().map_or(Ok(()), Err)
    }
}

/// How much of the audio the preview's simulation reads, and the audio argument of the clock it
/// last stepped on.
#[derive(Default)]
pub(super) struct SteppedAudio {
    /// `None` while the simulation reads no audio.
    history: Option<Duration>,
    taken_on: Option<Clock>,
    argument: Vec<Data>,
}

impl SteppedAudio {
    /// Hears for `executable`, the preview's new simulation: as much as its entry reads.
    pub(super) fn hear_for(&mut self, executable: &Executable) {
        self.history = (executable.entry_function().code.parameters.values()).find_map(
            |parameter| match parameter.role {
                Some(Role::Inherited(InheritedRole::Audio { history })) => Some(history),
                _ => None,
            },
        );
    }

    pub(super) fn history(&self) -> Option<Duration> {
        self.history
    }

    /// The audio argument on `clock`: the one taken before when the preview steps on the same
    /// clock again, a paused frame; else `take`'s snapshot of the history read, made an argument
    /// once.
    pub(super) fn argument_on(
        &mut self,
        clock: Clock,
        take: impl FnOnce(Duration) -> AudioSnapshot,
    ) -> Vec<Data> {
        if self.taken_on != Some(clock) {
            let snapshot = take(self.history.unwrap_or_default());
            self.argument = audio_argument(snapshot.channels, snapshot.sample_rate_in_hertz);
            self.taken_on = Some(clock);
        }
        self.argument.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_of(sample: f32) -> AudioSnapshot {
        AudioSnapshot {
            channels: [vec![sample], vec![sample]],
            sample_rate_in_hertz: 48_000.0,
        }
    }

    /// A paused preview steps on the same clock: it hears the snapshot it took, not the input's
    /// latest samples.
    #[test]
    fn a_paused_preview_hears_the_snapshot_of_its_last_step() {
        let mut audio = SteppedAudio::default();
        let clock = Clock::starting_at(0, 60.0);
        let first = audio.argument_on(clock, |_| snapshot_of(0.25));
        let paused = audio.argument_on(clock, |_| snapshot_of(0.75));
        assert_eq!(keys(&paused), keys(&first));
        let next = audio.argument_on(clock.next(Duration::from_millis(16)), |_| {
            snapshot_of(0.75)
        });
        assert_ne!(keys(&next), keys(&first));
    }

    fn keys(argument: &[Data]) -> Vec<runtime::Key> {
        argument
            .iter()
            .filter_map(|part| match part {
                Data::Buffer(buffer) => Some(buffer.key()),
                _ => None,
            })
            .collect()
    }
}
