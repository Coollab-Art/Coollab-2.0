// See `83-Node Parameters as Variables.md`
use variables::prelude::VariableId;

/// A node parameter that's either hardcoded (`Constant`) or driven by a
/// Blackboard Variable (`Variable`) so it can be set at runtime via OSC/MIDI/script.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source<T> {
    Constant(T),
    Variable(VariableId),
}
