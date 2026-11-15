//! A frame that never ends: the UI thread stuck, which nothing on it can
//! report. A thread of its own watches the frame's heartbeat and writes to
//! the log, flushed, when a frame has lasted too long. If the user then
//! kills the app, its crash marker makes the next launch offer that log
//! (`logging/crash.rs`); if the frame ends, the frame times report the
//! freeze (`239-Performance Report.md`).

use crate::frame_times::Phase;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Duration;
use strum::IntoEnumIterator;
use web_time::Instant;

/// A frame lasting this long is stuck: what the log says.
const STUCK_AFTER: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_millis(500);

/// What the UI thread tells the watchdog.
struct Heartbeat {
    /// What it measures from.
    origin: Instant,
    /// When the frame under way began, in milliseconds since `origin`, plus
    /// one; 0 between frames, when an idle editor waits for input.
    frame_began: AtomicU64,
    /// The `Phase` the frame is in, as its index.
    phase: AtomicU8,
}

/// Kept by the editor; the thread ends with the process.
pub struct FreezeWatchdog {
    heartbeat: Arc<Heartbeat>,
}

impl FreezeWatchdog {
    pub fn start() -> utils::Result<Self> {
        let heartbeat = Arc::new(Heartbeat {
            origin: Instant::now(),
            frame_began: AtomicU64::new(0),
            phase: AtomicU8::new(0),
        });
        let watched = heartbeat.clone();
        std::thread::Builder::new()
            .name("freeze-watchdog".to_owned())
            .spawn(move || watch(&watched))
            .map_err(utils::Error::from)?;
        Ok(Self { heartbeat })
    }

    pub fn frame_began(&self) {
        let now = elapsed_milliseconds(&self.heartbeat);
        self.heartbeat.frame_began.store(now + 1, Ordering::Relaxed);
        self.enter(Phase::BeforeFrame);
    }

    pub fn enter(&self, phase: Phase) {
        self.heartbeat.phase.store(phase as u8, Ordering::Relaxed);
    }

    pub fn frame_ended(&self) {
        self.heartbeat.frame_began.store(0, Ordering::Relaxed);
    }
}

fn elapsed_milliseconds(heartbeat: &Heartbeat) -> u64 {
    u64::try_from(heartbeat.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Says once per stuck frame that it is stuck, and how long it lasted once
/// it ends.
fn watch(heartbeat: &Heartbeat) {
    let mut stuck_frame = None;
    loop {
        std::thread::sleep(CHECK_EVERY);
        let line = what_to_log(
            heartbeat.frame_began.load(Ordering::Relaxed),
            elapsed_milliseconds(heartbeat),
            heartbeat.phase.load(Ordering::Relaxed),
            &mut stuck_frame,
        );
        if let Some(line) = line {
            tracing::info!(target: "coollab::freeze", "{line}");
            crate::logging::flush_log();
        }
    }
}

/// What to log now, given the frame under way (`frame_began`, 0 between
/// frames) and the stuck frame already reported, which it updates.
fn what_to_log(
    frame_began: u64,
    now_in_milliseconds: u64,
    phase: u8,
    stuck_frame: &mut Option<u64>,
) -> Option<String> {
    let lasted = |began: u64| {
        Duration::from_millis(now_in_milliseconds.saturating_sub(began.saturating_sub(1)))
    };
    if *stuck_frame != Some(frame_began)
        && let Some(stuck) = stuck_frame.take()
    {
        return Some(format!(
            "the UI answers again, after a frame of at least {:.1} s",
            lasted(stuck).as_secs_f64()
        ));
    }
    if frame_began == 0 || stuck_frame.is_some() || lasted(frame_began) < STUCK_AFTER {
        return None;
    }
    *stuck_frame = Some(frame_began);
    let phase = Phase::iter()
        .nth(usize::from(phase))
        .map_or("unknown", <&str>::from);
    Some(format!(
        "the UI is stuck: a frame has lasted {:.0} s, in its `{phase}` phase",
        lasted(frame_began).as_secs_f64()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_frame_is_logged_once_and_its_end_once() {
        let mut stuck = None;
        let began = 1_001;
        let stuck_after = STUCK_AFTER.as_millis() as u64;
        let ui = Phase::Ui as u8;
        assert!(what_to_log(began, 1_000 + stuck_after - 1, ui, &mut stuck).is_none());
        let line = what_to_log(began, 1_000 + stuck_after, ui, &mut stuck).unwrap();
        assert!(line.contains("ui"), "{line}");
        assert!(what_to_log(began, 1_000 + stuck_after * 2, ui, &mut stuck).is_none());
        assert!(what_to_log(0, 1_000 + stuck_after * 3, ui, &mut stuck).is_some());
        assert!(what_to_log(0, 1_000 + stuck_after * 4, ui, &mut stuck).is_none());
    }

    #[test]
    fn an_idle_editor_between_frames_is_never_stuck() {
        let mut stuck = None;
        assert!(what_to_log(0, 3_600_000, 0, &mut stuck).is_none());
    }
}
