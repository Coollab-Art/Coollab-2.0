use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Side, SlotPath};
use utils::{OptionExt, Result};

/// Fold a split Bundle pin of a node back into one pin: its members' pins
/// go, with the wires into or out of them, and so does every split among
/// them.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecomposePin {
    pub node: NodeId,
    pub side: Side,
    /// The pin: an input or output id, `transform`, or a member of one,
    /// `transform.position`.
    #[schemars(with = "String")]
    pub slot: SlotPath,
}

impl Command for RecomposePin {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let node = ctx.document.node(self.node).with_internal_context(|| {
            format!("recomposing a pin of node {}, which is gone", self.node)
        })?;
        let graph = ctx
            .document
            .graph_of(self.node)
            .with_internal_context(|| format!("node {} is in no graph", self.node))?;
        let is_member = |path: &SlotPath| path.is_member_of(&self.slot);
        let mut edits: Vec<Edit> = graph
            .wires()
            .iter()
            .filter(|wire| match self.side {
                Side::Input => {
                    wire.to.node == self.node
                        && node
                            .payload
                            .derived()
                            .input_pin(wire.to.input)
                            .is_some_and(|pin| is_member(&pin.path))
                }
                Side::Output => {
                    wire.from.node == self.node
                        && node
                            .payload
                            .derived()
                            .output_pin(wire.from.output)
                            .is_some_and(|pin| is_member(&pin.path))
                }
            })
            .map(|wire| Edit::RemoveWire(*wire))
            .collect();
        edits.extend(
            node.payload
                .node
                .split_pins()
                .iter()
                .filter(|split| split.side == self.side && split.path.is_at_or_within(&self.slot))
                .map(|split| Edit::SetSplit {
                    id: self.node,
                    pin: split.clone(),
                    split: false,
                }),
        );
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_bundle_pin(ctx, self.node, self.side, &self.slot)
    }

    fn display_name(&self) -> String {
        format!("Recompose {}", self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RecomposePin {
    const RISK: Risk = Risk::Undoable;
}
