/// Names one of a function's states, which its `StateRead`s and its
/// `StateWrite` reach it by: declared once per function
/// (`Function::states`), kept per call. See `227-State Node.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StateId(pub u64);

impl StateId {
    /// Derive an id from what the state *is*, so it survives recompilation -
    /// the same scheme as `VariableId::stable`. Only has to be unique within
    /// one function, since a state is kept per call (`CallPath`).
    ///
    /// TODO(Variables) `scope` is a human-authored label, so two nodes sharing
    /// one collide, which codegen refuses when they land in one function. Same
    /// root cause as the colliding variable ids in `plug_inputs.rs`; both need
    /// a real per-node identity, and that must land before any public release.
    pub fn stable(scope: &str, name: &str) -> Self {
        Self(utils::stable_hash_two_strings(scope, name))
    }
}
