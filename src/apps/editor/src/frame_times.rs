//! What each frame of the editor took on the UI thread, phase by phase:
//! always measured, the last seconds kept
//! (`238-Editor Frame Times and Bench.md`).

use machine_info::{Bottleneck, MachineLoad};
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
/// One frame's phases past this froze the UI, and its thread running past
/// it was our own work: a bug, since slow work belongs on a task
/// (`guidelines/GENERAL.md`). A debug build runs about ten times slower.
pub const FROZEN_AFTER: Duration = if cfg!(debug_assertions) {
    Duration::from_secs(3)
} else {
    Duration::from_millis(300)
};
/// A freeze past this is one the user felt.
const FELT_AFTER: Duration = if cfg!(debug_assertions) {
    Duration::from_secs(10)
} else {
    Duration::from_secs(1)
};
/// How rarely the user is told a freeze was their machine's.
const MACHINE_NOTICE_EVERY: Duration = Duration::from_secs(10 * 60);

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

/// Where the editor's window was while a frame ran, the least present first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowPresence {
    /// Hidden, minimized or covered: nobody sees it, and the OS may throttle
    /// the app (App Nap on macOS).
    Unseen,
    /// On screen, another window having the focus.
    Unfocused,
    /// What the user is looking at.
    Frontmost,
}

/// Why a frame's phases took past [`FROZEN_AFTER`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreezeCause {
    /// The UI thread ran past it: our own work, wherever the window was.
    Work,
    /// The thread ran less, or the OS does not say: it waited for something,
    /// or the OS ran other threads - while the user watched the window.
    WaitWhileWatched,
    /// The same with the window not frontmost: most likely the OS throttling
    /// a background app, which is no bug of ours.
    WaitInBackground,
    /// The same while other apps nearly filled the machine: most likely its
    /// memory paged out, or its CPUs taken, which is no bug of ours.
    WaitWhileMachineBusy(Bottleneck),
}

impl FreezeCause {
    /// What most likely froze the UI when it is no bug of ours. It is then
    /// only logged, never reported: reporting the machine's stalls would
    /// teach the user to dismiss reports.
    pub fn not_ours_because(self) -> Option<&'static str> {
        match self {
            FreezeCause::Work | FreezeCause::WaitWhileWatched => None,
            FreezeCause::WaitInBackground => Some("the OS throttling a background app"),
            FreezeCause::WaitWhileMachineBusy(Bottleneck::Memory) => {
                Some("the machine's memory paged out, other apps filling it")
            }
            FreezeCause::WaitWhileMachineBusy(Bottleneck::Cpu) => {
                Some("the machine's CPUs taken by other apps")
            }
        }
    }
}

/// What the samples say of the machine's load over a span of time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SampledLoad {
    /// The heaviest of each part over it.
    Known(MachineLoad),
    /// The sample covering its end is still to come.
    NotYet,
    /// The OS does not say, or the span is older than what is kept.
    Unknown,
}

/// Judges the `pending` freezes in order, `sampled_load_over` saying the
/// machine's load over each; stops at the first that waits for its sample.
fn judge(
    pending: &mut VecDeque<(FrameWork, Instant)>,
    sampled_load_over: impl Fn(Instant, Instant) -> SampledLoad,
) -> Vec<Freeze> {
    let mut judged = Vec::new();
    while let Some((frame, ended)) = pending.pop_front() {
        let machine_load = match sampled_load_over(frame.started, ended) {
            SampledLoad::Known(load) => Some(load),
            SampledLoad::NotYet if frame.verdict_depends_on_load() => {
                pending.push_front((frame, ended));
                break;
            }
            SampledLoad::NotYet | SampledLoad::Unknown => None,
        };
        if let Some(cause) = frame.freeze_cause(machine_load) {
            judged.push(Freeze {
                frame,
                ended,
                machine_load,
                cause,
            });
        }
    }
    judged
}

/// A frame that froze the UI, judged.
#[derive(Clone, Debug)]
pub struct Freeze {
    pub frame: FrameWork,
    /// When the next frame began.
    pub ended: Instant,
    /// The heaviest the machine was while it ran: `None` when nothing
    /// measured it.
    pub machine_load: Option<MachineLoad>,
    pub cause: FreezeCause,
}

impl Freeze {
    /// Long enough for the user to have felt it.
    pub fn was_felt(&self) -> bool {
        self.frame.total() > FELT_AFTER
    }

    /// How long its thread ran, and how loaded the machine was, in words,
    /// as far as the OS says.
    pub fn describe_load(&self) -> String {
        let thread = match self.frame.cpu {
            Some(cpu) => format!("its thread ran for {:.0} ms of it", in_milliseconds(cpu)),
            None => "its thread's CPU time is unknown".to_owned(),
        };
        let percent = |fraction: f64| fraction * 100.0;
        match self.machine_load {
            Some(load) => format!(
                "{thread}, the machine at {:.0}% of its memory ({:.0}% ours) and {:.0}% of its CPUs ({:.0}% ours)",
                percent(load.memory_used),
                percent(load.memory_used_by_us),
                percent(load.cpu_busy),
                percent(load.cpu_busy_by_us)
            ),
            None => thread,
        }
    }
}

/// One frame's work on the UI thread.
#[derive(Clone, Debug)]
pub struct FrameWork {
    pub started: Instant,
    /// By [`Phase`], in wall-clock time: what the user waited.
    pub phases: [Duration; Phase::COUNT],
    /// The task slices it ran on the UI thread, in order.
    pub task_slices: Vec<RanEntry>,
    /// How long the UI thread ran on a CPU from this frame's start to the
    /// next's: `None` while under way, or when the OS does not say.
    pub cpu: Option<Duration>,
    /// The least present the window was, at its start and at its end.
    pub window: WindowPresence,
}

impl FrameWork {
    /// All of its phases: what it took, waits and time the OS gave other
    /// threads included.
    pub fn total(&self) -> Duration {
        self.phases.iter().sum()
    }

    /// Why it froze the UI, when it did.
    pub fn freeze_cause(&self, machine_load: Option<MachineLoad>) -> Option<FreezeCause> {
        if !self.froze() {
            return None;
        }
        Some(if self.was_our_work() {
            FreezeCause::Work
        } else if self.window != WindowPresence::Frontmost {
            FreezeCause::WaitInBackground
        } else if let Some(bottleneck) = machine_load.and_then(|load| load.bottleneck()) {
            FreezeCause::WaitWhileMachineBusy(bottleneck)
        } else {
            FreezeCause::WaitWhileWatched
        })
    }

    pub fn froze(&self) -> bool {
        self.total() > FROZEN_AFTER
    }

    /// Whether its own thread ran past the freeze threshold: our work,
    /// whatever else the machine did.
    fn was_our_work(&self) -> bool {
        self.cpu.is_some_and(|cpu| cpu > FROZEN_AFTER)
    }

    /// Whether the machine's load can change why it froze: not when its own
    /// work froze the UI, nor when the window was in the background.
    fn verdict_depends_on_load(&self) -> bool {
        !self.was_our_work() && self.window == WindowPresence::Frontmost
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
    /// The UI thread's CPU time as the frame under way began.
    cpu_at_current_start: Option<Duration>,
    /// Counted as a frame begins.
    frames_per_second: f64,
    /// Told when a frame begins, which phase it is in, and when it ends.
    #[cfg(not(target_arch = "wasm32"))]
    watchdog: Option<FreezeWatchdog>,
    /// The frames that froze the UI, and when each ended, oldest first: each
    /// waits here until it is judged, which [`KEPT_FOR`] does not limit.
    pending_freezes: VecDeque<(FrameWork, Instant)>,
    /// When the user was last told a freeze was their machine's.
    machine_noticed_at: Option<Instant>,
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
    /// [`Phase::BeforeFrame`]. `thread_cpu_time` is the UI thread's, when the
    /// OS says; `window` is where the window is now.
    pub fn begin_frame(
        &mut self,
        now: Instant,
        thread_cpu_time: Option<Duration>,
        window: WindowPresence,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(watchdog) = &self.watchdog {
            watchdog.frame_began();
        }
        self.enter(Phase::BeforeFrame);
        let started = FrameWork {
            started: now,
            phases: [Duration::ZERO; Phase::COUNT],
            task_slices: Vec::new(),
            cpu: None,
            window,
        };
        if let Some(mut done) = self.current.replace(started) {
            done.cpu = (thread_cpu_time.zip(self.cpu_at_current_start))
                .map(|(now, at_start)| now.saturating_sub(at_start));
            // A window hidden halfway through counts as hidden.
            done.window = done.window.min(window);
            if done.froze() {
                self.pending_freezes.push_back((done.clone(), now));
            }
            self.frames.push_back(done);
        }
        self.cpu_at_current_start = thread_cpu_time;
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

    /// The freezes judged since the last call, oldest first, each once. A
    /// frame that waited is judged only once the machine's load over all of
    /// it is sampled, within about the watchdog's `CHECK_EVERY` of its end;
    /// one whose own work froze the UI is ours whatever the load, and judged
    /// at once.
    pub fn judge_pending_freezes(&mut self) -> Vec<Freeze> {
        #[cfg(not(target_arch = "wasm32"))]
        let watchdog = self.watchdog.as_ref();
        judge(&mut self.pending_freezes, |started, ended| {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(watchdog) = watchdog {
                return watchdog.sampled_load_over(started, ended);
            }
            let _ = (started, ended);
            SampledLoad::Unknown
        })
    }

    /// Whether a freeze waits for the machine's load to be sampled: the
    /// editor then runs a frame soon after, even idle, to judge it.
    pub fn has_pending_freezes(&self) -> bool {
        !self.pending_freezes.is_empty()
    }

    /// Whether `freeze`, which the machine caused, is worth telling the
    /// user about - and when it is, counts it as told: they felt it, and none
    /// was told in the last [`MACHINE_NOTICE_EVERY`].
    pub fn claim_machine_notice(&mut self, freeze: &Freeze, now: Instant) -> bool {
        let is_due = freeze.was_felt()
            && self
                .machine_noticed_at
                .is_none_or(|at| now.saturating_duration_since(at) > MACHINE_NOTICE_EVERY);
        if is_due {
            self.machine_noticed_at = Some(now);
        }
        is_due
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

    fn milliseconds(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    /// A frame begun at `at`, the window frontmost, the CPU time unknown.
    fn begin(frame_times: &mut EditorFrameTimes, at: Instant) {
        frame_times.begin_frame(at, None, WindowPresence::Frontmost);
    }

    /// Why one frame froze: its phases taking `wall`, its thread running
    /// `cpu`, the window `window` as it began and `then` as it ended.
    fn freeze_of(
        wall: Duration,
        cpu: Option<Duration>,
        window: WindowPresence,
        then: WindowPresence,
    ) -> Option<FreezeCause> {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        let cpu_at_start = cpu.map(|_| milliseconds(1000));
        frame_times.begin_frame(start, cpu_at_start, window);
        frame_times.add_phase_time(Phase::Tessellate, wall);
        let cpu_at_end = cpu_at_start.zip(cpu).map(|(at_start, cpu)| at_start + cpu);
        frame_times.begin_frame(start + wall, cpu_at_end, then);
        frame_times
            .judge_pending_freezes()
            .pop()
            .map(|freeze| freeze.cause)
    }

    /// A frame of the UI phase taking `took`, its thread running `cpu`, the
    /// window frontmost.
    fn frame(took: Duration, cpu: Option<Duration>) -> FrameWork {
        let mut phases = [Duration::ZERO; Phase::COUNT];
        phases[Phase::Ui as usize] = took;
        FrameWork {
            started: Instant::now(),
            phases,
            task_slices: Vec::new(),
            cpu,
            window: WindowPresence::Frontmost,
        }
    }

    fn memory_used_by_others(memory_used: f64) -> MachineLoad {
        MachineLoad {
            memory_used,
            ..MachineLoad::default()
        }
    }

    #[test]
    fn a_frame_whose_thread_ran_past_the_threshold_is_our_work_wherever_the_window_was() {
        let long = FROZEN_AFTER * 3;
        for window in [WindowPresence::Frontmost, WindowPresence::Unseen] {
            let cause = freeze_of(long, Some(long), window, window);
            assert_eq!(cause, Some(FreezeCause::Work));
            assert!(cause.is_some_and(|cause| cause.not_ours_because().is_none()));
        }
    }

    #[test]
    fn a_long_frame_whose_thread_barely_ran_is_reported_only_while_frontmost() {
        let long = FROZEN_AFTER * 3;
        let barely = Some(milliseconds(5));
        let frontmost = WindowPresence::Frontmost;
        // A synchronous wait the user sat through is real.
        assert_eq!(
            freeze_of(long, barely, frontmost, frontmost),
            Some(FreezeCause::WaitWhileWatched)
        );
        // Not knowing the CPU time, the wall time alone decides.
        assert_eq!(
            freeze_of(long, None, frontmost, frontmost),
            Some(FreezeCause::WaitWhileWatched)
        );
        for window in [WindowPresence::Unfocused, WindowPresence::Unseen] {
            for cpu in [barely, None] {
                let cause = freeze_of(long, cpu, window, window);
                assert_eq!(cause, Some(FreezeCause::WaitInBackground));
                assert!(cause.is_some_and(|cause| cause.not_ours_because().is_some()));
            }
        }
        // Covered halfway through the frame.
        assert_eq!(
            freeze_of(long, barely, frontmost, WindowPresence::Unseen),
            Some(FreezeCause::WaitInBackground)
        );
    }

    /// A wait while the machine's memory or CPUs were nearly full is the
    /// machine stalling every app; our own work stays ours however loaded it
    /// was.
    #[test]
    fn a_wait_while_the_machine_is_heavily_loaded_is_not_reported() {
        let long = FROZEN_AFTER * 3;
        let barely = Some(milliseconds(5));
        let heavy = Some(memory_used_by_others(0.95));
        let cause = frame(long, barely).freeze_cause(heavy);
        assert_eq!(
            cause,
            Some(FreezeCause::WaitWhileMachineBusy(Bottleneck::Memory))
        );
        assert!(cause.is_some_and(|cause| cause.not_ours_because().is_some()));
        assert_eq!(
            frame(long, Some(long)).freeze_cause(heavy),
            Some(FreezeCause::Work)
        );
        assert_eq!(
            frame(long, barely).freeze_cause(Some(memory_used_by_others(0.6))),
            Some(FreezeCause::WaitWhileWatched)
        );
    }

    /// A frame that waited is held until the sample covering it lands, then
    /// judged once, with the frames behind it; one whose own work froze the
    /// UI does not wait.
    #[test]
    fn a_freeze_waits_for_the_machine_s_load_then_is_judged_once() {
        let long = FROZEN_AFTER * 3;
        let barely = Some(milliseconds(5));
        let ended = Instant::now();
        let mut pending =
            VecDeque::from([(frame(long, barely), ended), (frame(long, barely), ended)]);
        assert!(judge(&mut pending, |_, _| SampledLoad::NotYet).is_empty());
        assert_eq!(pending.len(), 2);
        let heavy = SampledLoad::Known(memory_used_by_others(0.95));
        let judged = judge(&mut pending, |_, _| heavy);
        assert_eq!(judged.len(), 2);
        assert!(
            judged
                .iter()
                .all(|freeze| matches!(freeze.cause, FreezeCause::WaitWhileMachineBusy(_)))
        );
        assert!(pending.is_empty());

        let mut ours = VecDeque::from([(frame(long, Some(long)), ended)]);
        let judged = judge(&mut ours, |_, _| SampledLoad::NotYet);
        assert_eq!(judged.len(), 1);
        assert_eq!(judged[0].cause, FreezeCause::Work);
    }

    /// Told once, for a freeze they felt: a short one, or another within the
    /// next minutes, would be the noise that teaches them to ignore it.
    #[test]
    fn the_user_is_told_of_a_machine_s_freeze_rarely() {
        let mut frame_times = EditorFrameTimes::default();
        let now = Instant::now();
        let freeze = |took: Duration| Freeze {
            frame: frame(took, None),
            ended: now,
            machine_load: None,
            cause: FreezeCause::WaitWhileMachineBusy(Bottleneck::Memory),
        };
        let felt = freeze(FELT_AFTER * 2);
        assert!(!frame_times.claim_machine_notice(&freeze(FELT_AFTER / 2), now));
        assert!(frame_times.claim_machine_notice(&felt, now));
        assert!(!frame_times.claim_machine_notice(&felt, now + MACHINE_NOTICE_EVERY / 2));
        assert!(frame_times.claim_machine_notice(&felt, now + MACHINE_NOTICE_EVERY * 2));
    }

    #[test]
    fn a_short_frame_is_no_freeze() {
        let short = FROZEN_AFTER / 2;
        let frontmost = WindowPresence::Frontmost;
        assert_eq!(freeze_of(short, Some(short), frontmost, frontmost), None);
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
    fn a_frame_whose_work_froze_the_ui_is_named_with_its_culprit() {
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        begin(&mut frame_times, start);
        frame_times.add_phase_time(Phase::Ui, milliseconds(4));
        frame_times.add_task_slices(vec![RanEntry {
            kind: "Import",
            took: FROZEN_AFTER,
        }]);
        begin(&mut frame_times, start + FROZEN_AFTER * 2);
        let judged = frame_times.judge_pending_freezes();
        let [frozen] = judged.as_slice() else {
            panic!("one frame froze: {judged:?}");
        };
        assert!(frozen.frame.describe_culprit().contains("Import"));
        frame_times.add_phase_time(Phase::Ui, milliseconds(4));
        begin(&mut frame_times, start + FROZEN_AFTER * 3);
        assert!(
            frame_times.judge_pending_freezes().is_empty(),
            "each freeze is judged once"
        );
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
