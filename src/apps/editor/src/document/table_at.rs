use super::{NodeId, SceneId, table_id};
use runtime::TableId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use slots::SlotPath;
use std::fmt;

/// Where an authored table is: a scene of its own, which UiNodes place, or a UiNode's, held for
/// one of its Table inputs while nothing is wired into it (a Keyframes' keys).
#[derive(
    Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize, JsonSchema,
)]
pub enum TableAt {
    Scene(SceneId),
    NodeInput {
        scene: SceneId,
        node: NodeId,
        #[schemars(with = "String")]
        slot: SlotPath,
    },
}

impl TableAt {
    /// The id the tables store knows it by, which the executable reads it by.
    pub fn id(&self) -> TableId {
        match self {
            TableAt::Scene(scene) => table_id(*scene),
            TableAt::NodeInput { scene, node, slot } => {
                TableId::of_unwired_input(*scene, *node, slot)
            }
        }
    }
}

impl fmt::Display for TableAt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TableAt::Scene(scene) => write!(formatter, "table {scene}"),
            TableAt::NodeInput { node, slot, .. } => {
                write!(formatter, "the table node {node} holds for '{slot}'")
            }
        }
    }
}
