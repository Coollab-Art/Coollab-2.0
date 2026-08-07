/// Pairs a `FrameHistoryWrite` (which captures frames into a ring buffer) with the
/// `FrameHistoryRead`(s) that serve them back. The two are linked only through
/// the runtime `FrameHistoryStore` keyed by this id. See `102-Frame History Feedback.md`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameHistoryId(pub u64);

impl FrameHistoryId {
    /// Derive an id from what the ring *is*, so it survives recompilation - the
    /// same scheme as `VariableId::stable`. Only has to be unique within one
    /// compilation unit, since each `RtFunction` owns its `FrameHistoryStore`.
    ///
    /// TODO(Variables) `scope` is a human-authored label, so two nodes sharing
    /// one collide silently and end up sharing a ring. Same root cause as the
    /// colliding variable ids in `plug_inputs.rs`; both need a real per-node
    /// identity, and that must land before any public release.
    pub fn stable(scope: &str, name: &str) -> Self {
        Self(utils::stable_hash_two_strings(scope, name))
    }
}
