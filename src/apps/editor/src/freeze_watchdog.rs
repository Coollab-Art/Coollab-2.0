//! A frame that never ends: the UI thread stuck, which nothing on it can
//! report. And the machine's load while the frames ran, which tells a freeze
//! of ours from the machine stalling every app.

use crate::frame_times::{FROZEN_AFTER, Phase, SampledLoad};
use machine_info::{MachineLoad, MachineLoadSampler};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use utils::{Result, ResultExt};

/// How long a frame lasts before the log calls the UI stuck: well past the
/// frame times' freeze, so a frame that ends in between is reported.
const STUCK_AFTER: Duration = FROZEN_AFTER.saturating_mul(5);
/// How often the watchdog looks at the frame under way and samples the
/// machine's load: how late a freeze may be judged.
pub const CHECK_EVERY: Duration = Duration::from_millis(500);
/// How far back the machine's load is kept: past any freeze still to judge.
/// The editor asks for a frame while one waits, but a minimized window may
/// get none until it is restored. A sample costs a few dozen bytes.
const LOADS_KEPT_FOR: Duration = Duration::from_secs(10 * 60);

/// What the UI thread tells the watchdog.
struct Heartbeat {
    origin: Instant,
    /// Whether a frame is under way: between frames, an idle editor waits
    /// for input, which is no freeze.
    in_frame: AtomicBool,
    /// When the frame under way began, in milliseconds since `origin`.
    frame_began: AtomicU64,
    phase: AtomicU8,
}

/// What the watchdog measured of the machine's load, for the UI thread.
struct MachineLoadHistory {
    /// Each sample, oldest first.
    samples: Mutex<VecDeque<LoadSample>>,
    /// Whether the OS lets the load be sampled: assumed until the watchdog's
    /// thread finds out, so a freeze waits for its first sample rather than
    /// being judged without it.
    can_sample: AtomicBool,
}

/// The machine's load from one sample to the next, in milliseconds since the
/// watchdog's origin: a span of its own, as long as the watchdog's thread
/// actually slept - longer, on a machine slow enough to stall it.
#[derive(Clone, Copy, Debug)]
struct LoadSample {
    from_in_milliseconds: u64,
    to_in_milliseconds: u64,
    load: MachineLoad,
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
    loads: Arc<MachineLoadHistory>,
}

impl FreezeWatchdog {
    pub fn start() -> Result<Self> {
        let heartbeat = Arc::new(Heartbeat {
            origin: Instant::now(),
            in_frame: AtomicBool::new(false),
            frame_began: AtomicU64::new(0),
            phase: AtomicU8::new(Phase::BeforeFrame as u8),
        });
        let loads = Arc::new(MachineLoadHistory {
            samples: Mutex::new(VecDeque::new()),
            can_sample: AtomicBool::new(true),
        });
        let (watched, sampled) = (heartbeat.clone(), loads.clone());
        std::thread::Builder::new()
            .name("freeze-watchdog".to_owned())
            .spawn(move || watch(&watched, &sampled))
            .context("could not start the freeze watchdog's thread")?;
        Ok(Self { heartbeat, loads })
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

    /// The heaviest the samples overlapping `started`..`ended` say the
    /// machine was.
    pub fn sampled_load_over(&self, started: Instant, ended: Instant) -> SampledLoad {
        sampled_load_over(
            &utils::lock(&self.loads.samples),
            self.loads.can_sample.load(Ordering::Relaxed),
            self.heartbeat.milliseconds_at(started),
            self.heartbeat.milliseconds_at(ended),
        )
    }
}

/// What `samples` say over `from`..`to`.
fn sampled_load_over(
    samples: &VecDeque<LoadSample>,
    can_sample: bool,
    from_in_milliseconds: u64,
    to_in_milliseconds: u64,
) -> SampledLoad {
    if !can_sample {
        return SampledLoad::Unknown;
    }
    if samples
        .back()
        .is_none_or(|sample| sample.to_in_milliseconds < to_in_milliseconds)
    {
        return SampledLoad::NotYet;
    }
    // Newest first, so a recent span stops early among ten minutes of them.
    samples
        .iter()
        .rev()
        .skip_while(|sample| sample.from_in_milliseconds >= to_in_milliseconds)
        .take_while(|sample| sample.to_in_milliseconds > from_in_milliseconds)
        .map(|sample| sample.load)
        .reduce(MachineLoad::heavier_of_each)
        .map_or(SampledLoad::Unknown, SampledLoad::Known)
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

fn watch(heartbeat: &Heartbeat, loads: &MachineLoadHistory) {
    let mut stuck_frame = None;
    let mut sampler = match MachineLoadSampler::new() {
        Ok(sampler) => Some(sampler),
        Err(error) => {
            stop_sampling(loads, &error);
            None
        }
    };
    let mut sampled_since = heartbeat.now_in_milliseconds();
    loop {
        std::thread::sleep(CHECK_EVERY);
        if let Some(sampling) = &mut sampler {
            match sampling.sample() {
                Ok(load) => {
                    let now = heartbeat.now_in_milliseconds();
                    record(loads, sampled_since, now, load);
                    sampled_since = now;
                }
                Err(error) => {
                    stop_sampling(loads, &error);
                    sampler = None;
                }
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

/// Adds the load from `from` to `to`, and forgets what is older than
/// [`LOADS_KEPT_FOR`].
fn record(loads: &MachineLoadHistory, from: u64, to: u64, load: MachineLoad) {
    let mut samples = utils::lock(&loads.samples);
    samples.push_back(LoadSample {
        from_in_milliseconds: from,
        to_in_milliseconds: to,
        load,
    });
    let kept_for = LOADS_KEPT_FOR.as_millis() as u64;
    while samples
        .front()
        .is_some_and(|sample| to.saturating_sub(sample.to_in_milliseconds) > kept_for)
    {
        samples.pop_front();
    }
}

/// From then on, every freeze is judged on the UI thread's own times, which
/// the log says, for whoever reads a report of one.
fn stop_sampling(loads: &MachineLoadHistory, error: &utils::Error) {
    loads.can_sample.store(false, Ordering::Relaxed);
    tracing::info!(
        target: "coollab::freeze",
        "the machine's load can't be sampled, so a freeze it causes is reported as ours: {error}"
    );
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

    /// Samples taken from `from` on, one after another, each lasting its
    /// milliseconds, at the memory use given.
    fn samples(from: u64, spans: &[(u64, f64)]) -> VecDeque<LoadSample> {
        let mut at = from;
        spans
            .iter()
            .map(|(lasted, memory_used)| {
                let sample = LoadSample {
                    from_in_milliseconds: at,
                    to_in_milliseconds: at + lasted,
                    load: MachineLoad {
                        memory_used: *memory_used,
                        ..MachineLoad::default()
                    },
                };
                at += lasted;
                sample
            })
            .collect()
    }

    /// Only the samples overlapping the frame count: the one that ended as
    /// it began does not, the one still running when it ended does - however
    /// long the watchdog's thread was kept from sampling.
    #[test]
    fn a_frame_s_load_is_the_heaviest_of_the_samples_overlapping_it() {
        // From 500 to 1_000, 2_000, 2_500, 3_000: one sample a second late.
        let loads = samples(500, &[(500, 0.99), (1_000, 0.2), (500, 0.6), (500, 0.98)]);
        let SampledLoad::Known(during) = sampled_load_over(&loads, true, 1_000, 2_100) else {
            panic!("sampled");
        };
        assert_eq!(during.memory_used, 0.6);
        // A frame lying wholly inside the late sample.
        let SampledLoad::Known(inside) = sampled_load_over(&loads, true, 1_200, 1_700) else {
            panic!("sampled");
        };
        assert_eq!(inside.memory_used, 0.2);
    }

    /// A frame ending after the last sample waits for the next; one older
    /// than what is kept, or with nothing sampled at all, is judged without.
    #[test]
    fn a_frame_not_sampled_yet_waits_and_one_never_sampled_does_not() {
        let loads = samples(0, &[(500, 0.5), (500, 0.5)]);
        assert_eq!(
            sampled_load_over(&loads, true, 800, 1_200),
            SampledLoad::NotYet
        );
        assert_eq!(
            sampled_load_over(&VecDeque::new(), true, 0, 100),
            SampledLoad::NotYet
        );
        let forgotten = samples(5_000, &[(500, 0.5)]);
        assert_eq!(
            sampled_load_over(&forgotten, true, 100, 400),
            SampledLoad::Unknown
        );
        assert_eq!(
            sampled_load_over(&loads, false, 800, 1_200),
            SampledLoad::Unknown
        );
    }

    #[test]
    fn an_idle_editor_between_frames_is_never_stuck() {
        let mut stuck = None;
        assert_eq!(what_changed(None, 3_600_000, Phase::Ui, &mut stuck), None);
    }
}
