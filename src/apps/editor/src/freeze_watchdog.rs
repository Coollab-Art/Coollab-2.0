//! A frame that never ends: the UI thread stuck, which nothing on it can
//! report.

use crate::frame_times::{FROZEN_AFTER, Phase};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use utils::{Result, ResultExt};

/// How long a frame lasts before the log calls the UI stuck: well past the
/// frame times' freeze, so a frame that ends in between is reported.
const STUCK_AFTER: Duration = FROZEN_AFTER.saturating_mul(5);
const CHECK_EVERY: Duration = Duration::from_millis(500);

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

impl Heartbeat {
    fn now_in_milliseconds(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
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
    loop {
        std::thread::sleep(CHECK_EVERY);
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

    #[test]
    fn an_idle_editor_between_frames_is_never_stuck() {
        let mut stuck = None;
        assert_eq!(what_changed(None, 3_600_000, Phase::Ui, &mut stuck), None);
    }
}
