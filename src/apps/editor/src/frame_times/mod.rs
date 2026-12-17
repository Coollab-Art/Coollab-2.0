//! What each frame of the editor took on the UI thread, phase by phase:
//! always measured, the last seconds kept
//! (`238-Editor Frame Times and Bench.md`).

mod freeze;
mod summary;

pub use freeze::{FROZEN_AFTER, Freeze, FreezeCause, SampledLoad, UiFroze};
pub use summary::FrameTimesSummary;

use serde::Serialize;
use std::collections::{HashSet, VecDeque};
use std::time::Duration;
use strum::{EnumCount, IntoEnumIterator};
use tasks::RanEntry;
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use crate::freeze_watchdog::FreezeWatchdog;

/// How far back the frames go.
const KEPT_FOR: Duration = Duration::from_secs(30);

/// A part of a frame, in the order a frame runs them: its declaration order
/// is its index in [`FrameWork::phases`].
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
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
    /// Before the UI, what none of the phases below it takes: starting a compile, the document's
    /// values projected, the clock advanced, the statuses.
    BeforeFrame,
    /// The Main and Gpu lanes' slices, which run on the UI thread.
    TaskSlices,
    /// A compile that landed swapped in as the preview's simulation.
    ApplyCompile,
    /// Asking the GPU what it finished, never waiting for it.
    PollDevice,
    /// The preview's step and render, submitted.
    RenderPreview,
    /// Bringing up to date the Inspector's widget renders, and the UiNodes' thumbnails.
    WidgetRenders,
    Ui,
    AfterFrame,
    /// Waiting for the window's surface to give a texture to draw on: on Metal, until the GPU
    /// has shown an older frame, which waits behind the preview's work.
    AcquireSurface,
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

/// One frame's work on the UI thread.
#[derive(Clone, Debug)]
pub struct FrameWork {
    pub started: Instant,
    /// By [`Phase`], in wall-clock time: what the user waited.
    pub phases: [Duration; Phase::COUNT],
    /// The task slices it ran on the UI thread, in order.
    pub task_slices: Vec<RanEntry>,
    /// How long the UI thread ran on a CPU from this frame's start to its end
    /// ([`EditorFrameTimes::end_frame`]), else to the next's start: `None` while under way, or
    /// when the OS does not say.
    pub cpu: Option<Duration>,
    /// The least present the window was, at its start and at its end.
    pub window: WindowPresence,
    /// Whether the frame before was [`WindowPresence::Unseen`]: the first back on screen.
    pub follows_unseen: bool,
}

impl FrameWork {
    /// All of its phases: what it took, waits and time the OS gave other
    /// threads included.
    pub fn total(&self) -> Duration {
        self.phases.iter().sum()
    }

    /// What took its time: its longest phase, and its longest task slice when that phase is the
    /// slices.
    pub fn culprit(&self) -> Culprit {
        let longest = Phase::iter()
            .max_by_key(|phase| self.phase(*phase))
            .unwrap_or(Phase::Ui);
        match self.task_slices.iter().max_by_key(|entry| entry.took) {
            Some(slice) if longest == Phase::TaskSlices => Culprit::TaskSlice { kind: slice.kind },
            _ => Culprit::Phase(longest),
        }
    }

    /// [`Self::culprit`], in words.
    pub fn describe_culprit(&self) -> String {
        match self.culprit() {
            Culprit::Phase(phase) => format!("its `{}` phase", <&str>::from(phase)),
            Culprit::TaskSlice { kind } => format!("a task slice of `{kind}`"),
        }
    }

    fn phase(&self, phase: Phase) -> Duration {
        self.phases[phase as usize]
    }
}

/// What took a frame's time, from [`FrameWork::culprit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Culprit {
    Phase(Phase),
    /// A task slice of this kind (`Task::kind`), the longest of the frame's.
    TaskSlice {
        kind: &'static str,
    },
}

/// A phase of the frame under way, from [`EditorFrameTimes::begin_phase`].
#[must_use = "a phase is timed once ended with `end_phase`"]
pub struct PhaseTimer {
    phase: Phase,
    began: Instant,
}

/// The UI thread's CPU time now: unknown when the OS does not say, a freeze then judged on its
/// wall time alone.
pub fn thread_cpu_time() -> Option<Duration> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        machine_info::thread_cpu_time().ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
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
    /// The culprit and cause of each freeze of ours reported this session.
    reported_freeze_kinds: HashSet<(Culprit, FreezeCause)>,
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
        let follows_unseen = if let Some(mut done) = self.current.take() {
            // Not ended by `end_frame`: its CPU time counts up to this start.
            if done.cpu.is_none() {
                done.cpu = self.cpu_since_start(thread_cpu_time);
            }
            // A window hidden halfway through counts as hidden.
            done.window = done.window.min(window);
            let was_unseen = done.window == WindowPresence::Unseen;
            if done.froze() {
                self.pending_freezes.push_back((done.clone(), now));
            }
            self.frames.push_back(done);
            was_unseen
        } else {
            false
        };
        self.current = Some(FrameWork {
            started: now,
            phases: [Duration::ZERO; Phase::COUNT],
            task_slices: Vec::new(),
            cpu: None,
            window,
            follows_unseen,
        });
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

    /// The frame under way painted: the last of it the watchdog watches, and of its thread's
    /// CPU time, `thread_cpu_time` now when the OS says.
    pub fn end_frame(&mut self, thread_cpu_time: Option<Duration>) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(watchdog) = &self.watchdog {
            watchdog.frame_ended();
        }
        let cpu = self.cpu_since_start(thread_cpu_time);
        if let Some(current) = &mut self.current {
            current.cpu = cpu;
        }
    }

    fn cpu_since_start(&self, thread_cpu_time: Option<Duration>) -> Option<Duration> {
        (thread_cpu_time.zip(self.cpu_at_current_start))
            .map(|(now, at_start)| now.saturating_sub(at_start))
    }

    /// The frames started over the second before this one began.
    pub fn frames_per_second(&self) -> f64 {
        self.frames_per_second
    }

    /// The frame under way enters `phase`, timed until [`Self::end_phase`].
    pub fn begin_phase(&self, phase: Phase) -> PhaseTimer {
        self.enter(phase);
        PhaseTimer {
            phase,
            began: Instant::now(),
        }
    }

    pub fn end_phase(&mut self, timer: PhaseTimer) {
        self.add_phase_time(timer.phase, timer.began.elapsed());
    }

    pub fn add_phase_time(&mut self, phase: Phase, took: Duration) {
        if let Some(current) = &mut self.current {
            current.phases[phase as usize] += took;
        }
    }

    /// What a lane's poll ran.
    pub fn add_task_slices(&mut self, ran: Vec<RanEntry>) {
        let took = ran.iter().map(|entry| entry.took).sum();
        self.add_phase_time(Phase::TaskSlices, took);
        if let Some(current) = &mut self.current {
            current.task_slices.extend(ran);
        }
    }

    /// The time the frame under way's phases took so far.
    pub fn current_frame_total(&self) -> Duration {
        self.current
            .as_ref()
            .map_or(Duration::ZERO, FrameWork::total)
    }
}
