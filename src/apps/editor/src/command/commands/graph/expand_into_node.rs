use super::require_nodes;
use crate::command::commands::add_again_under_id;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{NodeId, PortableNode, input_id};
use coollab_formats::places_a_function;
use coollab_formats::ui_graph;
use egui::Vec2;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Dimension, Interface, SlotPath};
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
        let at = (ctx.document.nested_at(self.node)).with_internal_context(|| {
            format!("expanding node {}, which is nested in no input", self.node)
        })?;
        let owner_pos = (at
            .holder
            .node()
            .and_then(|holder| ctx.document.node(holder)))
        .with_internal_context(|| format!("node {} is nested in a node gone", self.node))?
        .pos;
        let interface = ctx.document.entry_interface(self.node).cloned();
        let dimension = (ctx.document.derived(self.node))
            .with_internal_context(|| format!("expanding node {}", self.node))?
            .dimension();
        // Minted: the id derived from its owner is for what the input places once it is gone.
        let id = ctx.node_ids.mint();
        add_again_under_id(ctx, self.node, id, |node| {
            node.owner = None;
            node.pos = owner_pos + EXPANDED_OFFSET;
            write_values_set_by_owner_onto_slots(node, interface.as_deref(), dimension);
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let Some(node) = ctx.document.node(self.node) {
            if let Some(ui_graph::Owner::Wire { node, input, .. }) = node.payload.node.owner() {
                return Availability::unavailable(format!(
                    "node {} is one a wire goes through: expand the wire into '{input}' of node {node} with `graph.expand_bridge`",
                    self.node
                ));
            }
            return Availability::unavailable(format!(
                "node {} is already a node of its own",
                self.node
            ));
        }
        let Some(at) = ctx.document.nested_at(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let shown_inside_another = (at
            .holder
            .node()
            .and_then(|holder| ctx.document.node(holder)))
        .is_none_or(|holder| holder.payload.node.owner().is_some());
        if shown_inside_another {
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

/// `node`, of `interface`, placed in `dimension`, with the values its owner's default set on it written onto its inputs
/// where none is set, so a UiNode of its own carries no value the canvas does not show. Kept only
/// what a slot value cannot stand for: a value on an input placing a function, which keeps its
/// default function from being placed, and the rows of a Table it holds no table for yet. All of
/// them while its interface is not ready.
pub(super) fn write_values_set_by_owner_onto_slots(
    node: &mut PortableNode,
    interface: Option<&Interface>,
    dimension: Dimension,
) {
    let Some(interface) = interface else {
        return;
    };
    let set = std::mem::take(&mut node.values_set_by_owner);
    for (slot, written) in set {
        let Some(input) = interface.input(slot.as_str()) else {
            continue;
        };
        let is_a_table = input.contract.slot_type().named_table().is_some();
        if is_a_table {
            if !node.tables.contains_key(&SlotPath::of_slot(slot.clone())) {
                node.values_set_by_owner.insert(slot, written);
            }
            continue;
        }
        if places_a_function(input, dimension) {
            node.values_set_by_owner.insert(slot, written);
            continue;
        }
        // One that no longer reads was left for the scene's default already.
        if let Ok(value) = input.value_from_written(&written) {
            node.slot_values
                .entry(input_id(slot.as_str()))
                .or_insert(value);
        }
    }
}
