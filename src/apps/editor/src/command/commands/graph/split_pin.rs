use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{self, Edit, AuthoredId};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Side, SlotPath};
use utils::Result;

/// Show a Bundle pin of a node as its members' pins, under it. Each member of
/// an input then takes the wire into its own pin, the others the input's,
/// its rest; each member of an output gives its own wire. A member that is
/// a Bundle splits again.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitPin {
    pub node: AuthoredId,
    pub side: Side,
    /// The pin: an input or output id, `transform`, or a member of one split
    /// already, `transform.position`.
    #[schemars(with = "String")]
    pub slot: SlotPath,
}

impl Command for SplitPin {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let pin = document::PinAddress {
            side: self.side,
            path: self.slot,
        };
        let is_split = ctx
            .document
            .node(self.node)
            .is_some_and(|node| node.payload.split_pins().contains(&pin));
        if !is_split {
            ctx.apply(Edit::SetSplit {
                id: self.node,
                pin,
                split: true,
            })?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_bundle_pin(ctx, self.node, self.side, &self.slot)
    }

    fn display_name(&self) -> String {
        format!("Split {}", self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SplitPin {
    const RISK: Risk = Risk::Undoable;
}
