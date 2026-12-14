use std::sync::{Arc, Mutex};
use std::time::Duration;
use utils::lock;

/// The last samples of an input, per channel, which its stream writes on its real-time thread and
/// the frame reads: cheap to clone, every clone the same ring.
#[derive(Clone)]
pub(crate) struct Ring {
    buffer: Arc<Mutex<RingBuffer>>,
    sample_rate_in_hertz: u32,
}

#[derive(Debug)]
struct RingBuffer {
    /// Per-channel ring of raw samples (typically in [-1, 1] range).
    channels: Vec<Vec<f32>>,
    write_position: usize,
    /// How many samples of each channel are valid, at most `capacity`.
    written: usize,
    capacity: usize,
}

impl Ring {
    /// A ring of `channel_count` channels at `sample_rate_in_hertz`, holding `history` at first.
    pub(crate) fn new(channel_count: usize, sample_rate_in_hertz: u32, history: Duration) -> Self {
        Self {
            buffer: Arc::new(Mutex::new(RingBuffer::new(
                channel_count,
                sample_count(history, sample_rate_in_hertz),
            ))),
            sample_rate_in_hertz,
        }
    }

    pub(crate) fn sample_rate_in_hertz(&self) -> u32 {
        self.sample_rate_in_hertz
    }

    /// The audio callback's work, on the device's real-time thread: it must never allocate
    /// (`the_audio_callback_allocates_nothing`), and holds the lock only to copy the samples in.
    pub(crate) fn write_interleaved(&self, samples: &[f32]) {
        lock(&self.buffer).write_interleaved(samples);
    }

    /// Grows to hold `history` at least, keeping the samples it holds.
    pub(crate) fn grow_to(&self, history: Duration) {
        lock(&self.buffer).grow_if_necessary(sample_count(history, self.sample_rate_in_hertz));
    }

    /// The last `history` of each channel, oldest first, zeros before what it holds: a copy, so
    /// the audio thread waits on the lock only that long. Grows to hold `history` from then on.
    pub(crate) fn latest(&self, history: Duration) -> Vec<Vec<f32>> {
        let count = sample_count(history, self.sample_rate_in_hertz);
        let mut buffer = lock(&self.buffer);
        let latest = buffer.latest_samples(count);
        buffer.grow_if_necessary(count);
        latest
    }
}

impl RingBuffer {
    fn new(channel_count: usize, capacity: usize) -> Self {
        // The ring's positions wrap modulo its capacity, so never zero.
        let capacity = capacity.max(1);
        Self {
            channels: (0..channel_count).map(|_| vec![0.0; capacity]).collect(),
            write_position: 0,
            written: 0,
            capacity,
        }
    }

    fn write_interleaved(&mut self, samples: &[f32]) {
        let channel_count = self.channels.len();
        for (index, &sample) in samples.iter().enumerate() {
            let channel = index % channel_count;
            #[expect(
                clippy::indexing_slicing,
                reason = "`channel` is below the channel count, and `write_position` below `capacity`, every channel's length"
            )]
            {
                self.channels[channel][self.write_position] = sample;
            }
            if channel == channel_count - 1 {
                self.write_position = (self.write_position + 1) % self.capacity;
                self.written = (self.written + 1).min(self.capacity);
            }
        }
    }

    /// Grows to `new_capacity`, keeping the samples it holds.
    fn grow_if_necessary(&mut self, new_capacity: usize) {
        if new_capacity <= self.capacity {
            return;
        }
        let start = (self.write_position + self.capacity - self.written) % self.capacity;
        for channel in &mut self.channels {
            *channel = (channel.iter().cycle().skip(start).take(self.written).copied())
                .chain(std::iter::repeat(0.0))
                .take(new_capacity)
                .collect();
        }
        self.write_position = self.written;
        self.capacity = new_capacity;
    }

    /// The latest `count` samples per channel, oldest first, zeros before what it holds.
    fn latest_samples(&self, count: usize) -> Vec<Vec<f32>> {
        let to_read = count.min(self.written);
        let start = (self.write_position + self.capacity - to_read) % self.capacity;
        self.channels
            .iter()
            .map(|channel| {
                std::iter::repeat_n(0.0, count - to_read)
                    .chain(channel.iter().cycle().skip(start).take(to_read).copied())
                    .collect()
            })
            .collect()
    }
}

/// How many samples a channel takes to cover `duration`.
fn sample_count(duration: Duration, sample_rate_in_hertz: u32) -> usize {
    (duration.as_secs_f64() * f64::from(sample_rate_in_hertz)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring that wrapped reads back oldest first, zero-padded in front
    /// when more is asked than it holds, and keeps that order when it grows.
    #[test]
    fn a_wrapped_ring_reads_back_in_order() {
        let mut buffer = RingBuffer::new(1, 4);
        buffer.write_interleaved(&[1., 2., 3., 4., 5., 6.]);
        assert_eq!(buffer.latest_samples(3), [vec![4., 5., 6.]]);
        assert_eq!(buffer.latest_samples(6), [vec![0., 0., 3., 4., 5., 6.]]);
        buffer.grow_if_necessary(8);
        assert_eq!(buffer.latest_samples(4), [vec![3., 4., 5., 6.]]);
    }

    /// A real-time thread must never allocate: the allocator can take a lock
    /// or ask the OS for memory, and the device drops the samples meanwhile.
    #[test]
    fn the_audio_callback_allocates_nothing() {
        use benchmark::allocations_on_this_thread;
        let ring = Ring::new(2, 64, Duration::from_secs(1));
        let samples = vec![0.5_f32; 2 * 100];
        let before = allocations_on_this_thread();
        drop(std::hint::black_box(Box::new(1)));
        assert!(
            allocations_on_this_thread() > before,
            "the counting allocator is installed, so a pass is not for nothing"
        );
        // A first call may set up what lasts, once: on macOS, it allocated once.
        ring.write_interleaved(&samples);
        let before = allocations_on_this_thread();
        for _ in 0..10 {
            ring.write_interleaved(&samples);
        }
        assert_eq!(allocations_on_this_thread(), before);
    }
}
