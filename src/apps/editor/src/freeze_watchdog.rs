//! A frame that never ends: the UI thread stuck, which nothing on it can
//! report. And the machine's load while the frames ran, which tells a freeze
//! of ours from the machine stalling every app.

use crate::frame_times::{FROZEN_AFTER, Phase};
use machine_info::{MachineLoad, MachineLoadSampler};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use utils::{Result, ResultExt};

/// How long a frame lasts before the log calls the UI stuck: well past the
/// frame times' freeze, so a frame that ends in between is reported.
const STUCK_AFTER: Duration = FROZEN_AFTER.saturating_mul(5);
const CHECK_EVERY: Duration = Duration::from_millis(500);
/// How far back the machine's load is kept: past any freeze still to judge.
const LOADS_KEPT_FOR: Duration = Duration::from_secs(10);

/// What the UI thread tells the watchdog, and what the watchdog measures.
struct Heartbeat {
    origin: Instant,
    /// Whether a frame is under way: between frames, an idle editor waits
    /// for input, which is no freeze.
    in_frame: AtomicBool,
    /// When the frame under way began, in milliseconds since `origin`.
    frame_began: AtomicU64,
    phase: AtomicU8,
    /// The machine's load over each [`CHECK_EVERY`] that ended at the time it
    /// is keyed by, in milliseconds since `origin`, oldest first.
    loads: Mutex<VecDeque<(u64, MachineLoad)>>,
    /// Whether the machine's load is sampled: the OS may not say.
    is_sampling: AtomicBool,
}

impl Heartbeat {
    fn now_in_milliseconds(&self) -> u64 {
        self.milliseconds_at(Instant::now())
    }

    fn milliseconds_at(&self, instant: Instant) -> u64 {
        u64::try_from(instant.saturating_duration_since(self.origin).as_millis())
            .unwrap_or(u64::MAX)
    }
}

/// Watches the frames from a thread of its own, and writes to the log when
/// one lasts too long: if the user then kills the app, its crash marker makes
/// the next launch offer that log; if the frame ends, the frame times report
/// the freeze (`239-Performance Report.md`). Dropping it does not stop its
/// thread, which lives until the process ends.
pub struct FreezeWatchdog {
    heartbeat: Arc<Heartbeat>,
}

impl FreezeWatchdog {
    pub fn start() -> Result<Self> {
        let heartbeat = Arc::new(Heartbeat {
            origin: Instant::now(),
            in_frame: AtomicBool::new(false),
            frame_began: AtomicU64::new(0),
            phase: AtomicU8::new(Phase::BeforeFrame as u8),
            loads: Mutex::new(VecDeque::new()),
            // Until the watchdog's thread says otherwise: a freeze is held
            // for its first sample rather than judged without it.
            is_sampling: AtomicBool::new(true),
        });
        let watched = heartbeat.clone();
        std::thread::Builder::new()
            .name("freeze-watchdog".to_owned())
            .spawn(move || watch(&watched))
            .context("could not start the freeze watchdog's thread")?;
        Ok(Self { heartbeat })
    }

    pub fn frame_began(&self) {
        let heartbeat = &self.heartbeat;
        heartbeat
            .frame_began
            .store(heartbeat.now_in_milliseconds(), Ordering::Relaxed);
        heartbeat.in_frame.store(true, Ordering::Relaxed);
    }

    pub fn enter(&self, phase: Phase) {
        self.heartbeat.phase.store(phase as u8, Ordering::Relaxed);
    }

    pub fn frame_ended(&self) {
        self.heartbeat.in_frame.store(false, Ordering::Relaxed);
    }

    /// How loaded the machine was from `started` to `ended`.
    pub fn machine_load_between(&self, started: Instant, ended: Instant) -> MachineLoadOver {
        if !self.heartbeat.is_sampling.load(Ordering::Relaxed) {
            return MachineLoadOver::Unknown;
        }
        let (from, to) = (
            self.heartbeat.milliseconds_at(started),
            self.heartbeat.milliseconds_at(ended),
        );
        let loads = utils::lock(&self.heartbeat.loads);
        if loads.back().is_none_or(|(at, _)| *at < to) {
            return MachineLoadOver::NotYetSampled;
        }
        match heaviest_between(&loads, from, to) {
            Some(load) => MachineLoadOver::Known(load),
            None => MachineLoadOver::Unknown,
        }
    }
}

/// How loaded the machine was over a span of time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MachineLoadOver {
    /// The heaviest it was.
    Known(MachineLoad),
    /// The sample covering the span's end is still to come, within
    /// [`CHECK_EVERY`].
    NotYetSampled,
    /// The OS does not say, or the span is older than what is kept.
    Unknown,
}

/// The heaviest of the `loads` overlapping `from`..`to`, each covering the
/// [`CHECK_EVERY`] before the time it is keyed by.
fn heaviest_between(
    loads: &VecDeque<(u64, MachineLoad)>,
    from: u64,
    to: u64,
) -> Option<MachineLoad> {
    let check_every = CHECK_EVERY.as_millis() as u64;
    loads
        .iter()
        .filter(|(at, _)| *at > from && at.saturating_sub(check_every) < to)
        .map(|(_, load)| *load)
        .reduce(MachineLoad::max)
}

/// A change the watchdog logs.
#[derive(Debug, PartialEq)]
enum Change {
    Stuck {
        phase: Phase,
        lasted: Duration,
    },
    /// Noticed up to [`CHECK_EVERY`] after the frame ended.
    Answers {
        lasted_at_most: Duration,
    },
}

fn watch(heartbeat: &Heartbeat) {
    let mut stuck_frame = None;
    // Without it, every freeze is judged on the UI thread's own times.
    let mut sampler = MachineLoadSampler::new().ok();
    heartbeat
        .is_sampling
        .store(sampler.is_some(), Ordering::Relaxed);
    loop {
        std::thread::sleep(CHECK_EVERY);
        if let Some(sampler) = &mut sampler {
            let load = sampler.sample();
            let now = heartbeat.now_in_milliseconds();
            let mut loads = utils::lock(&heartbeat.loads);
            loads.push_back((now, load));
            let kept_for = LOADS_KEPT_FOR.as_millis() as u64;
            while loads
                .front()
                .is_some_and(|(at, _)| now.saturating_sub(*at) > kept_for)
            {
                loads.pop_front();
            }
        }
        let frame = heartbeat
            .in_frame
            .load(Ordering::Relaxed)
            .then(|| heartbeat.frame_began.load(Ordering::Relaxed));
        let phase =
            Phase::from_repr(heartbeat.phase.load(Ordering::Relaxed)).unwrap_or(Phase::BeforeFrame);
        // Logged rather than reported: the error sink runs on the UI thread,
        // which is the one stuck. The log reaches us with the crash prompt.
        match what_changed(
            frame,
            heartbeat.now_in_milliseconds(),
            phase,
            &mut stuck_frame,
        ) {
            Some(Change::Stuck { phase, lasted }) => tracing::info!(
                target: "coollab::freeze",
                "the UI is stuck: a frame has lasted {:.0} s, in its `{}` phase",
                lasted.as_secs_f64(),
                <&str>::from(phase)
            ),
            Some(Change::Answers { lasted_at_most }) => tracing::info!(
                target: "coollab::freeze",
                "the UI answers again, after a frame of at most {:.1} s",
                lasted_at_most.as_secs_f64()
            ),
            None => {}
        }
    }
}

/// What changed, given the frame under way (when it began, `None` between
/// frames) and the stuck frame already logged, which it updates.
fn what_changed(
    frame_began: Option<u64>,
    now_in_milliseconds: u64,
    phase: Phase,
    stuck_frame: &mut Option<u64>,
) -> Option<Change> {
    let lasted = |began: u64| Duration::from_millis(now_in_milliseconds.saturating_sub(began));
    if let Some(stuck) = *stuck_frame
        && frame_began != Some(stuck)
    {
        *stuck_frame = None;
        return Some(Change::Answers {
            lasted_at_most: lasted(stuck),
        });
    }
    let began = frame_began?;
    if stuck_frame.is_some() || lasted(began) < STUCK_AFTER {
        return None;
    }
    *stuck_frame = Some(began);
    Some(Change::Stuck {
        phase,
        lasted: lasted(began),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_frame_is_logged_once_and_its_end_once() {
        let mut stuck = None;
        let stuck_after = STUCK_AFTER.as_millis() as u64;
        let began = Some(1_000);
        let ui = Phase::Ui;
        assert_eq!(
            what_changed(began, 1_000 + stuck_after - 1, ui, &mut stuck),
            None
        );
        assert!(matches!(
            what_changed(began, 1_000 + stuck_after, ui, &mut stuck),
            Some(Change::Stuck {
                phase: Phase::Ui,
                ..
            })
        ));
        assert_eq!(
            what_changed(began, 1_000 + stuck_after * 2, ui, &mut stuck),
            None
        );
        assert!(matches!(
            what_changed(None, 1_000 + stuck_after * 3, ui, &mut stuck),
            Some(Change::Answers { .. })
        ));
        assert_eq!(
            what_changed(None, 1_000 + stuck_after * 4, ui, &mut stuck),
            None
        );
    }

    /// Only the samples measured while the frame ran count: a sample covers
    /// the half second before it, so the first one ending after the frame
    /// still overlaps it, and one ending as it began does not.
    #[test]
    fn a_frame_s_machine_load_is_the_heaviest_sampled_while_it_ran() {
        let load = |memory_used| MachineLoad {
            memory_used,
            cpu_busy: 0.0,
        };
        let loads = VecDeque::from([
            (1_000, load(0.99)),
            (1_500, load(0.2)),
            (2_000, load(0.5)),
            (2_500, load(0.3)),
            (3_000, load(0.98)),
        ]);
        let during = heaviest_between(&loads, 1_000, 2_100).unwrap();
        assert_eq!(during.memory_used, 0.5);
        assert_eq!(heaviest_between(&loads, 4_000, 5_000), None);
    }

    #[test]
    fn an_idle_editor_between_frames_is_never_stuck() {
        let mut stuck = None;
        assert_eq!(what_changed(None, 3_600_000, Phase::Ui, &mut stuck), None);
    }
}
