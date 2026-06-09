//! Blackboard and variable id. The `Blackboard` is a flat `VariableId ->
//! NamedVariable` map shared between UI, runtime, MIDI, OSC and project
//! save/load.

mod blackboard;
mod named_variable;
pub mod prelude;
mod variable_id;
