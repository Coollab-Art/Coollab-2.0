//! Whether the project is too heavy for this machine: the preview's frame
//! rate stays low because of the preview itself, not because of our UI
//! (`238-Editor Frame Times and Bench.md`). A quiet status, never a prompt.

use std::time::Duration;
use web_time::Instant;

/// Below this the preview is slow, once it stayed there for [`HOLD`].
const SLOW_BELOW_FRAMES_PER_SECOND: f64 = 24.0;
/// Above this it is fast again, once it stayed there for [`HOLD`]: a rate
/// between the two changes nothing, so the status never flickers.
const FAST_ABOVE_FRAMES_PER_SECOND: f64 = 30.0;
const HOLD: Duration = Duration::from_secs(3);
/// After a compile lands, its first frames make pipelines and fill caches:
/// not what the project costs.
const WARM_UP: Duration = Duration::from_secs(3);
/// The share of a frame's interval the preview's own work takes when it is
/// what limits the frame rate.
const PREVIEW_SHARE_WHEN_LIMITING: f64 = 0.5;

/// What one frame says about the preview.
#[derive(Debug, Clone, Copy)]
pub struct PreviewFrame {
    pub now: Instant,
    /// The editor's frame rate over the last second.
    pub frames_per_second: f64,
    /// What the preview's step and render took in the frame - its GPU time
    /// where the device has timestamps.
    pub preview_time: Duration,
    /// Whether the preview changes from frame to frame: a still one renders
    /// only when asked, and its frame rate means nothing.
    pub is_animating: bool,
    /// When the compile it shows landed.
    pub compiled_at: Option<Instant>,
}

/// What a frame changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlowPreviewChange {
    BecameSlow,
    BecameFast,
    Unchanged,
}

#[derive(Debug, Default)]
pub struct SlowPreviewDetector {
    is_slow: bool,
    /// Since when the frames say the opposite of `is_slow`.
    contradicted_since: Option<Instant>,
}

impl SlowPreviewDetector {
    #[cfg(test)]
    pub fn is_slow(&self) -> bool {
        self.is_slow
    }

    /// Takes in a frame.
    pub fn observe(&mut self, frame: PreviewFrame) -> SlowPreviewChange {
        let is_warming_up = frame
            .compiled_at
            .is_none_or(|compiled_at| frame.now.saturating_duration_since(compiled_at) < WARM_UP);
        if !frame.is_animating || is_warming_up {
            // Says nothing either way.
            self.contradicted_since = None;
            return SlowPreviewChange::Unchanged;
        }
        // Its share of the interval between frames.
        let preview_limits = frame.preview_time.as_secs_f64() * frame.frames_per_second
            >= PREVIEW_SHARE_WHEN_LIMITING;
        let says_slow = frame.frames_per_second < SLOW_BELOW_FRAMES_PER_SECOND && preview_limits;
        let says_fast = frame.frames_per_second > FAST_ABOVE_FRAMES_PER_SECOND || !preview_limits;
        let contradicts = if self.is_slow { says_fast } else { says_slow };
        if !contradicts {
            self.contradicted_since = None;
            return SlowPreviewChange::Unchanged;
        }
        let since = *self.contradicted_since.get_or_insert(frame.now);
        if frame.now.saturating_duration_since(since) < HOLD {
            return SlowPreviewChange::Unchanged;
        }
        self.is_slow = !self.is_slow;
        self.contradicted_since = None;
        if self.is_slow {
            SlowPreviewChange::BecameSlow
        } else {
            SlowPreviewChange::BecameFast
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds a frame every 100 ms at `frames_per_second` for `seconds`, the
    /// preview taking `preview_share` of each frame; returns the last verdict.
    fn feed(
        detector: &mut SlowPreviewDetector,
        now: &mut Instant,
        compiled_at: Instant,
        frames_per_second: f64,
        preview_share: f64,
        seconds: f64,
    ) -> bool {
        let steps = (seconds * 10.0) as u32;
        for _ in 0..steps {
            *now += Duration::from_millis(100);
            detector.observe(PreviewFrame {
                now: *now,
                frames_per_second,
                preview_time: Duration::from_secs_f64(preview_share / frames_per_second),
                is_animating: true,
                compiled_at: Some(compiled_at),
            });
        }
        detector.is_slow()
    }

    #[test]
    fn slow_only_after_it_stayed_slow_and_fast_only_after_it_stayed_fast() {
        let mut detector = SlowPreviewDetector::default();
        let compiled_at = Instant::now();
        let mut now = compiled_at + WARM_UP;
        assert!(!feed(&mut detector, &mut now, compiled_at, 12.0, 0.9, 2.5));
        assert!(feed(&mut detector, &mut now, compiled_at, 12.0, 0.9, 1.0));
        // Between the two thresholds: stays slow.
        assert!(feed(&mut detector, &mut now, compiled_at, 27.0, 0.9, 10.0));
        assert!(feed(&mut detector, &mut now, compiled_at, 40.0, 0.9, 2.5));
        assert!(!feed(&mut detector, &mut now, compiled_at, 40.0, 0.9, 1.0));
    }

    #[test]
    fn a_low_rate_the_preview_does_not_cause_is_not_slow() {
        let mut detector = SlowPreviewDetector::default();
        let compiled_at = Instant::now();
        let mut now = compiled_at + WARM_UP;
        assert!(!feed(&mut detector, &mut now, compiled_at, 12.0, 0.1, 10.0));
    }

    #[test]
    fn the_frames_after_a_compile_are_not_counted() {
        let mut detector = SlowPreviewDetector::default();
        let compiled_at = Instant::now();
        let mut now = compiled_at;
        assert!(!feed(&mut detector, &mut now, compiled_at, 12.0, 0.9, 2.9));
        // Only the frames past the warm-up count towards the hold.
        assert!(!feed(&mut detector, &mut now, compiled_at, 12.0, 0.9, 2.9));
        assert!(feed(&mut detector, &mut now, compiled_at, 12.0, 0.9, 0.3));
    }

    #[test]
    fn a_still_preview_is_never_slow() {
        let mut detector = SlowPreviewDetector::default();
        let compiled_at = Instant::now();
        let mut now = compiled_at + WARM_UP;
        for _ in 0..100 {
            now += Duration::from_millis(100);
            detector.observe(PreviewFrame {
                now,
                frames_per_second: 2.0,
                preview_time: Duration::from_millis(400),
                is_animating: false,
                compiled_at: Some(compiled_at),
            });
            assert!(!detector.is_slow());
        }
    }
}
