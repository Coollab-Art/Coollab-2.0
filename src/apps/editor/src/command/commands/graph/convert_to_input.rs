use super::{available_node, convert_node};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, UiNodeKind};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Turn a Value node into an Input of its scene, its value the input's
/// default: a node placing the scene gets a pin for it. Its wires stay.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConvertToInput {
    /// The selected node when left out.
    #[serde(default)]
    pub node: Option<AuthoredId>,
}

impl Command for ConvertToInput {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        convert_node(ctx, self.node, UiNodeKind::to_input)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match available_node(ctx, self.node) {
            Ok((_, UiNodeKind::Value(_))) => Availability::Available,
            Ok((id, _)) => Availability::unavailable(format!("node {id} is not a Value node")),
            Err(unavailable) => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Convert to input".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ConvertToInput {
    const RISK: Risk = Risk::Undoable;
}
