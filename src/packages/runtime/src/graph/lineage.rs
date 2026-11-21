use crate::prelude::*;

/// The runs of the simulation's states an op's outputs derive from, hashed.
/// A state starts another run when it is seeded again on new arguments, or
/// forgotten (`StateHistory::run_seen`). What stands in for a pending op is
/// its own output from before, recorded with the lineage it had then: once
/// the lineage moved, it is another run's, and is never shown
/// (`CallPull::stand_in`) - a pool's snapshot of its previous run would grow
/// the fresh pool back and finish it. `None` derives from no state.
///
/// Joined in order: the same lineages joined in the same order give the same
/// one, which is all a stand-in compares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct Lineage(Option<Key>);

impl Lineage {
    /// What derives from the state run `run`.
    pub(crate) fn of_run(run: Key) -> Self {
        Self(Some(run))
    }

    /// What derives from both: either one when the other derives from
    /// nothing, or when they are the same - most ops' operands share theirs.
    pub(crate) fn join(self, other: Self) -> Self {
        match (self.0, other.0) {
            (_, None) => self,
            (None, Some(_)) => other,
            (Some(first), Some(second)) if first == second => self,
            (Some(first), Some(second)) => Self(Some(Key::of(&(first, second)))),
        }
    }

    pub(crate) fn join_all(lineages: impl IntoIterator<Item = Self>) -> Self {
        lineages.into_iter().fold(Self::default(), Self::join)
    }
}
