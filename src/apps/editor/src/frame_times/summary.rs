use super::{EditorFrameTimes, FrameWork, Phase, WindowPresence};
use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;
use strum::IntoEnumIterator;
use utils::{DurationSummary, in_milliseconds};
use web_time::Instant;

/// The spikes a summary lists, the latest ones.
const LISTED_SPIKES: usize = 10;
impl EditorFrameTimes {
    /// Over the frames kept that began before `now`: a freeze judged late is
    /// summarised as it was when it ended.
    pub fn summary(&self, now: Instant) -> FrameTimesSummary {
        let frames: Vec<&FrameWork> = self
            .frames
            .iter()
            .filter(|frame| frame.started < now)
            .collect();
        let work = DurationSummary::of(frames.iter().map(|frame| frame.total()).collect());
        let frame_intervals = frames
            .iter()
            .zip(frames.iter().skip(1))
            .map(|(earlier, later)| later.started.saturating_duration_since(earlier.started))
            .collect();
        let phases = Phase::iter()
            .map(|phase| PhaseTimes {
                phase,
                times: DurationSummary::of(frames.iter().map(|frame| frame.phase(phase)).collect()),
            })
            .collect();
        FrameTimesSummary {
            frames: frames.len(),
            frame_interval: DurationSummary::of(frame_intervals),
            work,
            phases,
            task_slices: task_slices_by_kind(&frames),
            spikes: work
                .map(|work| spikes(&frames, work, now))
                .unwrap_or_default(),
        }
    }
}

/// The kinds that took the most first.
fn task_slices_by_kind(frames: &[&FrameWork]) -> Vec<TaskKindTimes> {
    let mut by_kind: HashMap<&'static str, Vec<Duration>> = HashMap::new();
    for entry in frames.iter().flat_map(|frame| &frame.task_slices) {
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

/// The latest frames whose work stood out from the typical one: more than
/// twice as long, and by more than a few milliseconds.
fn spikes(frames: &[&FrameWork], work: DurationSummary, now: Instant) -> Vec<Spike> {
    let typical = work.median_in_milliseconds;
    let mut spikes: Vec<Spike> = frames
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
            cpu_in_milliseconds: frame.cpu.map(in_milliseconds),
            window: frame.window,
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
    /// How long the UI thread ran on a CPU in it: far less than its work
    /// means it waited, or the OS ran other threads.
    pub cpu_in_milliseconds: Option<f64>,
    pub window: WindowPresence,
    pub phases_in_milliseconds: Vec<(Phase, f64)>,
    /// What ran longest on the UI thread for a task: its kind.
    pub slowest_task_slice_in_milliseconds: Option<(&'static str, f64)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_times::KEPT_FOR;
    use tasks::RanEntry;

    fn milliseconds(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// A frame begun at `at`, the window frontmost, the CPU time unknown.
    fn begin(frame_times: &mut EditorFrameTimes, at: Instant) {
        frame_times.begin_frame(at, None, WindowPresence::Frontmost, Duration::ZERO);
    }

    /// Frames 16 ms apart, each taking its milliseconds in the UI phase, the
    /// last ended by now.
    fn frames_taking(work_in_milliseconds: &[u64]) -> EditorFrameTimes {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now()
            .checked_sub(milliseconds(16 * (work_in_milliseconds.len() as u64 + 1)))
            .unwrap();
        for (index, took) in work_in_milliseconds.iter().enumerate() {
            begin(&mut frame_times, start + milliseconds(16 * index as u64));
            frame_times.add_phase_time(Phase::Ui, milliseconds(*took));
        }
        // Ends the last one.
        begin(
            &mut frame_times,
            start + milliseconds(16 * work_in_milliseconds.len() as u64),
        );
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
        begin(&mut frame_times, start);
        begin(&mut frame_times, start + KEPT_FOR);
        // The first is now older than that, the second not.
        let now = start + KEPT_FOR + milliseconds(1);
        begin(&mut frame_times, now);
        assert_eq!(frame_times.summary(now).frames, 1);
    }

    #[test]
    fn the_task_slices_are_summed_by_kind_the_most_first() {
        let mut frame_times = EditorFrameTimes::default();
        begin(&mut frame_times, Instant::now());
        let entry = |kind, took| RanEntry {
            kind,
            took: milliseconds(took),
        };
        let took =
            frame_times.add_task_slices(vec![entry("Load", 1), entry("Save", 5), entry("Load", 2)]);
        assert_eq!(took, milliseconds(8));
        let now = Instant::now();
        begin(&mut frame_times, now);
        let kinds: Vec<(&str, usize)> = frame_times
            .summary(now)
            .task_slices
            .iter()
            .map(|kind| (kind.kind, kind.slices))
            .collect();
        assert_eq!(kinds, [("Save", 1), ("Load", 2)]);
    }
}
