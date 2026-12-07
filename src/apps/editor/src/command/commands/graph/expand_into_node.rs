use super::require_nodes;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use coollab_formats::ui_graph::Owner;
use egui::Vec2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Turn a node shown inside the input of another - the scene picked for it, or its default - into
/// a node of its own on the canvas, beside the node it feeds, still wired into it.
#[derive(Deserialize, JsonSchema, Clone, Hash)]
#[serde(deny_unknown_fields)]
pub struct ExpandIntoNode {
    pub node: NodeId,
}

/// Where an expanded UiNode lands, from the UiNode it feeds: on its left, where what feeds a
/// UiNode sits. The distance is arbitrary.
const EXPANDED_OFFSET: Vec2 = Vec2::new(-250.0, 0.0);

impl Command for ExpandIntoNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let node = (ctx.document.node(self.node))
            .with_internal_context(|| format!("expanding node {}", self.node))?;
        let owner = (node.payload.owner().and_then(Owner::node)).with_internal_context(|| {
            format!("expanding node {}, which no node owns", self.node)
        })?;
        let owner_pos = (ctx.document.node(owner))
            .with_internal_context(|| format!("node {} is owned by a node gone", self.node))?
            .pos;
        let values_set_by_owner = node.payload.values_set_by_owner().clone();
        ctx.apply(Edit::SetOwner {
            id: self.node,
            owner: None,
            values_set_by_owner,
        })?;
        ctx.apply(Edit::MoveNode {
            id: self.node,
            to: owner_pos + EXPANDED_OFFSET,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(node) = ctx.document.node(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let Some(owner) = node.payload.owner().and_then(Owner::node) else {
            return Availability::unavailable(format!(
                "node {} is already a node of its own",
                self.node
            ));
        };
        if (ctx.document.node(owner)).is_some_and(|owner| owner.payload.owner().is_some()) {
            return Availability::unavailable(
                "the node it feeds is shown inside another: expand that one first",
            );
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Expand into a node".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ExpandIntoNode {
    const RISK: Risk = Risk::Undoable;
}
