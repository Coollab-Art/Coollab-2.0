//! What each frame of the editor took on the UI thread, phase by phase:
//! always measured, the last seconds kept
//! (`238-Editor Frame Times and Bench.md`).

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use strum::{EnumCount, IntoEnumIterator};
use tasks::RanEntry;
use utils::{DurationSummary, in_milliseconds};
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use crate::freeze_watchdog::FreezeWatchdog;

/// How far back the frames go.
const KEPT_FOR: Duration = Duration::from_secs(30);
/// The spikes a summary lists, the latest ones.
const LISTED_SPIKES: usize = 10;
/// Our own work in one frame past this froze the UI: a bug, since slow work
/// belongs on a task (`guidelines/GENERAL.md`). A debug build runs about ten
/// times slower.
const FROZEN_AFTER: Duration = if cfg!(debug_assertions) {
    Duration::from_millis(2500)
} else {
    Duration::from_millis(250)
};

/// On the error that reports a freeze: what a bench building a large graph
/// in a debug build takes, as expected.
#[derive(Debug)]
pub struct UiFroze;

/// A part of a frame, in the order a frame runs them: its declaration order
/// is its index in [`FrameWork::phases`].
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    strum::EnumCount,
    strum::EnumIter,
    strum::FromRepr,
    strum::IntoStaticStr,
)]
#[repr(u8)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Phase {
    /// Before the UI: compiles, the preview's step and render. The task
    /// slices it runs are a phase of their own.
    BeforeFrame,
    /// The Main and Gpu lanes' slices, which run on the UI thread.
    TaskSlices,
    Ui,
    AfterFrame,
    Tessellate,
    /// Uploading and encoding egui's draw, submitting and presenting it.
    Paint,
}

/// One frame's work on the UI thread.
#[derive(Clone, Debug)]
pub struct FrameWork {
    pub started: Instant,
    /// By [`Phase`].
    pub phases: [Duration; Phase::COUNT],
    /// The task slices it ran on the UI thread, in order.
    pub task_slices: Vec<RanEntry>,
}

impl FrameWork {
    /// All of its phases: our own work in it, whatever the frame waited for.
    pub fn total(&self) -> Duration {
        self.phases.iter().sum()
    }

    /// What took its time, in words: its longest phase, and its longest task
    /// slice's kind when that phase is the slices.
    pub fn describe_culprit(&self) -> String {
        let longest = Phase::iter()
            .max_by_key(|phase| self.phase(*phase))
            .unwrap_or(Phase::Ui);
        match self.task_slices.iter().max_by_key(|entry| entry.took) {
            Some(slice) if longest == Phase::TaskSlices => {
                format!("a task slice of `{}`", slice.kind)
            }
            _ => format!("its `{}` phase", <&str>::from(longest)),
        }
    }

    fn phase(&self, phase: Phase) -> Duration {
        self.phases[phase as usize]
    }
}

/// The frames of the last [`KEPT_FOR`], and the one under way.
#[derive(Default)]
pub struct EditorFrameTimes {
    /// The frames done, oldest first.
    frames: VecDeque<FrameWork>,
    current: Option<FrameWork>,
    /// Counted as a frame begins.
    frames_per_second: f64,
    /// Told when a frame begins, which phase it is in, and when it ends.
    #[cfg(not(target_arch = "wasm32"))]
    watchdog: Option<FreezeWatchdog>,
}

impl EditorFrameTimes {
    /// Frame times whose frames `watchdog` watches.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn watched_by(watchdog: FreezeWatchdog) -> Self {
        Self {
            watchdog: Some(watchdog),
            ..Self::default()
        }
    }

    /// Ends the frame before - a frame lasts until the next one starts, so
    /// one that painted nothing still ends - and starts one, in
    /// [`Phase::BeforeFrame`].
    pub fn begin_frame(&mut self, now: Instant) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(watchdog) = &self.watchdog {
            watchdog.frame_began();
        }
        self.enter(Phase::BeforeFrame);
        let started = FrameWork {
            started: now,
            phases: [Duration::ZERO; Phase::COUNT],
            task_slices: Vec::new(),
        };
        if let Some(done) = self.current.replace(started) {
            self.frames.push_back(done);
        }
        while self
            .frames
            .front()
            .is_some_and(|frame| now.saturating_duration_since(frame.started) > KEPT_FOR)
        {
            self.frames.pop_front();
        }
        self.frames_per_second = self
            .frames
            .iter()
            .rev()
            .take_while(|frame| {
                now.saturating_duration_since(frame.started) <= Duration::from_secs(1)
            })
            .count() as f64;
    }

    /// The frame under way is in `phase`, for the watchdog: what a frame
    /// that never ends was doing.
    pub fn enter(&self, phase: Phase) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(watchdog) = &self.watchdog {
            watchdog.enter(phase);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = phase;
    }

    /// The frame under way painted: the last of it the watchdog watches.
    pub fn end_frame(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(watchdog) = &self.watchdog {
            watchdog.frame_ended();
        }
    }

    /// The last frame done, when its work froze the UI.
    pub fn last_frame_if_frozen(&self) -> Option<&FrameWork> {
        self.frames
            .back()
            .filter(|frame| frame.total() > FROZEN_AFTER)
    }

    /// The frames started over the second before this one began.
    pub fn frames_per_second(&self) -> f64 {
        self.frames_per_second
    }

    pub fn add_phase_time(&mut self, phase: Phase, took: Duration) {
        if let Some(current) = &mut self.current {
            current.phases[phase as usize] += took;
        }
    }

    /// What a lane's poll ran; returns the time it took.
    pub fn add_task_slices(&mut self, ran: Vec<RanEntry>) -> Duration {
        let took = ran.iter().map(|entry| entry.took).sum();
        self.add_phase_time(Phase::TaskSlices, took);
        if let Some(current) = &mut self.current {
            current.task_slices.extend(ran);
        }
        took
    }

    pub fn summary(&self, now: Instant) -> FrameTimesSummary {
        let work = DurationSummary::of(self.frames.iter().map(FrameWork::total).collect());
        let frame_intervals = self
            .frames
            .iter()
            .zip(self.frames.iter().skip(1))
            .map(|(earlier, later)| later.started.saturating_duration_since(earlier.started))
            .collect();
        let phases = Phase::iter()
            .map(|phase| PhaseTimes {
                phase,
                times: DurationSummary::of(
                    self.frames.iter().map(|frame| frame.phase(phase)).collect(),
                ),
            })
            .collect();
        FrameTimesSummary {
            frames: self.frames.len(),
            frame_interval: DurationSummary::of(frame_intervals),
            work,
            phases,
            task_slices: self.task_slices_by_kind(),
            spikes: work.map(|work| self.spikes(work, now)).unwrap_or_default(),
        }
    }

    /// The kinds that took the most first.
    fn task_slices_by_kind(&self) -> Vec<TaskKindTimes> {
        let mut by_kind: HashMap<&'static str, Vec<Duration>> = HashMap::new();
        for entry in self.frames.iter().flat_map(|frame| &frame.task_slices) {
            by_kind.entry(entry.kind).or_default().push(entry.took);
        }
        let mut kinds: Vec<TaskKindTimes> = by_kind
            .into_iter()
            .map(|(kind, times)| TaskKindTimes {
                kind,
                slices: times.len(),
                total_in_milliseconds: in_milliseconds(times.iter().sum()),
                times: DurationSummary::of(times),
            })
            .collect();
        kinds.sort_by(|a, b| b.total_in_milliseconds.total_cmp(&a.total_in_milliseconds));
        kinds
    }

    /// The latest frames whose work stood out from the typical one: more
    /// than twice as long, and by more than a few milliseconds.
    fn spikes(&self, work: DurationSummary, now: Instant) -> Vec<Spike> {
        let typical = work.median_in_milliseconds;
        let mut spikes: Vec<Spike> = self
            .frames
            .iter()
            .rev()
            .filter(|frame| {
                let work = in_milliseconds(frame.total());
                work > 2.0 * typical && work - typical > 4.0
            })
            .take(LISTED_SPIKES)
            .map(|frame| Spike {
                seconds_ago: now.saturating_duration_since(frame.started).as_secs_f64(),
                work_in_milliseconds: in_milliseconds(frame.total()),
                phases_in_milliseconds: Phase::iter()
                    .map(|phase| (phase, in_milliseconds(frame.phase(phase))))
                    .collect(),
                slowest_task_slice_in_milliseconds: frame
                    .task_slices
                    .iter()
                    .max_by_key(|entry| entry.took)
                    .map(|entry| (entry.kind, in_milliseconds(entry.took))),
            })
            .collect();
        spikes.reverse();
        spikes
    }
}

/// Over the frames kept, in milliseconds.
#[derive(Debug, Serialize)]
pub struct FrameTimesSummary {
    pub frames: usize,
    /// From one frame's start to the next's: what sets the frame rate,
    /// waits included.
    pub frame_interval: Option<DurationSummary>,
    /// Our own work in a frame, every phase.
    pub work: Option<DurationSummary>,
    pub phases: Vec<PhaseTimes>,
    /// What each kind of task took on the UI thread, the most first.
    pub task_slices: Vec<TaskKindTimes>,
    /// The latest frames whose work stood out, oldest first.
    pub spikes: Vec<Spike>,
}

#[derive(Debug, Serialize)]
pub struct PhaseTimes {
    pub phase: Phase,
    pub times: Option<DurationSummary>,
}

#[derive(Debug, Serialize)]
pub struct TaskKindTimes {
    pub kind: &'static str,
    pub slices: usize,
    pub total_in_milliseconds: f64,
    pub times: Option<DurationSummary>,
}

#[derive(Debug, Serialize)]
pub struct Spike {
    pub seconds_ago: f64,
    pub work_in_milliseconds: f64,
    pub phases_in_milliseconds: Vec<(Phase, f64)>,
    /// What ran longest on the UI thread for a task: its kind.
    pub slowest_task_slice_in_milliseconds: Option<(&'static str, f64)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn milliseconds(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// Frames 16 ms apart, each taking its milliseconds in the UI phase.
    fn frames_taking(work_in_milliseconds: &[u64]) -> EditorFrameTimes {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        for (index, took) in work_in_milliseconds.iter().enumerate() {
            frame_times.begin_frame(start + milliseconds(16 * index as u64));
            frame_times.add_phase_time(Phase::Ui, milliseconds(*took));
        }
        // Ends the last one.
        frame_times.begin_frame(start + milliseconds(16 * work_in_milliseconds.len() as u64));
        frame_times
    }

    #[test]
    fn only_a_frame_well_above_the_typical_one_is_a_spike() {
        // 9 ms is more than twice 4 ms but only 5 ms more; 7 ms is not twice.
        let summary = frames_taking(&[4, 4, 4, 30, 4, 9, 7, 4]).summary(Instant::now());
        let spikes: Vec<f64> = summary
            .spikes
            .iter()
            .map(|spike| spike.work_in_milliseconds)
            .collect();
        assert_eq!(spikes, [30.0, 9.0]);
    }

    #[test]
    fn frames_older_than_the_kept_time_are_forgotten() {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        frame_times.begin_frame(start);
        frame_times.begin_frame(start + KEPT_FOR);
        // The first is now older than that, the second not.
        let now = start + KEPT_FOR + milliseconds(1);
        frame_times.begin_frame(now);
        assert_eq!(frame_times.summary(now).frames, 1);
    }

    #[test]
    fn a_frame_whose_work_froze_the_ui_is_named_with_its_culprit() {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        frame_times.begin_frame(start);
        frame_times.add_phase_time(Phase::Ui, milliseconds(4));
        frame_times.add_task_slices(vec![RanEntry {
            kind: "Import",
            took: FROZEN_AFTER,
        }]);
        frame_times.begin_frame(start + FROZEN_AFTER * 2);
        let frozen = frame_times.last_frame_if_frozen().expect("the frame froze");
        assert!(frozen.describe_culprit().contains("Import"));
        frame_times.add_phase_time(Phase::Ui, milliseconds(4));
        frame_times.begin_frame(start + FROZEN_AFTER * 3);
        assert!(frame_times.last_frame_if_frozen().is_none());
    }

    #[test]
    fn the_task_slices_are_summed_by_kind_the_most_first() {
        let mut frame_times = EditorFrameTimes::default();
        frame_times.begin_frame(Instant::now());
        let entry = |kind, took| RanEntry {
            kind,
            took: milliseconds(took),
        };
        let took =
            frame_times.add_task_slices(vec![entry("Load", 1), entry("Save", 5), entry("Load", 2)]);
        assert_eq!(took, milliseconds(8));
        let now = Instant::now();
        frame_times.begin_frame(now);
        let kinds: Vec<(&str, usize)> = frame_times
            .summary(now)
            .task_slices
            .iter()
            .map(|kind| (kind.kind, kind.slices))
            .collect();
        assert_eq!(kinds, [("Save", 1), ("Load", 2)]);
    }
}
