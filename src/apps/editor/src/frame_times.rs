//! What each frame of the editor took on the UI thread, phase by phase:
//! always measured, the last seconds kept, for the `editor.frame_times`
//! window and `profiler.read_frame_times`
//! (`238-Editor Frame Times and Bench.md`).

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;
use tasks::RanEntry;
use utils::DurationSummary;
use web_time::Instant;

/// How far back the frames go.
const KEPT_FOR: Duration = Duration::from_secs(30);
/// The spikes a summary lists, the latest ones.
const LISTED_SPIKES: usize = 10;

/// A part of a frame, in the order a frame runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

impl Phase {
    pub const ALL: [Self; 6] = [
        Self::BeforeFrame,
        Self::TaskSlices,
        Self::Ui,
        Self::AfterFrame,
        Self::Tessellate,
        Self::Paint,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::BeforeFrame => "before_frame",
            Self::TaskSlices => "task_slices",
            Self::Ui => "ui",
            Self::AfterFrame => "after_frame",
            Self::Tessellate => "tessellate",
            Self::Paint => "paint",
        }
    }
}

/// One frame's work on the UI thread.
#[derive(Clone, Debug)]
pub struct FrameTimes {
    pub started: Instant,
    /// By [`Phase`], in [`Phase::ALL`]'s order.
    pub phases: [Duration; Phase::ALL.len()],
    /// The task slices it ran on the UI thread, in order.
    pub task_slices: Vec<RanEntry>,
}

impl FrameTimes {
    /// All of its phases: our own work in it, whatever the frame waited for.
    pub fn work(&self) -> Duration {
        self.phases.iter().sum()
    }

    /// What took its time: its longest phase, and its longest task slice's
    /// kind when that phase is the slices.
    pub fn culprit(&self) -> String {
        let longest = Phase::ALL
            .into_iter()
            .max_by_key(|phase| self.phase(*phase))
            .unwrap_or(Phase::Ui);
        match self.task_slices.iter().max_by_key(|entry| entry.took) {
            Some(slice) if longest == Phase::TaskSlices => {
                format!("a task slice of `{}`", slice.kind)
            }
            _ => format!("its `{}` phase", longest.name()),
        }
    }

    fn phase(&self, phase: Phase) -> Duration {
        self.phases[phase as usize]
    }
}

#[derive(Default)]
pub struct EditorFrameTimes {
    /// The frames done, oldest first.
    frames: VecDeque<FrameTimes>,
    /// The frame under way.
    current: Option<FrameTimes>,
}

/// Our own work in one frame past this froze the UI: a bug, since slow work
/// belongs on a task (`guidelines/GENERAL.md`). A debug build runs about ten
/// times slower.
const FROZEN_AFTER: Duration = if cfg!(debug_assertions) {
    Duration::from_millis(2500)
} else {
    Duration::from_millis(250)
};

impl EditorFrameTimes {
    /// Ends the frame before - a frame lasts until the next one starts, so
    /// one that painted nothing still ends - and starts one. Returns the
    /// frame before when its work froze the UI.
    pub fn begin_frame(&mut self, now: Instant) -> Option<&FrameTimes> {
        let started = FrameTimes {
            started: now,
            phases: [Duration::ZERO; Phase::ALL.len()],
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
        self.frames
            .back()
            .filter(|frame| frame.work() > FROZEN_AFTER)
    }

    /// The frames started over the last second.
    pub fn frames_per_second(&self, now: Instant) -> f64 {
        self.frames
            .iter()
            .rev()
            .take_while(|frame| {
                now.saturating_duration_since(frame.started) <= Duration::from_secs(1)
            })
            .count() as f64
    }

    pub fn add(&mut self, phase: Phase, took: Duration) {
        if let Some(current) = &mut self.current {
            current.phases[phase as usize] += took;
        }
    }

    /// What a lane's poll ran; returns the time it took.
    pub fn add_task_slices(&mut self, ran: Vec<RanEntry>) -> Duration {
        let took = ran.iter().map(|entry| entry.took).sum();
        self.add(Phase::TaskSlices, took);
        if let Some(current) = &mut self.current {
            current.task_slices.extend(ran);
        }
        took
    }

    pub fn summary(&self) -> FrameTimesSummary {
        let summarize = |times: Vec<Duration>| {
            let mut sorted = times;
            sorted.sort();
            DurationSummary::of_sorted(&sorted)
        };
        let work = summarize(self.frames.iter().map(FrameTimes::work).collect());
        let intervals = self
            .frames
            .iter()
            .zip(self.frames.iter().skip(1))
            .map(|(earlier, later)| later.started.saturating_duration_since(earlier.started))
            .collect();
        let phases = Phase::ALL
            .into_iter()
            .map(|phase| PhaseTimes {
                phase: phase.name(),
                times: summarize(self.frames.iter().map(|frame| frame.phase(phase)).collect()),
            })
            .collect();
        FrameTimesSummary {
            frames: self.frames.len(),
            interval: summarize(intervals),
            work,
            phases,
            task_slices: self.task_slices_by_kind(),
            spikes: work.map(|work| self.spikes(work)).unwrap_or_default(),
        }
    }

    /// The kinds that took the most first.
    fn task_slices_by_kind(&self) -> Vec<KindTimes> {
        let mut by_kind: HashMap<&'static str, Vec<Duration>> = HashMap::new();
        for entry in self.frames.iter().flat_map(|frame| &frame.task_slices) {
            by_kind.entry(entry.kind).or_default().push(entry.took);
        }
        let mut kinds: Vec<KindTimes> = by_kind
            .into_iter()
            .map(|(kind, mut times)| {
                times.sort();
                KindTimes {
                    kind,
                    slices: times.len(),
                    total_in_milliseconds: in_milliseconds(times.iter().sum()),
                    times: DurationSummary::of_sorted(&times),
                }
            })
            .collect();
        kinds.sort_by(|a, b| b.total_in_milliseconds.total_cmp(&a.total_in_milliseconds));
        kinds
    }

    /// The latest frames whose work stood out from the typical one: more
    /// than twice as long, and by more than a few milliseconds.
    fn spikes(&self, work: DurationSummary) -> Vec<Spike> {
        let now = Instant::now();
        let typical = work.median_in_milliseconds;
        let mut spikes: Vec<Spike> = self
            .frames
            .iter()
            .rev()
            .filter(|frame| {
                let work = in_milliseconds(frame.work());
                work > 2.0 * typical && work - typical > 4.0
            })
            .take(LISTED_SPIKES)
            .map(|frame| Spike {
                seconds_ago: now.saturating_duration_since(frame.started).as_secs_f64(),
                work_in_milliseconds: in_milliseconds(frame.work()),
                phases: Phase::ALL
                    .into_iter()
                    .map(|phase| (phase.name(), in_milliseconds(frame.phase(phase))))
                    .collect(),
                slowest_task_slice: frame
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
    pub interval: Option<DurationSummary>,
    /// Our own work in a frame, every phase.
    pub work: Option<DurationSummary>,
    pub phases: Vec<PhaseTimes>,
    /// What each kind of task took on the UI thread, the most first.
    pub task_slices: Vec<KindTimes>,
    /// The latest frames whose work stood out, oldest first.
    pub spikes: Vec<Spike>,
}

#[derive(Debug, Serialize)]
pub struct PhaseTimes {
    pub phase: &'static str,
    pub times: Option<DurationSummary>,
}

#[derive(Debug, Serialize)]
pub struct KindTimes {
    pub kind: &'static str,
    pub slices: usize,
    pub total_in_milliseconds: f64,
    pub times: Option<DurationSummary>,
}

#[derive(Debug, Serialize)]
pub struct Spike {
    pub seconds_ago: f64,
    pub work_in_milliseconds: f64,
    /// Each phase's milliseconds.
    pub phases: Vec<(&'static str, f64)>,
    /// What ran longest on the UI thread for a task, and its milliseconds.
    pub slowest_task_slice: Option<(&'static str, f64)>,
}

fn in_milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn milliseconds(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// Frames 16 ms apart, each taking `work` in the UI phase.
    fn frames_taking(work: &[u64]) -> EditorFrameTimes {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        for (index, took) in work.iter().enumerate() {
            frame_times.begin_frame(start + milliseconds(16 * index as u64));
            frame_times.add(Phase::Ui, milliseconds(*took));
        }
        // Ends the last one.
        frame_times.begin_frame(start + milliseconds(16 * work.len() as u64));
        frame_times
    }

    #[test]
    fn only_a_frame_well_above_the_typical_one_is_a_spike() {
        // 9 ms is more than twice 4 ms but only 5 ms more; 7 ms is not twice.
        let summary = frames_taking(&[4, 4, 4, 30, 4, 9, 7, 4]).summary();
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
        frame_times.begin_frame(start + KEPT_FOR + milliseconds(1));
        assert_eq!(frame_times.summary().frames, 1);
    }

    #[test]
    fn a_frame_whose_work_froze_the_ui_is_returned_with_its_culprit() {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        frame_times.begin_frame(start);
        frame_times.add(Phase::Ui, milliseconds(4));
        frame_times.add_task_slices(vec![RanEntry {
            kind: "Import",
            took: FROZEN_AFTER,
        }]);
        let frozen = frame_times
            .begin_frame(start + FROZEN_AFTER * 2)
            .expect("the frame froze");
        assert!(frozen.culprit().contains("Import"));
        frame_times.add(Phase::Ui, milliseconds(4));
        assert!(frame_times.begin_frame(start + FROZEN_AFTER * 3).is_none());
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
        frame_times.begin_frame(Instant::now());
        let kinds: Vec<(&str, usize)> = frame_times
            .summary()
            .task_slices
            .iter()
            .map(|kind| (kind.kind, kind.slices))
            .collect();
        assert_eq!(kinds, [("Save", 1), ("Load", 2)]);
    }
}
