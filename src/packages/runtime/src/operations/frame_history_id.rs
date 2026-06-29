/// Pairs a `FrameHistoryWrite` (which captures frames into a ring buffer) with the
/// `FrameHistoryRead`(s) that serve them back. The two are linked only through
/// the runtime `FrameHistoryStore` keyed by this id. See `102-Frame History Feedback.md`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameHistoryId(pub u64);
