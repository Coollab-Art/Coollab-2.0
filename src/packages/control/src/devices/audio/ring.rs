use slots::audio_sample_count;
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
    /// Per-channel ring of raw samples (typically in [-1, 1] range), at least one.
    channels: Vec<Vec<f32>>,
    write_position: usize,
    /// How many samples of each channel are valid, at most `capacity`.
    written: usize,
    capacity: usize,
}

impl Ring {
    /// A ring of `channel_count` channels (one at least) at `sample_rate_in_hertz`, holding
    /// `history` at first.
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

    /// Grows to hold `history` at least, keeping the samples it holds: a no-op when it already
    /// holds that much. Allocates before taking the lock, so the audio thread waits only for the
    /// copy.
    pub(crate) fn grow_to(&self, history: Duration) {
        let capacity = sample_count(history, self.sample_rate_in_hertz);
        let channel_count = {
            let buffer = lock(&self.buffer);
            if capacity <= buffer.capacity {
                return;
            }
            buffer.channels.len()
        };
        let grown = RingBuffer::new(channel_count, capacity);
        lock(&self.buffer).grow_into(grown);
    }

    /// The last `history` of its first `channel_count` channels, oldest first, zeros before what
    /// it holds: a copy, so the audio thread waits on the lock only that long.
    pub(crate) fn latest(&self, history: Duration, channel_count: usize) -> Vec<Vec<f32>> {
        let count = sample_count(history, self.sample_rate_in_hertz);
        lock(&self.buffer).latest_samples(count, channel_count)
    }
}

impl RingBuffer {
    fn new(channel_count: usize, capacity: usize) -> Self {
        // The ring's positions wrap modulo its capacity and its samples are dealt modulo its
        // channel count, so neither is ever zero.
        let capacity = capacity.max(1);
        Self {
            channels: (0..channel_count.max(1))
                .map(|_| vec![0.0; capacity])
                .collect(),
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

    /// Moves what it holds into `grown`, a ring of its channels at least as long, and becomes it.
    fn grow_into(&mut self, mut grown: RingBuffer) {
        if grown.capacity <= self.capacity {
            return;
        }
        for (into, channel) in grown.channels.iter_mut().zip(&self.channels) {
            let (older, newer) = self.last_of(channel, self.written);
            let Some(into) = into.get_mut(..self.written) else {
                continue;
            };
            let (into_older, into_newer) = into.split_at_mut(older.len());
            into_older.copy_from_slice(older);
            into_newer.copy_from_slice(newer);
        }
        grown.write_position = self.written;
        grown.written = self.written;
        *self = grown;
    }

    /// The latest `count` samples of its first `channel_count` channels, oldest first, zeros
    /// before what it holds.
    fn latest_samples(&self, count: usize, channel_count: usize) -> Vec<Vec<f32>> {
        let to_read = count.min(self.written);
        (self.channels.iter().take(channel_count))
            .map(|channel| {
                let mut latest = Vec::with_capacity(count);
                latest.resize(count - to_read, 0.0);
                let (older, newer) = self.last_of(channel, to_read);
                latest.extend_from_slice(older);
                latest.extend_from_slice(newer);
                latest
            })
            .collect()
    }

    /// The last `count` samples of `channel` (at most what it holds), as the two slices the ring
    /// splits them into: the older, then the newer.
    fn last_of<'a>(&self, channel: &'a [f32], count: usize) -> (&'a [f32], &'a [f32]) {
        let start = (self.write_position + self.capacity - count) % self.capacity;
        if start + count <= self.capacity {
            (channel.get(start..start + count).unwrap_or_default(), &[])
        } else {
            let wrapped = start + count - self.capacity;
            (
                channel.get(start..).unwrap_or_default(),
                channel.get(..wrapped).unwrap_or_default(),
            )
        }
    }
}

fn sample_count(duration: Duration, sample_rate_in_hertz: u32) -> usize {
    audio_sample_count(duration, f64::from(sample_rate_in_hertz))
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
        assert_eq!(buffer.latest_samples(3, 1), [vec![4., 5., 6.]]);
        assert_eq!(buffer.latest_samples(6, 1), [vec![0., 0., 3., 4., 5., 6.]]);
        buffer.grow_into(RingBuffer::new(1, 8));
        assert_eq!(buffer.latest_samples(4, 1), [vec![3., 4., 5., 6.]]);
        buffer.write_interleaved(&[7.]);
        assert_eq!(buffer.latest_samples(6, 1), [vec![0., 3., 4., 5., 6., 7.]]);
    }

    /// Only the channels asked for are copied.
    #[test]
    fn the_latest_samples_of_the_first_channels() {
        let mut buffer = RingBuffer::new(3, 2);
        buffer.write_interleaved(&[1., 2., 3., 4., 5., 6.]);
        assert_eq!(buffer.latest_samples(2, 2), [vec![1., 4.], vec![2., 5.]]);
    }

    /// A device reporting no channel writes into one, never dividing by zero.
    #[test]
    fn a_ring_of_no_channel_has_one() {
        let mut buffer = RingBuffer::new(0, 2);
        buffer.write_interleaved(&[1., 2.]);
        assert_eq!(buffer.latest_samples(2, 2), [vec![1., 2.]]);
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
