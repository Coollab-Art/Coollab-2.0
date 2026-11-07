use crate::prelude::*;
use std::collections::HashMap;

/// One captured frame in a ring: the image and the frame index it was made in.
#[derive(Debug, Clone)]
pub struct FrameHistoryEntry {
    pub frame_index: i64,
    pub image: ImageData,
}

/// A sparse, bounded ring of recent frames for one `FrameHistoryId`. Entries are
/// kept in ascending `frame_index` order. It's sparse - one entry per content
/// change - because the caller (`OpFrameHistoryWrite`) only runs when its key
/// changes, so it only writes when the captured image actually changed; a frame with
/// unchanged content leaves no entry (it equals the previous one). Owns
/// `max_frames_ago` (the furthest back a reader may look).
#[derive(Debug)]
pub struct FrameHistory {
    entries: Vec<FrameHistoryEntry>,
    max_frames_ago: usize,
}

impl FrameHistory {
    fn new(max_frames_ago: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_frames_ago,
        }
    }

    /// Append this frame, then evict entries too old to ever answer a
    /// `frames_ago <= max_frames_ago` lookup.
    fn write(&mut self, frame_index: i64, image: ImageData) {
        self.entries.push(FrameHistoryEntry { frame_index, image });
        // Future lookups query `target` in `[frame_index - max_frames_ago, frame_index - 1]`
        // and resolve to the largest entry `<= target`. So we may drop everything
        // strictly older than the largest entry `<= frame_index - max_frames_ago`.
        let oldest_needed = frame_index - self.max_frames_ago as i64;
        if let Some(cut) = self
            .entries
            .iter()
            .rposition(|entry| entry.frame_index <= oldest_needed)
        {
            self.entries.drain(0..cut);
        }
    }

    /// The newest entry at or before `target` (an *absolute* frame index, not a
    /// `frames_ago` offset). `None` when the window hasn't filled that far back yet (warmup)
    /// or `target` predates everything still kept (e.g. after resetting time to 0).
    pub fn sample(&self, target: i64) -> Option<&FrameHistoryEntry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.frame_index <= target)
    }
}

/// A simulation's frame-history rings, by the call they belong to and their
/// `FrameHistoryId`: the same function called from two places keeps two
/// rings. `FrameHistoryWrite` ops populate them; `FrameHistoryRead` ops query
/// them. See `102-Frame History Feedback.md`.
#[derive(Debug, Default)]
pub struct FrameHistoryStore {
    histories: HashMap<(CallPath, FrameHistoryId), FrameHistory>,
}

impl FrameHistoryStore {
    /// Record `image` for `id` (creating the ring with `max_frames_ago` on first use).
    pub fn write(
        &mut self,
        path: CallPath,
        id: FrameHistoryId,
        max_frames_ago: usize,
        frame_index: i64,
        image: ImageData,
    ) {
        self.histories
            .entry((path, id))
            .or_insert_with(|| FrameHistory::new(max_frames_ago))
            .write(frame_index, image);
    }

    pub fn get(&self, path: CallPath, id: FrameHistoryId) -> Option<&FrameHistory> {
        self.histories.get(&(path, id))
    }

    #[cfg(test)]
    pub fn ring_count(&self) -> usize {
        self.histories.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_data::{ColorSpace, CpuImage, ImageData};

    fn dummy_image() -> ImageData {
        // A 1x1 transparent CPU image is enough; these tests never touch the GPU.
        ImageData::from_cpu(
            Key::of(&0u8),
            CpuImage(std::sync::Arc::new(image::DynamicImage::new_rgba8(1, 1))),
            ColorSpace::Srgb,
        )
    }

    /// A miss before anything is written (warmup), then a hit on the exact frame,
    /// and the "largest frame_index <= target" rule across a gap.
    #[test]
    fn sparse_lookup_picks_largest_not_newer_than_target() {
        let mut store = FrameHistoryStore::default();
        let id = FrameHistoryId(0);
        // Capacity large enough that nothing is evicted during this test.
        assert!(store.get(CallPath::entry(), id).is_none());

        store.write(CallPath::entry(), id, 100, 0, dummy_image());
        // A gap: nothing written at frames 1 and 2 (content unchanged), frame 3 differs.
        store.write(CallPath::entry(), id, 100, 3, dummy_image());

        let history = store.get(CallPath::entry(), id).unwrap();
        assert!(history.sample(-1).is_none()); // before any entry
        assert_eq!(history.sample(0).unwrap().frame_index, 0);
        assert_eq!(history.sample(2).unwrap().frame_index, 0); // largest <= 2 is frame 0
        assert_eq!(history.sample(3).unwrap().frame_index, 3);
        assert_eq!(history.sample(10).unwrap().frame_index, 3);
    }

    /// Within one frame the write stores the current frame's entry, but a
    /// `frames_ago = 1` read targets `frame_index - 1` - so reading *after* the
    /// write still yields last frame, never the just-written current frame. This
    /// is what makes the read/write order within a frame irrelevant (unlike a
    /// ping-pong swap).
    #[test]
    fn reading_one_frame_ago_ignores_this_frames_write() {
        let mut store = FrameHistoryStore::default();
        let id = FrameHistoryId(0);
        // Frame 4 (last frame), then frame 5 (this frame) written first.
        store.write(CallPath::entry(), id, 1, 4, dummy_image());
        store.write(CallPath::entry(), id, 1, 5, dummy_image());
        let history = store.get(CallPath::entry(), id).unwrap();
        // "1 frame ago" from current frame 5 -> target 4 -> last frame, not 5. And
        // crucially the write at frame 5 did NOT evict frame 4 (the entry the read
        // needs) - eviction keeps everything back to `frame_index - max_frames_ago`.
        assert_eq!(history.sample(5 - 1).unwrap().frame_index, 4);

        // And with only this frame written (no last frame yet), a 1-ago read misses
        // entirely - the current write never masquerades as "1 frame ago".
        let mut store = FrameHistoryStore::default();
        store.write(CallPath::entry(), id, 1, 5, dummy_image());
        assert!(
            store
                .get(CallPath::entry(), id)
                .unwrap()
                .sample(5 - 1)
                .is_none()
        );
    }

    /// Old entries that can no longer answer a `frames_ago <= max_frames_ago` lookup
    /// are evicted, but the boundary entry is kept so a gap query still resolves.
    #[test]
    fn evicts_entries_too_old_to_be_useful() {
        let mut store = FrameHistoryStore::default();
        let id = FrameHistoryId(0);
        let max_frames_ago = 2;
        for frame in 0..10 {
            store.write(CallPath::entry(), id, max_frames_ago, frame, dummy_image());
        }
        let history = store.get(CallPath::entry(), id).unwrap();
        // At frame 9 with max_frames_ago 2, the boundary is frame 7. Eviction is
        // tight on both sides: frame 6 (one below the boundary) IS evicted, so we
        // never keep more than needed; frame 7 (the furthest-back read, target 7)
        // survives, so that read still hits after the write at 9, never missing.
        assert!(history.sample(6).is_none()); // just below the boundary -> evicted
        assert_eq!(history.sample(7).unwrap().frame_index, 7); // boundary -> kept
        assert_eq!(history.sample(8).unwrap().frame_index, 8);
    }
}
