//! Telling a frozen frame of ours from the machine stalling us.

use super::{EditorFrameTimes, FrameWork, WindowPresence};
use crate::preview_profile::PreviewFrames;
use profiler::FlightSlice;
use machine_info::{Bottleneck, MachineLoad};
use std::collections::VecDeque;
use std::time::Duration;
use utils::in_milliseconds;
use web_time::Instant;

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
    /// The same while a preview frame whose work may have run over it took past half the
    /// threshold (its GPU time, or its CPU time on a device without timestamps): the UI's draw
    /// queues behind up to two of its frames (`runtime::FramesInFlight`), the cost of the user's
    /// scene, which the slow-preview status tells them.
    // TODO(Profiling) Keep the UI smooth while a slow preview fills the GPU's queue (`Slow Preview Starves the UI.md`).
    WaitBehindPreview,
    /// The first frame back on screen after the window was unseen, its thread running less than
    /// [`OURS_BACK_FROM_UNSEEN_PAST`]: the OS paging back in the memory of an app it throttled,
    /// which it counts as the app's time.
    BackFromUnseen,
}

/// A preview frame taking past this explains a freeze by itself: the UI's draw waits behind two
/// of them. Half of [`FROZEN_AFTER`].
const PREVIEW_EXPLAINS_A_FREEZE_PAST: Duration = if cfg!(debug_assertions) {
    Duration::from_millis(1500)
} else {
    Duration::from_millis(150)
};
/// Past this, the first frame back from unseen ran work of ours, not only the OS paging the app
/// back in.
const OURS_BACK_FROM_UNSEEN_PAST: Duration = FROZEN_AFTER.saturating_mul(3);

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
            FreezeCause::WaitBehindPreview => {
                Some("the UI's draw waiting behind the preview's on the GPU")
            }
            FreezeCause::BackFromUnseen => {
                Some("the OS bringing back an app it throttled while unseen")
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

/// How long a freeze waits for the GPU times of the preview frames that may have run over it,
/// before it is judged without them: a preview that stopped rendering counts none.
const PREVIEW_TIMES_AWAITED_FOR: Duration = Duration::from_secs(3);

/// Judges the `pending` freezes in order, as of `now`, `sampled_load_over` saying the machine's
/// load over each and `slowest_preview_frame_over` the preview's slowest frame around it; stops at
/// the first whose verdict waits for one of them.
fn judge(
    pending: &mut VecDeque<(FrameWork, Instant)>,
    sampled_load_over: impl Fn(Instant, Instant) -> SampledLoad,
    slowest_preview_frame_over: impl Fn(Instant, Instant) -> PreviewFrames,
    now: Instant,
) -> Vec<Freeze> {
    let mut judged = Vec::new();
    while let Some((frame, ended)) = pending.pop_front() {
        let slowest_preview_frame = if frame.verdict_depends_on_preview() {
            match slowest_preview_frame_over(frame.started, ended) {
                PreviewFrames::Known(slowest) => Some(slowest),
                PreviewFrames::NotYet
                    if now.saturating_duration_since(ended) < PREVIEW_TIMES_AWAITED_FOR =>
                {
                    pending.push_front((frame, ended));
                    break;
                }
                PreviewFrames::NotYet => None,
            }
        } else {
            None
        };
        let machine_load = match sampled_load_over(frame.started, ended) {
            SampledLoad::Known(load) => Some(load),
            SampledLoad::NotYet if frame.verdict_depends_on_load(slowest_preview_frame) => {
                pending.push_front((frame, ended));
                break;
            }
            SampledLoad::NotYet | SampledLoad::Unknown => None,
        };
        if let Some(cause) = frame.freeze_cause(slowest_preview_frame, machine_load) {
            judged.push(Freeze {
                frame,
                ended,
                machine_load,
                slowest_preview_frame,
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
    /// The UiNodes' time in the slowest preview frame whose work may have run while it did:
    /// `None` when its verdict did not need it, or its times never came.
    pub slowest_preview_frame: Option<Duration>,
    pub cause: FreezeCause,
}

impl Freeze {
    /// Long enough for the user to have felt it.
    pub fn was_felt(&self) -> bool {
        self.frame.total() > FELT_AFTER
    }

    /// How long its thread ran, how long the preview's slowest frame around it took, and how
    /// loaded the machine was, in words, as far as the OS says.
    pub fn describe_load(&self) -> String {
        let mut thread = match self.frame.cpu {
            Some(cpu) => format!("its thread ran for {:.0} ms of it", in_milliseconds(cpu)),
            None => "its thread's CPU time is unknown".to_owned(),
        };
        if let Some(slowest) = self.slowest_preview_frame {
            thread += &format!(
                ", the preview's slowest frame around it took {:.0} ms",
                in_milliseconds(slowest)
            );
        }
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
/// The scopes the UI thread ran in a frozen frame, as an indented tree, a scope's nested ones
/// under it: those past a hundredth of the frame, so the few that took its time stand out. What
/// the frame's phases cannot say: which call in a phase waited.
pub fn describe_calls(mut slices: Vec<FlightSlice>, frame_took: Duration) -> String {
    const MOST_LINES: usize = 40;
    const DEEPEST: usize = 8;
    let shortest = frame_took / 100;
    slices.sort_by_key(|slice| (slice.entered_at, std::cmp::Reverse(slice.took)));
    let mut lines = Vec::new();
    // The ends of the scopes enclosing the one at hand, outermost first.
    let mut enclosing: Vec<Instant> = Vec::new();
    for slice in slices {
        let ended_at = slice.entered_at + slice.took;
        while enclosing.last().is_some_and(|end| *end < ended_at) {
            enclosing.pop();
        }
        let depth = enclosing.len();
        enclosing.push(ended_at);
        if slice.took < shortest || depth >= DEEPEST {
            continue;
        }
        if lines.len() == MOST_LINES {
            lines.push(format!("{}...", "  ".repeat(depth)));
            break;
        }
        lines.push(format!(
            "{}{} {:.0} ms",
            "  ".repeat(depth),
            slice.scope,
            in_milliseconds(slice.took)
        ));
    }
    lines.join("\n")
}

impl FrameWork {
    /// Why it froze the UI, when it did, `slowest_preview_frame` the UiNodes' time in the slowest
    /// preview frame whose work may have run over it.
    pub fn freeze_cause(
        &self,
        slowest_preview_frame: Option<Duration>,
        machine_load: Option<MachineLoad>,
    ) -> Option<FreezeCause> {
        if !self.froze() {
            return None;
        }
        Some(if self.is_back_from_unseen() {
            FreezeCause::BackFromUnseen
        } else if self.was_our_work() {
            FreezeCause::Work
        } else if self.window != WindowPresence::Frontmost {
            FreezeCause::WaitInBackground
        } else if explains_a_wait(slowest_preview_frame) {
            FreezeCause::WaitBehindPreview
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

    fn is_back_from_unseen(&self) -> bool {
        self.follows_unseen && self.cpu.is_none_or(|cpu| cpu <= OURS_BACK_FROM_UNSEEN_PAST)
    }

    /// Whether the preview's frames can change why it froze: only for a wait while frontmost, its
    /// own work and the window's whereabouts deciding the rest.
    fn verdict_depends_on_preview(&self) -> bool {
        !self.is_back_from_unseen()
            && !self.was_our_work()
            && self.window == WindowPresence::Frontmost
    }

    /// Whether the machine's load can change why it froze: not when the preview explains it,
    /// `slowest_preview_frame` as [`Self::freeze_cause`] takes it.
    fn verdict_depends_on_load(&self, slowest_preview_frame: Option<Duration>) -> bool {
        self.verdict_depends_on_preview() && !explains_a_wait(slowest_preview_frame)
    }
}

/// Whether a preview frame taking `slowest_preview_frame` makes the UI's draw wait long enough
/// behind it to freeze.
fn explains_a_wait(slowest_preview_frame: Option<Duration>) -> bool {
    slowest_preview_frame.is_some_and(|slowest| slowest > PREVIEW_EXPLAINS_A_FREEZE_PAST)
}

impl EditorFrameTimes {
    /// The freezes judged since the last call, oldest first, each once. A frame that waited
    /// while frontmost is judged only once the GPU times of the preview frames that may have run
    /// over it came back (at most [`PREVIEW_TIMES_AWAITED_FOR`] after its end), and, unless they
    /// explain it, the machine's load over all of it is sampled, within about the watchdog's
    /// `CHECK_EVERY` of its end; one whose own work froze the UI is ours whatever they say, and
    /// judged at once. `slowest_preview_frame_over` as `PreviewProfile::slowest_frame_over`.
    pub fn judge_pending_freezes(
        &mut self,
        slowest_preview_frame_over: impl Fn(Instant, Instant) -> PreviewFrames,
        now: Instant,
    ) -> Vec<Freeze> {
        #[cfg(not(target_arch = "wasm32"))]
        let watchdog = self.watchdog.as_ref();
        let sampled_load_over = |started, ended| {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(watchdog) = watchdog {
                return watchdog.sampled_load_over(started, ended);
            }
            let _ = (started, ended);
            SampledLoad::Unknown
        };
        judge(
            &mut self.pending_freezes,
            sampled_load_over,
            slowest_preview_frame_over,
            now,
        )
    }

    /// Whether a freeze waits for the machine's load to be sampled: the
    /// editor then runs a frame soon after, even idle, to judge it.
    pub fn has_pending_freezes(&self) -> bool {
        !self.pending_freezes.is_empty()
    }

    /// Whether `freeze`, of ours, is the first this session of its culprit and cause - and when
    /// it is, counts it as reported: another like it tells us nothing its report did not, and a
    /// user asked to report it again and again learns to dismiss reports.
    pub fn claim_first_report(&mut self, freeze: &Freeze) -> bool {
        let kind = (freeze.frame.describe_culprit(), freeze.cause);
        let is_first = !self.reported_freeze_kinds.contains(&kind);
        if is_first {
            self.reported_freeze_kinds.push(kind);
        }
        is_first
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_times::Phase;
    use strum::EnumCount;
    use tasks::RanEntry;

    fn milliseconds(value: u64) -> Duration {
        Duration::from_millis(value)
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
        judge_now(&mut frame_times)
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
            follows_unseen: false,
        }
    }

    /// What a preview that never rendered says of any span.
    fn no_preview_frames(_: Instant, _: Instant) -> PreviewFrames {
        PreviewFrames::Known(Duration::ZERO)
    }

    /// The freezes pending in `frame_times`, judged now, no preview having rendered.
    fn judge_now(frame_times: &mut EditorFrameTimes) -> Vec<Freeze> {
        frame_times.judge_pending_freezes(no_preview_frames, Instant::now())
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
        let cause = frame(long, barely).freeze_cause(None, heavy);
        assert_eq!(
            cause,
            Some(FreezeCause::WaitWhileMachineBusy(Bottleneck::Memory))
        );
        assert!(cause.is_some_and(|cause| cause.not_ours_because().is_some()));
        assert_eq!(
            frame(long, Some(long)).freeze_cause(None, heavy),
            Some(FreezeCause::Work)
        );
        assert_eq!(
            frame(long, barely).freeze_cause(None, Some(memory_used_by_others(0.6))),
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
        assert!(judge(&mut pending, |_, _| SampledLoad::NotYet, no_preview_frames, Instant::now()).is_empty());
        assert_eq!(pending.len(), 2);
        let heavy = SampledLoad::Known(memory_used_by_others(0.95));
        let judged = judge(&mut pending, |_, _| heavy, no_preview_frames, Instant::now());
        assert_eq!(judged.len(), 2);
        assert!(
            judged
                .iter()
                .all(|freeze| matches!(freeze.cause, FreezeCause::WaitWhileMachineBusy(_)))
        );
        assert!(pending.is_empty());

        let mut ours = VecDeque::from([(frame(long, Some(long)), ended)]);
        let judged = judge(&mut ours, |_, _| SampledLoad::NotYet, no_preview_frames, Instant::now());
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
            slowest_preview_frame: None,
            cause: FreezeCause::WaitWhileMachineBusy(Bottleneck::Memory),
        };
        let felt = freeze(FELT_AFTER * 2);
        assert!(!frame_times.claim_machine_notice(&freeze(FELT_AFTER / 2), now));
        assert!(frame_times.claim_machine_notice(&felt, now));
        assert!(!frame_times.claim_machine_notice(&felt, now + MACHINE_NOTICE_EVERY / 2));
        assert!(frame_times.claim_machine_notice(&felt, now + MACHINE_NOTICE_EVERY * 2));
    }

    /// The UI's draw queues behind the preview's on the one GPU queue: a preview slower than a
    /// frame makes the UI wait for it, the user's scene's cost, which the slow-preview status
    /// tells them (reports 2026-12-10-f1369c77, 2026-12-10-cd97e663, 2026-12-10-2c7c1af9).
    #[test]
    fn a_wait_behind_a_slow_preview_is_the_preview_s() {
        let long = FROZEN_AFTER * 2;
        let barely = Some(milliseconds(5));
        let slow = Some(FROZEN_AFTER);
        let waiting = frame(long, barely);
        let cause = waiting.freeze_cause(slow, None);
        assert_eq!(cause, Some(FreezeCause::WaitBehindPreview));
        assert!(cause.is_some_and(|cause| cause.not_ours_because().is_some()));
        assert!(!waiting.verdict_depends_on_load(slow));

        assert_eq!(
            waiting.freeze_cause(Some(milliseconds(5)), None),
            Some(FreezeCause::WaitWhileWatched)
        );
        let working = frame(long, Some(long));
        assert_eq!(working.freeze_cause(slow, None), Some(FreezeCause::Work));
    }

    /// The first frames of a simulation that just landed are timed a frame or two late: a freeze
    /// waits for their times rather than judging the preview light, then is the preview's when
    /// they say it was slow (reports 2026-12-15-91142a8d, 2026-12-15-d3ee1905: a project opened on
    /// a preview of 113 ms to 1.3 s a frame).
    #[test]
    fn a_freeze_waits_for_the_preview_s_times_then_is_judged_on_them() {
        let long = FROZEN_AFTER * 3;
        let barely = Some(milliseconds(5));
        let ended = Instant::now();
        let mut pending = VecDeque::from([(frame(long, barely), ended)]);
        let known_load = |_, _| SampledLoad::Known(MachineLoad::default());
        let not_yet = |_, _| PreviewFrames::NotYet;
        assert!(judge(&mut pending, known_load, not_yet, ended).is_empty());
        assert_eq!(pending.len(), 1);
        let slow = |_, _| PreviewFrames::Known(FROZEN_AFTER);
        let judged = judge(&mut pending, known_load, slow, ended);
        assert_eq!(judged.len(), 1);
        assert_eq!(judged[0].cause, FreezeCause::WaitBehindPreview);

        // Times that never come - a preview that stopped rendering - are given up on.
        let mut pending = VecDeque::from([(frame(long, barely), ended)]);
        let later = ended + PREVIEW_TIMES_AWAITED_FOR * 2;
        let judged = judge(&mut pending, known_load, not_yet, later);
        assert_eq!(judged.len(), 1);
        assert_eq!(judged[0].cause, FreezeCause::WaitWhileWatched);

        // Our own work does not wait for them.
        let mut ours = VecDeque::from([(frame(long, Some(long)), ended)]);
        let judged = judge(&mut ours, known_load, not_yet, ended);
        assert_eq!(judged.len(), 1);
        assert_eq!(judged[0].cause, FreezeCause::Work);
    }

    /// A frozen frame's calls nest by time, the short ones left out, so the one that waited
    /// shows under its phase.
    #[test]
    fn a_frozen_frame_s_calls_show_the_one_that_waited_under_its_phase() {
        let start = Instant::now();
        let slice = |scope: &str, from: u64, took: u64| FlightSlice {
            scope: scope.into(),
            entered_at: start + milliseconds(from),
            took: milliseconds(took),
        };
        let described = describe_calls(
            vec![
                slice("submit", 12, 480),
                slice("render_preview", 10, 490),
                slice("execute: Blit", 2, 0),
                slice("frame", 0, 500),
            ],
            milliseconds(500),
        );
        let lines: Vec<&str> = described.lines().collect();
        assert_eq!(lines.len(), 3, "{described}");
        for (line, scope) in lines.iter().zip(["frame", "render_preview", "submit"]) {
            assert!(line.contains(scope), "{described}");
        }
        let depth = |line: &str| line.len() - line.trim_start().len();
        let depths: Vec<usize> = described.lines().map(depth).collect();
        assert!(depths[0] < depths[1] && depths[1] < depths[2], "{described}");
    }

    /// Nine reports of one machine's freezes came from one session's few causes, each sent in
    /// one click (reports 2026-12-14-ebf81aea, 2026-12-14-f4d89b17 and their kin).
    #[test]
    fn a_freeze_like_one_already_reported_is_not_reported_again() {
        let mut frame_times = EditorFrameTimes::default();
        let freeze = |took: Duration, phase: Phase, cause: FreezeCause| {
            let mut frame = frame(took, None);
            frame.phases = [Duration::ZERO; Phase::COUNT];
            frame.phases[phase as usize] = took;
            Freeze {
                frame,
                ended: Instant::now(),
                machine_load: None,
                slowest_preview_frame: None,
                cause,
            }
        };
        let watched = FreezeCause::WaitWhileWatched;
        let long = FROZEN_AFTER * 2;
        assert!(frame_times.claim_first_report(&freeze(long, Phase::AcquireSurface, watched)));
        assert!(!frame_times.claim_first_report(&freeze(long * 2, Phase::AcquireSurface, watched)));
        assert!(frame_times.claim_first_report(&freeze(long, Phase::RenderPreview, watched)));
        let work = FreezeCause::Work;
        assert!(frame_times.claim_first_report(&freeze(long, Phase::AcquireSurface, work)));
    }

    /// Back on screen after the OS throttled it, the app pages its memory back in, which the OS
    /// counts as its thread's time (report 2026-12-11-c7e51a0f).
    #[test]
    fn the_frame_after_the_window_was_unseen_is_the_os_waking_us() {
        let long = FROZEN_AFTER * 2;
        let frontmost = WindowPresence::Frontmost;
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        frame_times.begin_frame(
            start,
            Some(Duration::ZERO),
            WindowPresence::Unseen,
        );
        frame_times.begin_frame(
            start + milliseconds(10),
            Some(Duration::ZERO),
            frontmost,
        );
        frame_times.add_phase_time(Phase::Paint, long);
        frame_times.begin_frame(start + long * 2, Some(long), frontmost);
        let causes: Vec<_> = (judge_now(&mut frame_times).into_iter())
            .map(|freeze| freeze.cause)
            .collect();
        assert_eq!(causes, [FreezeCause::BackFromUnseen]);
        assert!(FreezeCause::BackFromUnseen.not_ours_because().is_some());

        // Past it, the frame ran work of ours too.
        let mut frame_times = EditorFrameTimes::default();
        let busy = OURS_BACK_FROM_UNSEEN_PAST * 2;
        frame_times.begin_frame(
            start,
            Some(Duration::ZERO),
            WindowPresence::Unseen,
        );
        frame_times.begin_frame(
            start + milliseconds(10),
            Some(Duration::ZERO),
            frontmost,
        );
        frame_times.add_phase_time(Phase::Paint, busy);
        frame_times.begin_frame(start + busy * 2, Some(busy), frontmost);
        let causes: Vec<_> = (judge_now(&mut frame_times).into_iter())
            .map(|freeze| freeze.cause)
            .collect();
        assert_eq!(causes, [FreezeCause::Work]);
    }

    /// The thread's time between a frame's end and the next's start (events, the OS) is none of
    /// the frame's: weighed against its phases, it made a 300 ms frame read as 381 ms of work
    /// (report 2026-12-11-c7e51a0f).
    #[test]
    fn a_frame_s_cpu_time_ends_with_the_frame() {
        let long = FROZEN_AFTER * 2;
        let frontmost = WindowPresence::Frontmost;
        let mut frame_times = EditorFrameTimes::default();
        let start = Instant::now();
        frame_times.begin_frame(start, Some(Duration::ZERO), frontmost);
        frame_times.add_phase_time(Phase::Paint, long);
        frame_times.end_frame(Some(milliseconds(5)));
        frame_times.begin_frame(start + long * 3, Some(long * 2), frontmost);
        let judged = judge_now(&mut frame_times);
        assert_eq!(judged.len(), 1);
        assert_eq!(judged[0].frame.cpu, Some(milliseconds(5)));
        assert_eq!(judged[0].cause, FreezeCause::WaitWhileWatched);
    }

    #[test]
    fn a_short_frame_is_no_freeze() {
        let short = FROZEN_AFTER / 2;
        let frontmost = WindowPresence::Frontmost;
        assert_eq!(freeze_of(short, Some(short), frontmost, frontmost), None);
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
        let judged = judge_now(&mut frame_times);
        let [frozen] = judged.as_slice() else {
            panic!("one frame froze: {judged:?}");
        };
        assert!(frozen.frame.describe_culprit().contains("Import"));
        frame_times.add_phase_time(Phase::Ui, milliseconds(4));
        begin(&mut frame_times, start + FROZEN_AFTER * 3);
        assert!(
            judge_now(&mut frame_times).is_empty(),
            "each freeze is judged once"
        );
    }
    /// A frame begun at `at`, the window frontmost, the CPU time unknown.
    fn begin(frame_times: &mut EditorFrameTimes, at: Instant) {
        frame_times.begin_frame(at, None, WindowPresence::Frontmost);
    }
}
