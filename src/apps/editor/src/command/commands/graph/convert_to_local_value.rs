use super::{available_node, convert_node};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, UiNodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Turn an Input node into a Value local to its scene, its default the
/// value: the nodes placing the scene lose the pin, and what was wired into
/// it. Its own wires stay.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConvertToLocalValue {
    /// The selected node when left out.
    #[serde(default)]
    pub node: Option<NodeId>,
}

impl Command for ConvertToLocalValue {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        convert_node(ctx, self.node, |kind, _| kind.to_local_value())?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match available_node(ctx, self.node) {
            Ok((_, UiNodeKind::Input(input))) if input.archetype_part.is_some() => {
                Availability::Unavailable {
                    reason: format!(
                        "the input '{}' plays the scene's part, so it stays an Input: make another scene from another template instead",
                        input.label
                    ),
                }
            }
            Ok((_, UiNodeKind::Input(input))) if input.takes_a_value() => Availability::Available,
            Ok((_, UiNodeKind::Input(input))) => Availability::Unavailable {
                reason: format!(
                    "the input '{}' takes a {}, which only a wire gives: it has no value to keep",
                    input.label, input.slot_type
                ),
            },
            Ok((id, _)) => Availability::Unavailable {
                reason: format!("node {id} is not an Input node of its scene"),
            },
            Err(unavailable) => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Convert to local value".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ConvertToLocalValue {
    const RISK: Risk = Risk::Undoable;
}
