use super::shared::{FRAMES_PER_SECOND, PlaybackShared};
use std::sync::Arc;
use std::time::Duration;
use utils::lock;
use web_time::Instant;

/// The output stream's work, on the device's real-time thread: it must never allocate
/// (`the_output_callback_allocates_nothing`), and holds the ring's lock only to read the frames
/// it plays.
pub(super) struct Renderer {
    shared: Arc<PlaybackShared>,
    device_rate_in_hertz: u32,
    /// The device's, one at least.
    channel_count: usize,
}

impl Renderer {
    pub(super) fn new(
        shared: Arc<PlaybackShared>,
        device_rate_in_hertz: u32,
        channel_count: usize,
    ) -> Self {
        Self {
            shared,
            device_rate_in_hertz: device_rate_in_hertz.max(1),
            channel_count: channel_count.max(1),
        }
    }

    /// Fills `output`, interleaved, with what plays from the position on, then moves it on by
    /// what it played: the timeline read at the preview's speed, resampled to the device's rate
    /// (varispeed: the pitch follows the speed, as on a turntable). Paused, silence, the position
    /// held. `at` is when the callback ran, `None` for a stand-in; `latency` how long the device
    /// takes to play what it is given. `convert` turns a sample into the device's format.
    pub(super) fn render<T: Copy>(
        &mut self,
        output: &mut [T],
        at: Option<Instant>,
        latency: Duration,
        convert: impl Fn(f32) -> T,
    ) {
        let frame_count = output.len() / self.channel_count;
        if !self.shared.is_playing() {
            output.fill(convert(0.0));
            self.shared.record_callback(at, 0.0, latency);
            return;
        }
        let step = self.step();
        let from = self.shared.position();
        {
            let ring = lock(&self.shared.ring);
            for (index, device_frame) in output.chunks_exact_mut(self.channel_count).enumerate() {
                let [left, right] = ring.interpolated(from + index as f64 * step);
                match device_frame {
                    [mono] => *mono = convert(0.5 * (left + right)),
                    [first, second, rest @ ..] => {
                        *first = convert(left);
                        *second = convert(right);
                        rest.fill(convert(0.0));
                    }
                    [] => {}
                }
            }
        }
        let advance = frame_count as f64 * step;
        self.shared.advance(from, from + advance);
        self.shared.record_callback(at, advance, latency);
    }

    /// How far a device frame moves the position: the speed, times the timeline's rate over the
    /// device's.
    fn step(&self) -> f64 {
        self.shared.speed() * FRAMES_PER_SECOND / f64::from(self.device_rate_in_hertz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing_shared(samples: &[f32]) -> Arc<PlaybackShared> {
        let shared = Arc::new(PlaybackShared::new());
        {
            let mut ring = lock(&shared.ring);
            ring.grow_into(super::super::timeline_ring::TimelineRing::new(1024));
            ring.write(0, &[samples.to_vec(), samples.to_vec()]);
        }
        shared.set_playing(true);
        shared
    }

    /// At the timeline's rate and speed 1, each device frame is a frame; at 2x, every other.
    #[test]
    fn the_speed_resamples_the_timeline() {
        let samples: Vec<f32> = (0..64).map(|index| index as f32).collect();
        let shared = playing_shared(&samples);
        let mut renderer = Renderer::new(shared.clone(), 48_000, 2);
        let mut output = [0.0_f32; 8];
        renderer.render(&mut output, None, Duration::ZERO, |sample| sample);
        assert_eq!(output, [0., 0., 1., 1., 2., 2., 3., 3.]);
        assert_eq!(shared.position(), 4.0);

        shared.set_speed(2.0);
        renderer.render(&mut output, None, Duration::ZERO, |sample| sample);
        assert_eq!(output, [4., 4., 6., 6., 8., 8., 10., 10.]);
        assert_eq!(shared.position(), 12.0);
    }

    /// A device slower than the timeline reads it in fractional steps.
    #[test]
    fn a_slower_device_reads_between_frames() {
        let shared = playing_shared(&[0.0; 64]);
        let mut renderer = Renderer::new(shared.clone(), 24_000, 1);
        let mut output = [0.0_f32; 10];
        renderer.render(&mut output, None, Duration::ZERO, |sample| sample);
        assert_eq!(shared.position(), 20.0);
    }

    /// Paused, silence, and the position held.
    #[test]
    fn a_paused_playback_plays_silence() {
        let shared = playing_shared(&[1.0; 64]);
        shared.set_playing(false);
        let mut renderer = Renderer::new(shared.clone(), 48_000, 2);
        let mut output = [1.0_f32; 8];
        renderer.render(&mut output, None, Duration::ZERO, |sample| sample);
        assert_eq!(output, [0.0; 8]);
        assert_eq!(shared.position(), 0.0);
    }

    /// A seek while the callback plays wins over the callback's move.
    #[test]
    fn a_seek_during_a_callback_wins() {
        let shared = playing_shared(&[0.0; 64]);
        shared.advance(0.0, 4.0);
        shared.seek(1_000_000_000);
        shared.advance(4.0, 8.0);
        assert_eq!(shared.position(), FRAMES_PER_SECOND);
    }

    /// A real-time thread must never allocate: the allocator can take a lock or ask the OS for
    /// memory, and the device drops the samples meanwhile.
    #[test]
    fn the_output_callback_allocates_nothing() {
        use benchmark::allocations_on_this_thread;
        let shared = playing_shared(&[0.5; 1024]);
        shared.set_speed(1.37);
        let mut renderer = Renderer::new(shared, 44_100, 2);
        let mut output = vec![0.0_f32; 2 * 256];
        let before = allocations_on_this_thread();
        drop(std::hint::black_box(Box::new(1)));
        assert!(
            allocations_on_this_thread() > before,
            "the counting allocator is installed, so a pass is not for nothing"
        );
        // A first call may set up what lasts, once.
        renderer.render(
            &mut output,
            Some(Instant::now()),
            Duration::ZERO,
            |sample| sample,
        );
        let before = allocations_on_this_thread();
        for _ in 0..10 {
            renderer.render(
                &mut output,
                Some(Instant::now()),
                Duration::ZERO,
                |sample| sample,
            );
        }
        assert_eq!(allocations_on_this_thread(), before);
    }
}
