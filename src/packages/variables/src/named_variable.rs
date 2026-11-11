use serde::{Deserialize, Serialize};
use values::prelude::ValueWithMetadata;

/// A Blackboard entry: a `ValueWithMetadata` plus the display name the user
/// sees / OSC addresses by. The name is editor/blackboard-layer information,
/// not part of the core value vocabulary. See `85-IrGraph and OpList.md`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct NamedVariable {
    pub name: String,
    pub value: ValueWithMetadata,
}
