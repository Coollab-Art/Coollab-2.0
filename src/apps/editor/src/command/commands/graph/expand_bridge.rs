use super::expand_into_node::write_values_set_by_owner_onto_slots;
use super::require_nodes;
use crate::command::commands::add_again_under_id;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, input_id, output_id};
use coollab_formats::ui_graph::bridge_step_pins;
use egui::Vec2;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Dimension, Interface, SlotId};
use std::sync::Arc;
use utils::{OptionExt, Result};

/// Turn the nodes a wire goes through - the scenes it is drawn or graphed through, shown in the
/// wire's Inspector - into nodes of their own on the canvas, the wire split through them, its
/// conversion kept on the last.
#[derive(Deserialize, JsonSchema, Clone, Hash)]
#[serde(deny_unknown_fields)]
pub struct ExpandBridge {
    /// The input the wire goes into.
    #[schemars(with = "schema::InPin")]
    pub to: InPin<NodeId>,
}

/// How far apart the expanded UiNodes land, leftwards from the UiNode the wire goes into. The
/// distance is arbitrary.
const EXPANDED_SPACING: Vec2 = Vec2::new(-250.0, 0.0);

impl Command for ExpandBridge {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let wire = (ctx.document.wire_into(self.to))
            .with_internal_context(|| format!("expanding the wire into {:?}, gone", self.to))?;
        let conversion = ctx.document.wire_conversion(self.to).cloned();
        let target_pos = (ctx.document.node(self.to.node))
            .with_internal_context(|| format!("node {} is gone", self.to.node))?
            .pos;
        let steps = (ctx.document.bridge_steps(self.to).into_iter())
            .map(|node| {
                let interface = (ctx.document.entry_interface(node))
                    .with_internal_context(|| {
                        format!("node {node} a wire goes through is not ready")
                    })?
                    .clone();
                let (input, output) = bridge_step_pins(&interface)?;
                let dimension = (ctx.document.derived(node))
                    .with_internal_context(|| format!("node {node} is gone"))?
                    .dimension();
                Ok(ExpandedStep {
                    node,
                    input,
                    output,
                    interface,
                    dimension,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // Each moved out of the wire's bridge before the wire goes, its bridge with it.
        let mut wires = Vec::new();
        let mut from = wire.from;
        let count = steps.len();
        for (hop, step) in steps.into_iter().enumerate() {
            let ExpandedStep {
                node,
                input,
                output,
                interface,
                dimension,
            } = step;
            let id = ctx.node_ids.mint();
            #[expect(clippy::cast_precision_loss, reason = "a bridge has a few steps")]
            let offset = EXPANDED_SPACING * (count - hop) as f32;
            add_again_under_id(ctx, node, id, |node| {
                node.owner = None;
                node.pos = target_pos + offset;
                write_values_set_by_owner_onto_slots(node, Some(&interface), dimension);
            })?;
            wires.push(Wire {
                from,
                to: InPin {
                    node: id,
                    input: input_id(input.as_str()),
                },
            });
            from = OutPin {
                node: id,
                output: output_id(output.as_str()),
            };
        }
        ctx.apply(Edit::RemoveWire(wire))?;
        for wire in wires {
            ctx.apply(Edit::AddWire {
                wire,
                conversion: None,
            })?;
        }
        ctx.apply(Edit::AddWire {
            wire: Wire { from, to: self.to },
            conversion,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let unavailable @ Availability::Unavailable { .. } = require_nodes(ctx, [&self.to.node])
        {
            return unavailable;
        }
        let steps = ctx.document.bridge_steps(self.to);
        if steps.is_empty() {
            return Availability::unavailable("the wire into that input goes through no node");
        }
        if !(steps.iter()).all(|step| ctx.document.entry_interface(*step).is_some()) {
            return Availability::unavailable("a node the wire goes through is still loading");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Expand into nodes".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// A UiNode the wire goes through, as it is expanded.
struct ExpandedStep {
    node: NodeId,
    input: SlotId,
    output: SlotId,
    interface: Arc<Interface>,
    dimension: Dimension,
}

impl StaticRisk for ExpandBridge {
    const RISK: Risk = Risk::Undoable;
}
