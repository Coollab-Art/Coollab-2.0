use slots::AUDIO_CHANNELS;

/// One frame: a sample per channel of the audio role.
pub(super) type Frame = [f32; AUDIO_CHANNELS.len()];

/// The decoded audio around the played position, laid on the playback's timeline - the preview
/// clock's time, in frames of `media::DECODED_SAMPLE_RATE_IN_HERTZ`, where a looped file plays
/// again and again - rather than in the file's own frames: the read-ahead places each loop where it
/// plays, so the output and the analysis read across a loop's wrap as across any other frame.
/// It holds one contiguous run of frames, `[start, end)`; a frame outside it is silence.
pub(super) struct TimelineRing {
    /// As long as each other, one frame at least: frame `t` sits at `t` modulo the length.
    channels: [Vec<f32>; AUDIO_CHANNELS.len()],
    start: i64,
    end: i64,
}

impl TimelineRing {
    /// An empty ring holding `capacity` frames once filled.
    pub(super) fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            channels: std::array::from_fn(|_| vec![0.0; capacity]),
            start: 0,
            end: 0,
        }
    }

    pub(super) fn capacity(&self) -> usize {
        self.channels[0].len()
    }

    /// The frames it holds: `[start, end)`.
    pub(super) fn held(&self) -> (i64, i64) {
        (self.start, self.end)
    }

    /// Forgets every frame: what a seek far away, or another file, starts from.
    pub(super) fn clear(&mut self) {
        self.start = 0;
        self.end = 0;
    }

    /// Becomes `grown`, an empty ring longer than it, keeping the frames it holds.
    pub(super) fn grow_into(&mut self, mut grown: TimelineRing) {
        if grown.capacity() <= self.capacity() {
            return;
        }
        grown.start = self.start;
        grown.end = self.start;
        for frame in self.start..self.end {
            grown.push(self.frame(frame));
        }
        *self = grown;
    }

    /// Writes `channels`, as long as each other, from the frame `first`: after what it holds, it
    /// extends it, dropping its oldest frames once full; anywhere else, it holds only them.
    pub(super) fn write(&mut self, first: i64, channels: &[Vec<f32>; AUDIO_CHANNELS.len()]) {
        if first != self.end || self.start == self.end {
            self.start = first;
            self.end = first;
        }
        let length = channels.iter().map(Vec::len).min().unwrap_or(0);
        for index in 0..length {
            self.push(std::array::from_fn(|channel| {
                channels
                    .get(channel)
                    .and_then(|samples| samples.get(index))
                    .copied()
                    .unwrap_or(0.0)
            }));
        }
    }

    /// Writes `count` frames of silence from the frame `first`, as [`Self::write`] does.
    pub(super) fn write_silence(&mut self, first: i64, count: usize) {
        if first != self.end || self.start == self.end {
            self.start = first;
            self.end = first;
        }
        for _ in 0..count {
            self.push([0.0; AUDIO_CHANNELS.len()]);
        }
    }

    fn push(&mut self, frame: Frame) {
        let index = self.index_of(self.end);
        for (channel, sample) in self.channels.iter_mut().zip(frame) {
            if let Some(slot) = channel.get_mut(index) {
                *slot = sample;
            }
        }
        self.end += 1;
        self.start = self.start.max(self.end - self.capacity() as i64);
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

    /// The `count` frames from `first`, per channel: silence where it holds none.
    pub(super) fn window(&self, first: i64, count: usize) -> [Vec<f32>; AUDIO_CHANNELS.len()] {
        std::array::from_fn(|channel| {
            (first..first + count as i64)
                .map(|frame| self.frame(frame)[channel])
                .collect()
        })
    }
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
        ring.write(first, &[samples.to_vec(), samples.to_vec()]);
        ring
    }

    /// Frames read back where they were written, silence around them, and the oldest dropped once
    /// it is full.
    #[test]
    fn frames_read_back_at_their_place_on_the_timeline() {
        let mut ring = ring_of(-2, &[1., 2., 3.]);
        assert_eq!(ring.window(-3, 5)[0], [0., 1., 2., 3., 0.]);
        ring.write(1, &[vec![4.; 7], vec![4.; 7]]);
        assert_eq!(ring.held(), (0, 8));
        assert_eq!(ring.frame(-1), [0., 0.], "dropped");
        assert_eq!(ring.frame(0), [3., 3.]);
    }

    /// Written anywhere but after what it holds, it holds only that: a seek's first chunk.
    #[test]
    fn a_write_elsewhere_starts_over() {
        let mut ring = ring_of(0, &[1., 2.]);
        ring.write(100, &[vec![5.], vec![5.]]);
        assert_eq!(ring.held(), (100, 101));
        assert_eq!(ring.frame(1), [0., 0.]);
    }

    /// Growing keeps what it holds, where it was.
    #[test]
    fn a_grown_ring_keeps_its_frames() {
        let mut ring = ring_of(5, &[1., 2., 3.]);
        ring.grow_into(TimelineRing::new(32));
        assert_eq!(ring.capacity(), 32);
        assert_eq!(ring.window(5, 3)[1], [1., 2., 3.]);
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
