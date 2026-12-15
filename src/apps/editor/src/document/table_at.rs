use super::{AuthoredId, SceneId};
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
        node: AuthoredId,
        #[schemars(with = "String")]
        slot: SlotPath,
    },
}

impl fmt::Display for TableAt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TableAt::Scene(scene) => write!(formatter, "table {scene}"),
            TableAt::NodeInput { node, slot } => {
                write!(formatter, "the table node {node} holds for '{slot}'")
            }
        }
    }
}

/// A [`TableAt`] borrowing its slot from the document, made into one only where it is kept.
#[derive(Clone, Copy)]
pub enum TableAtRef<'a> {
    Scene(SceneId),
    NodeInput { node: AuthoredId, slot: &'a SlotPath },
}

impl TableAtRef<'_> {
    pub fn into_owned(self) -> TableAt {
        match self {
            TableAtRef::Scene(scene) => TableAt::Scene(scene),
            TableAtRef::NodeInput { node, slot } => TableAt::NodeInput {
                node,
                slot: slot.clone(),
            },
        }
    }
}
