/// Names one of a function's states, which its `StateRead`s and its
/// `StateWrite` reach it by: declared once per function
/// (`DataFunction::states`), kept per call. See `227-State Node.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StateId(pub u64);

impl StateId {
    /// The id of the state `name`, which only has to be unique within its
    /// function: a state is kept per call (`CallPath`). Derived from the name
    /// alone, so it survives a recompile, and a rename of whatever holds the
    /// function.
    pub fn named(name: &str) -> Self {
        Self(utils::stable_hash(name))
    }
}
