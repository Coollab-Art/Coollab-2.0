use slots::AUDIO_CHANNELS;

/// One frame: a sample per channel of the audio role.
pub(super) type Frame = [f32; AUDIO_CHANNELS.len()];

/// The decoded audio around the played position, laid on the playback's timeline - the preview
/// clock's time, in frames of `media::DECODED_SAMPLE_RATE_IN_HERTZ`, where a looped file plays
/// again and again - rather than in the file's own frames: the read-ahead places each loop where it
/// plays, so the output and the analysis read across a loop's wrap as across any other frame.
/// It holds one contiguous run of frames, `[start, end)`; a frame outside it is silence.
///
/// The output's real-time callback takes its lock: under it, only frames copied, as contiguous
/// slices - never an allocation nor a free, which can wait on the allocator's own lock.
pub(super) struct TimelineRing {
    /// As long as each other, one frame at least: frame `t` sits at `t` modulo the length.
    channels: [Vec<f32>; AUDIO_CHANNELS.len()],
    start: i64,
    end: i64,
    /// Who may write into it: bumped when another file starts, so the read-ahead of the one before,
    /// still decoding until its task stops, writes nothing more.
    writer: u64,
}

impl TimelineRing {
    /// An empty ring holding `capacity` frames once filled.
    pub(super) fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            channels: std::array::from_fn(|_| vec![0.0; capacity]),
            start: 0,
            end: 0,
            writer: 0,
        }
    }

    pub(super) fn capacity(&self) -> usize {
        self.channels[0].len()
    }

    /// The frames it holds: `[start, end)`.
    pub(super) fn held(&self) -> (i64, i64) {
        (self.start, self.end)
    }

    /// Who may write into it now.
    #[cfg(test)]
    pub(super) fn writer(&self) -> u64 {
        self.writer
    }

    /// Forgets every frame, and refuses the writes of whoever wrote before: another file starts.
    /// Returns who writes the new one.
    pub(super) fn start_over(&mut self) -> u64 {
        self.forget();
        self.writer += 1;
        self.writer
    }

    /// Forgets every frame: what the timeline laid anew starts from.
    pub(super) fn forget(&mut self) {
        self.start = 0;
        self.end = 0;
    }

    /// Copies what it holds into `grown`, an empty ring longer than it, as much as `grown` holds,
    /// its writer with it: what a ring that grows becomes, built outside the lock.
    pub(super) fn copy_into(&self, grown: &mut TimelineRing) {
        let kept = (self.end - self.start).min(grown.capacity() as i64);
        grown.writer = self.writer;
        grown.start_at(self.end - kept);
        grown.append(kept as usize, |channel, offset, destination| {
            self.read(channel, self.end - kept + offset as i64, destination);
        });
    }

    /// Writes `channels`, as long as each other, from the frame `first`, when `writer` may: after
    /// what it holds, it extends it, dropping its oldest frames once full; anywhere else, it holds
    /// only them.
    pub(super) fn write(
        &mut self,
        writer: u64,
        first: i64,
        channels: &[Vec<f32>; AUDIO_CHANNELS.len()],
    ) {
        if writer != self.writer {
            return;
        }
        self.start_at(first);
        let length = channels.iter().map(Vec::len).min().unwrap_or(0);
        self.append(length, |channel, offset, destination| {
            if let Some(source) = (channels.get(channel))
                .and_then(|samples| samples.get(offset..offset + destination.len()))
            {
                destination.copy_from_slice(source);
            }
        });
    }

    /// Writes `count` frames of silence from the frame `first`, as [`Self::write`] does.
    pub(super) fn write_silence(&mut self, writer: u64, first: i64, count: usize) {
        if writer != self.writer {
            return;
        }
        self.start_at(first);
        self.append(count, |_, _, destination| destination.fill(0.0));
    }

    /// Makes `first` the frame the next append lands on: after what it holds, it extends it;
    /// anywhere else, it forgets what it holds.
    fn start_at(&mut self, first: i64) {
        if first != self.end || self.start == self.end {
            self.start = first;
            self.end = first;
        }
    }

    /// Appends `count` frames, `fill(channel, offset, destination)` writing those from the
    /// `offset`-th on into `destination`, a contiguous run of the channel: only the last ones it
    /// holds are written when they are more.
    fn append(&mut self, count: usize, mut fill: impl FnMut(usize, usize, &mut [f32])) {
        let capacity = self.capacity();
        let skipped = count.saturating_sub(capacity);
        for (index, offset, length) in runs(capacity, self.end + skipped as i64, count - skipped) {
            for (channel, samples) in self.channels.iter_mut().enumerate() {
                if let Some(destination) = samples.get_mut(index..index + length) {
                    fill(channel, skipped + offset, destination);
                }
            }
        }
        self.end += count as i64;
        self.start = self.start.max(self.end - capacity as i64);
    }

    /// Copies `channel`'s frames from `first` into `destination`, as many as it is long: silence
    /// where it holds none.
    fn read(&self, channel: usize, first: i64, destination: &mut [f32]) {
        destination.fill(0.0);
        let Some(samples) = self.channels.get(channel) else {
            return;
        };
        let from = first.max(self.start);
        let to = (first + destination.len() as i64).min(self.end);
        if from >= to {
            return;
        }
        let skipped = (from - first) as usize;
        for (index, offset, length) in runs(self.capacity(), from, (to - from) as usize) {
            let start = skipped + offset;
            if let (Some(destination), Some(source)) = (
                destination.get_mut(start..start + length),
                samples.get(index..index + length),
            ) {
                destination.copy_from_slice(source);
            }
        }
    }

    fn index_of(&self, frame: i64) -> usize {
        frame.rem_euclid(self.capacity() as i64) as usize
    }

    /// The frame `frame`: silence where it holds none.
    pub(super) fn frame(&self, frame: i64) -> Frame {
        if frame < self.start || frame >= self.end {
            return [0.0; AUDIO_CHANNELS.len()];
        }
        let index = self.index_of(frame);
        std::array::from_fn(|channel| {
            self.channels
                .get(channel)
                .and_then(|samples| samples.get(index))
                .copied()
                .unwrap_or(0.0)
        })
    }

    /// The frame at the fractional `position`, by cubic (Catmull-Rom) interpolation between the
    /// four frames around it: what a varispeed reads between two frames. Allocates nothing.
    pub(super) fn interpolated(&self, position: f64) -> Frame {
        let before = position.floor();
        let fraction = (position - before) as f32;
        let at = before as i64;
        let [p0, p1, p2, p3] = [at - 1, at, at + 1, at + 2].map(|frame| self.frame(frame));
        std::array::from_fn(|channel| {
            catmull_rom(p0[channel], p1[channel], p2[channel], p3[channel], fraction)
        })
    }

    /// Fills `window`, per channel, with the frames from `first`, as many as each is long:
    /// silence where it holds none. Allocates nothing.
    pub(super) fn read_window(&self, first: i64, window: &mut [Vec<f32>; AUDIO_CHANNELS.len()]) {
        for (channel, samples) in window.iter_mut().enumerate() {
            self.read(channel, first, samples);
        }
    }
}

/// The contiguous runs of a ring of `capacity` frames that `count` frames from the frame `first`
/// sit in, in order - two at most, while `count` is at most `capacity`: each as its index in the
/// ring, its offset among the `count` frames and its length.
fn runs(capacity: usize, first: i64, count: usize) -> impl Iterator<Item = (usize, usize, usize)> {
    let mut offset = 0;
    std::iter::from_fn(move || {
        if offset >= count {
            return None;
        }
        let index = (first + offset as i64).rem_euclid(capacity as i64) as usize;
        let length = (capacity - index).min(count - offset);
        let run = (index, offset, length);
        offset += length;
        Some(run)
    })
}

/// The Catmull-Rom spline through `p1` and `p2` at `t` (0 at `p1`, 1 at `p2`).
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * (2.0 * p1
        + (p2 - p0) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_of(first: i64, samples: &[f32]) -> TimelineRing {
        let mut ring = TimelineRing::new(8);
        ring.write(0, first, &[samples.to_vec(), samples.to_vec()]);
        ring
    }

    fn window(ring: &TimelineRing, first: i64, count: usize) -> [Vec<f32>; 2] {
        let mut window = [vec![0.0; count], vec![0.0; count]];
        ring.read_window(first, &mut window);
        window
    }

    /// Frames read back where they were written, silence around them, and the oldest dropped once
    /// it is full, across the ring's wrap.
    #[test]
    fn frames_read_back_at_their_place_on_the_timeline() {
        let mut ring = ring_of(-2, &[1., 2., 3.]);
        assert_eq!(window(&ring, -3, 5)[0], [0., 1., 2., 3., 0.]);
        ring.write(0, 1, &[vec![4.; 7], vec![4.; 7]]);
        assert_eq!(ring.held(), (0, 8));
        assert_eq!(ring.frame(-1), [0., 0.], "dropped");
        assert_eq!(ring.frame(0), [3., 3.]);
        assert_eq!(window(&ring, -1, 4)[1], [0., 3., 4., 4.]);
    }

    /// Written past its capacity at once, it keeps the last frames.
    #[test]
    fn a_write_longer_than_the_ring_keeps_its_end() {
        let samples: Vec<f32> = (0..20).map(|index| index as f32).collect();
        let ring = ring_of(0, &samples);
        assert_eq!(ring.held(), (12, 20));
        assert_eq!(window(&ring, 12, 8)[0], samples[12..]);
    }

    /// Written anywhere but after what it holds, it holds only that: a seek's first chunk.
    #[test]
    fn a_write_elsewhere_starts_over() {
        let mut ring = ring_of(0, &[1., 2.]);
        ring.write(0, 100, &[vec![5.], vec![5.]]);
        assert_eq!(ring.held(), (100, 101));
        assert_eq!(ring.frame(1), [0., 0.]);
    }

    /// Once another file started, the writer of the one before writes nothing.
    #[test]
    fn a_former_writer_writes_nothing() {
        let mut ring = ring_of(0, &[1., 2.]);
        let writer = ring.start_over();
        ring.write(writer - 1, 0, &[vec![5.], vec![5.]]);
        ring.write_silence(writer - 1, 0, 4);
        assert_eq!(ring.held(), (0, 0));
        ring.write(writer, 0, &[vec![5.], vec![5.]]);
        assert_eq!(ring.frame(0), [5., 5.]);
    }

    /// Growing keeps what it holds, where it was, across the old ring's wrap.
    #[test]
    fn a_grown_ring_keeps_its_frames() {
        let mut ring = ring_of(5, &[1., 2., 3., 4., 5., 6.]);
        let mut grown = TimelineRing::new(32);
        ring.copy_into(&mut grown);
        ring = grown;
        assert_eq!(ring.capacity(), 32);
        assert_eq!(window(&ring, 5, 6)[1], [1., 2., 3., 4., 5., 6.]);
    }

    /// On a frame, the frame itself; between two, a value between them, and a straight line read
    /// as one.
    #[test]
    fn the_interpolation_passes_through_the_frames() {
        let ring = ring_of(0, &[0., 1., 2., 3., 4.]);
        assert_eq!(ring.interpolated(2.0), [2., 2.]);
        let between = ring.interpolated(2.25)[0];
        assert!((between - 2.25).abs() < 1e-6, "{between}");
    }
}
