use crate::operations::prelude::*;
use std::num::NonZeroUsize;

/// What a function declares of one of its states. Part of the function's
/// content: two functions declaring a state differently are two functions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StateDeclaration {
    /// What the state holds: what a read outputs, and what its write is fed.
    pub data_type: DataType,
    /// How many steps back a read may look: the state keeps just enough of
    /// its past to answer.
    pub history_depth: NonZeroUsize,
    /// The function giving the state's value on a miss - nothing written that
    /// far back since its arguments last changed, or further back than
    /// `history_depth`: called with the seed arguments of the read
    /// (`OpStateRead::seed_arguments`), it returns a `data_type`.
    pub seed: DataFunctionId,
    /// The other states of the function seeded together with it, each by a
    /// seed of its own: an edit of any of their seeds seeds every one of
    /// them again, so they never mix two seedings - a particle system's
    /// attributes. Empty for a state seeded alone.
    pub seeded_together_with: Vec<StateId>,
}
