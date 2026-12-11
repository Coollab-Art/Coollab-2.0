//! Which decoded frame a time shows, and what the decoder does to get it:
//! pure, in the stream's time base, so no test needs a video.

use std::collections::VecDeque;

/// How many frames past the one shown a video decodes ahead: about 130 ms at
/// 30 fps, which covers a hiccup of the scheduler. A fixed count, so a 4K
/// video buffers four times the bytes a 1080p one does.
pub(super) const READ_AHEAD_FRAMES: usize = 4;

/// The frames kept: the one shown and those decoded ahead of it.
const CAPACITY: usize = READ_AHEAD_FRAMES + 1;

#[derive(Debug)]
pub(super) struct BufferedFrame<Frame> {
    pub pts: i64,
    /// How long it shows, when its file says.
    pub duration: Option<i64>,
    pub frame: Frame,
}

/// The last frames a decoder gave, in the order it gave them, which is their
/// order in time.
#[derive(Debug)]
pub(super) struct FrameBuffer<Frame> {
    frames: VecDeque<BufferedFrame<Frame>>,
    /// Where the decoder was opened or last sought to.
    start: i64,
    /// How far the decoder is: the last frame it gave, or `start` if later.
    position: i64,
    /// No frame lies between `start` and the first one buffered: true until
    /// one is evicted.
    first_is_earliest: bool,
    /// The decoder gave its last frame.
    at_end: bool,
    /// The last frame shown, from which frames are decoded ahead.
    shown: Option<i64>,
}

/// What the decoder does next to show a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DecodePlan {
    /// The buffered frame at this index shows it.
    Use(usize),
    /// Its frame is a little ahead: decode the next one.
    DecodeForward,
    /// Its frame is behind what was decoded, or far ahead of it: seek to the
    /// keyframe before it.
    Seek,
}

impl<Frame> FrameBuffer<Frame> {
    /// A buffer of a decoder at `position`, which gives no frame before it.
    pub fn new(position: i64) -> Self {
        Self {
            frames: VecDeque::new(),
            start: position,
            position,
            first_is_earliest: true,
            at_end: false,
            shown: None,
        }
    }

    /// Forgets every frame: the decoder was sought to `position`.
    pub fn restart_at(&mut self, position: i64) {
        *self = Self::new(position);
    }

    /// What to do to show `target`, no earlier than the stream's start. Seeks
    /// rather than decode more than `seek_beyond` ahead.
    pub fn plan(&self, target: i64, seek_beyond: i64) -> DecodePlan {
        if let Some(index) = self.covering(target) {
            DecodePlan::Use(index)
        } else if self.at_end || target < self.position || target - self.position > seek_beyond {
            DecodePlan::Seek
        } else {
            DecodePlan::DecodeForward
        }
    }

    /// The buffered frame showing at `target`, if it is known to be.
    fn covering(&self, target: i64) -> Option<usize> {
        let at_or_before = self.frames.partition_point(|frame| frame.pts <= target);
        let Some(index) = at_or_before.checked_sub(1) else {
            // Only later frames: the first shows if none lies before it.
            return (self.first_is_earliest && !self.frames.is_empty() && target >= self.start)
                .then_some(0);
        };
        let frame = &self.frames[index];
        let later_one_buffered = at_or_before < self.frames.len();
        let lasts_past_target = frame
            .duration
            .is_some_and(|duration| target < frame.pts + duration);
        (later_one_buffered || lasts_past_target || self.at_end).then_some(index)
    }

    /// Adds the frame the decoder gave next, evicting the oldest when full.
    pub fn push(&mut self, frame: BufferedFrame<Frame>) {
        if self.frames.len() == CAPACITY {
            self.frames.pop_front();
            self.first_is_earliest = false;
        }
        self.position = self.position.max(frame.pts);
        self.frames.push_back(frame);
    }

    /// The decoder gave its last frame.
    pub fn mark_end(&mut self) {
        self.at_end = true;
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// The frame at `index`, shown: the frames before it are dropped, and
    /// frames are decoded ahead of it.
    pub fn show(&mut self, index: usize) -> Option<&mut BufferedFrame<Frame>> {
        if index > 0 {
            self.frames.drain(..index.min(self.frames.len()));
            self.first_is_earliest = false;
        }
        self.shown = self.frames.front().map(|frame| frame.pts);
        self.frames.front_mut()
    }

    /// Whether decoding one more frame ahead of the one shown is worth it.
    pub fn wants_read_ahead(&self) -> bool {
        self.shown.is_some() && !self.at_end && self.frames.len() < CAPACITY
    }

    /// The buffered frames, oldest first.
    pub fn frames_mut(&mut self) -> impl Iterator<Item = &mut BufferedFrame<Frame>> {
        self.frames.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame every 100, shown as long.
    const FRAME: i64 = 100;
    const ONE_SECOND: i64 = 10 * FRAME;

    fn frame(pts: i64) -> BufferedFrame<()> {
        BufferedFrame {
            pts,
            duration: Some(FRAME),
            frame: (),
        }
    }

    fn decoded(first: i64, count: i64) -> FrameBuffer<()> {
        let mut buffer = FrameBuffer::new(first);
        for index in 0..count {
            buffer.push(frame(first + index * FRAME));
        }
        buffer
    }

    #[test]
    fn a_buffered_frame_shows_until_the_next() {
        let buffer = decoded(0, 3);
        assert_eq!(buffer.plan(150, ONE_SECOND), DecodePlan::Use(1));
        assert_eq!(buffer.plan(299, ONE_SECOND), DecodePlan::Use(2));
    }

    #[test]
    fn a_frame_a_little_ahead_is_decoded_to() {
        let buffer = decoded(0, 3);
        assert_eq!(buffer.plan(450, ONE_SECOND), DecodePlan::DecodeForward);
    }

    #[test]
    fn a_frame_far_ahead_is_sought() {
        let buffer = decoded(0, 3);
        assert_eq!(buffer.plan(200 + 3 * ONE_SECOND, ONE_SECOND), DecodePlan::Seek);
    }

    #[test]
    fn a_frame_behind_what_is_buffered_is_sought() {
        let mut buffer = decoded(5 * ONE_SECOND, 3);
        buffer.show(1);
        assert_eq!(buffer.plan(5 * ONE_SECOND, ONE_SECOND), DecodePlan::Seek);
        assert_eq!(buffer.plan(0, ONE_SECOND), DecodePlan::Seek);
    }

    /// The freeze: a decoder opened afresh - after every recompile - far into
    /// the video decoded every frame from the start.
    #[test]
    fn a_fresh_decoder_seeks_to_a_time_far_into_the_video() {
        let buffer = FrameBuffer::<()>::new(0);
        assert_eq!(buffer.plan(300 * ONE_SECOND, ONE_SECOND), DecodePlan::Seek);
        assert_eq!(buffer.plan(0, ONE_SECOND), DecodePlan::DecodeForward);
    }

    /// Once sought, it decodes forward from the keyframe however far behind
    /// the target that is, rather than seek again to the same keyframe.
    #[test]
    fn a_decoder_sought_decodes_forward_from_a_distant_keyframe() {
        let target = 300 * ONE_SECOND;
        let mut buffer = FrameBuffer::new(0);
        buffer.restart_at(target);
        buffer.push(frame(target - 8 * ONE_SECOND));
        assert_eq!(buffer.plan(target, ONE_SECOND), DecodePlan::DecodeForward);
    }

    #[test]
    fn the_first_frame_shows_before_it() {
        let buffer = decoded(30, 2);
        assert_eq!(buffer.plan(30, ONE_SECOND), DecodePlan::Use(0));
        let mut sought = FrameBuffer::new(0);
        sought.restart_at(10);
        sought.push(frame(30));
        assert_eq!(sought.plan(10, ONE_SECOND), DecodePlan::Use(0));
    }

    #[test]
    fn a_frame_of_unknown_duration_shows_once_the_next_is_decoded() {
        let mut buffer = FrameBuffer::new(0);
        buffer.push(BufferedFrame {
            pts: 0,
            duration: None,
            frame: (),
        });
        assert_eq!(buffer.plan(50, ONE_SECOND), DecodePlan::DecodeForward);
        buffer.push(frame(FRAME));
        assert_eq!(buffer.plan(50, ONE_SECOND), DecodePlan::Use(0));
    }

    #[test]
    fn the_last_frame_shows_past_the_end() {
        let mut buffer = decoded(0, 2);
        buffer.mark_end();
        assert_eq!(buffer.plan(5 * ONE_SECOND, ONE_SECOND), DecodePlan::Use(1));
    }

    #[test]
    fn a_full_buffer_evicts_its_oldest_frame() {
        let buffer = decoded(0, CAPACITY as i64 + 1);
        assert_eq!(buffer.plan(0, ONE_SECOND), DecodePlan::Seek);
        assert_eq!(buffer.plan(FRAME, ONE_SECOND), DecodePlan::Use(0));
    }

    #[test]
    fn frames_are_read_ahead_of_the_one_shown_up_to_a_count() {
        let mut buffer = decoded(0, 3);
        assert!(!buffer.wants_read_ahead(), "nothing shown yet");
        buffer.show(1);
        assert!(buffer.wants_read_ahead());
        for index in 3..=READ_AHEAD_FRAMES as i64 + 1 {
            buffer.push(frame(index * FRAME));
        }
        assert!(!buffer.wants_read_ahead());
        assert_eq!(buffer.frames.len(), READ_AHEAD_FRAMES + 1);
    }
}
