//! The audio the preview hears, and the Inspector's widget renders with it: the project's source's
//! snapshot - the audio input's latest samples, or the file's window ending at the step's time -
//! taken once per step, so the step and the renders until the next one hear the same samples, and
//! a pause freezes them.

use super::EditorState;
use super::audio_source::heard_snapshot;
use super::driven_simulation::{PlotView, role_values};
use crate::audio_window;
use crate::preview_png::PNG_STORAGE;
use control::AudioSnapshot;
use runtime::operations::Executable;
use runtime::{Clock, Data, EntryParameter, audio_argument, silent_audio_argument};
use slots::prelude::DateValue;
use slots::{InheritedRole, Role};
use std::time::Duration;
use utils::{ImageSize, Result};

impl EditorState {
    /// Keeps the audio input open while something hears it - the preview's simulation, a widget
    /// render's, or the Audio window's level meter - holding the longest window any reads, from
    /// the device this machine's settings name; closed while the project hears a file. `Err`
    /// while the input can't be heard (`Devices::audio_problem`).
    pub(super) fn keep_audio_input_open(&mut self) -> Result<()> {
        let window_open = self.controllers.audio_window_open;
        let history = (self.stepped_audio_history())
            .max(audio_window::history_read(window_open))
            .filter(|_| self.hears_live_input());
        let devices = self.controllers.devices_mut();
        devices.set_audio_input(&self.tasks, &self.settings.machine.audio_input);
        devices.set_audio_device_listing(window_open);
        devices.keep_audio_open(&self.tasks, history);
        devices.audio_problem().map_or(Ok(()), Err)
    }

    /// How much of the audio the simulations stepped with the preview read - the preview's and
    /// the widget renders' -, if they read any: the longest window any reads.
    pub(super) fn stepped_audio_history(&self) -> Option<Duration> {
        let simulations = (self.gpu_lane.preview.simulation().into_iter())
            .chain(self.widget_renders.simulations());
        (simulations.filter_map(|simulation| audio_history(simulation.executable()))).max()
    }

    /// The audio argument of the step on `clock`, which the preview and the widget renders hear:
    /// taken the first time one asks for it on that clock.
    pub(super) fn stepped_audio_argument(&mut self, clock: Clock) -> Vec<Data> {
        let history = self.stepped_audio_history();
        let devices = self.controllers.devices();
        let source = self.document.audio_source();
        (self.gpu_lane.preview_audio).argument_on(clock, history, |history| {
            heard_snapshot(devices, source, clock, history)
        })
    }

    /// The roles the preview's simulation is stepped and rendered with on `clock`, rendered at
    /// `render_size`.
    pub(super) fn preview_roles(&mut self, render_size: ImageSize, clock: Clock) -> PreviewRoles {
        PreviewRoles {
            render_size,
            date: runtime::wall_clock_date(),
            audio_argument: self.stepped_audio_argument(clock),
        }
    }
}

/// What the preview gives each role its simulation reads, as of one frame: the date read once,
/// the audio of that frame's step.
pub(super) struct PreviewRoles {
    render_size: ImageSize,
    date: DateValue,
    audio_argument: Vec<Data>,
}

impl PreviewRoles {
    /// The roles' values on `clock`.
    pub(super) fn on(&self, clock: Clock) -> impl Fn(EntryParameter<'_>) -> Result<Vec<Data>> {
        role_values(
            self.render_size,
            PNG_STORAGE,
            self.date.clone(),
            clock,
            PlotView::default(),
            self.audio_argument.clone(),
        )
    }
}

/// How much of the audio `executable` reads, if it reads any: the history its entry asks for.
fn audio_history(executable: &Executable) -> Option<Duration> {
    (executable.entry_function().code.parameters.values()).find_map(|parameter| {
        match parameter.role {
            Some(Role::Inherited(InheritedRole::Audio { history })) => Some(history),
            _ => None,
        }
    })
}

/// The audio argument of the preview's last step.
pub struct SteppedAudio {
    /// The clock and the history it was taken on.
    taken_on: Option<(Clock, Option<Duration>)>,
    argument: Vec<Data>,
}

impl Default for SteppedAudio {
    fn default() -> Self {
        Self {
            taken_on: None,
            argument: silent_audio_argument(),
        }
    }
}

impl SteppedAudio {
    /// The audio argument on `clock` for a simulation reading `history`: the one taken before
    /// when the preview steps on the same clock again, a paused frame; else `take`'s snapshot of
    /// `history`, made an argument once; silence while it reads none. `take` also says whether
    /// its snapshot is complete: one that is not - a file not decoded there yet - is taken again
    /// on the next call, so a paused preview does not keep hearing the silence it holds.
    pub(super) fn argument_on(
        &mut self,
        clock: Clock,
        history: Option<Duration>,
        take: impl FnOnce(Duration) -> (AudioSnapshot, bool),
    ) -> Vec<Data> {
        if self.taken_on != Some((clock, history)) {
            let mut complete = true;
            self.argument = match history {
                Some(history) => {
                    let snapshot;
                    (snapshot, complete) = take(history);
                    audio_argument(snapshot.channels, snapshot.sample_rate_in_hertz)
                }
                None => silent_audio_argument(),
            };
            self.taken_on = complete.then_some((clock, history));
        }
        self.argument.clone()
    }

    /// The audio argument of the last step: what an export of the frame shown hears.
    pub fn last_argument(&self) -> Vec<Data> {
        self.argument.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_of(sample: f32) -> (AudioSnapshot, bool) {
        let snapshot = AudioSnapshot {
            channels: [vec![sample], vec![sample]],
            sample_rate_in_hertz: 48_000.0,
        };
        (snapshot, true)
    }

    const HISTORY: Option<Duration> = Some(Duration::from_millis(100));

    /// A paused preview steps on the same clock: it hears the snapshot it took, not the input's
    /// latest samples.
    #[test]
    fn a_paused_preview_hears_the_snapshot_of_its_last_step() {
        let mut audio = SteppedAudio::default();
        let clock = Clock::starting_at(0, 60.0);
        let first = audio.argument_on(clock, HISTORY, |_| snapshot_of(0.25));
        let paused = audio.argument_on(clock, HISTORY, |_| snapshot_of(0.75));
        assert_eq!(keys(&paused), keys(&first));
        let next = audio.argument_on(clock.next(Duration::from_millis(16)), HISTORY, |_| {
            snapshot_of(0.75)
        });
        assert_ne!(keys(&next), keys(&first));
    }

    /// A simulation compiled while paused, reading a longer window, takes a snapshot of it at
    /// once.
    #[test]
    fn a_new_history_takes_a_new_snapshot() {
        let mut audio = SteppedAudio::default();
        let clock = Clock::starting_at(0, 60.0);
        let first = audio.argument_on(clock, HISTORY, |_| snapshot_of(0.25));
        let longer = audio.argument_on(clock, Some(Duration::from_secs(1)), |_| snapshot_of(0.75));
        assert_ne!(keys(&longer), keys(&first));
    }

    /// A snapshot of a file not decoded there yet is taken again on the same clock, until whole.
    #[test]
    fn an_incomplete_snapshot_is_taken_again() {
        let mut audio = SteppedAudio::default();
        let clock = Clock::starting_at(0, 60.0);
        let incomplete = audio.argument_on(clock, HISTORY, |_| (snapshot_of(0.0).0, false));
        let whole = audio.argument_on(clock, HISTORY, |_| snapshot_of(0.25));
        assert_ne!(keys(&whole), keys(&incomplete));
        let paused = audio.argument_on(clock, HISTORY, |_| snapshot_of(0.75));
        assert_eq!(keys(&paused), keys(&whole));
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
