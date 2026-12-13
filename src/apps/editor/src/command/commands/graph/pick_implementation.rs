use crate::command::commands::{Placing, SceneToRun, placed_kind, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, input_id, output_id};
use coollab_scenes::grouped_archetype;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Archetype, Interface, Side, SlotId};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, internal_error, user_error};

/// Pick which scene implements a node of a group - a Blend of colours, a Transition between them
/// (Multiply for Screen): the node places it in place of the one it placed, the wires into and out
/// of its main pins kept, and the values set on its inputs kept where the scene picked has an input
/// of that id and type. The node recompiles.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickImplementation {
    pub node: NodeId,
    pub scene: SceneToRun,
}

impl Command for PickImplementation {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let into = (ctx.document.scene_of(self.node))
            .with_internal_context(|| format!("node {} is not there", self.node))?;
        let (placed, archetype) = grouped_interface(ctx, self.node)?;
        let picked = (self.scene.scene_interface(ctx))
            .with_context(|| format!("{} does not load", self.scene.name()))?
            .clone();
        if grouped_archetype(&picked) != Some(archetype) {
            return Err(user_error!(
                "{} is no {} of colours",
                self.scene.name(),
                archetype.label()
            )
            .fix("pick one its dropdown lists"));
        }
        let moved = moved_pins(&placed, &picked, archetype);
        let edits = {
            let node = (ctx.document.node(self.node))
                .with_internal_context(|| format!("node {} is not there", self.node))?;
            // Every moved wire leaves before any arrives, so none arrives on a pin another has
            // not left yet.
            let mut removed = Vec::new();
            let mut added = Vec::new();
            for wire in ctx.document.wires_of(self.node) {
                if let Some(moved_wire) = moved_wire(wire, self.node, &moved) {
                    removed.push(Edit::RemoveWire(wire));
                    added.push(Edit::AddWire {
                        wire: moved_wire,
                        conversion: ctx.document.wire_conversion(wire.to).cloned(),
                    });
                }
            }
            let mut values = Vec::new();
            for input in &placed.inputs {
                let id = &input.contract.id;
                let Some(value) = node.payload.slot_value(input_id(id.as_str())) else {
                    continue;
                };
                // A main pin's value follows it; any other stays on the input of its id.
                let target = moved.inputs.get(id).unwrap_or(id);
                let fits = (picked.inputs.iter()).any(|kept| {
                    kept.contract.id == *target
                        && kept.contract.slot_type() == input.contract.slot_type()
                });
                if target != id || !fits {
                    values.push(Edit::SetSlotValue {
                        id: self.node,
                        input: input_id(id.as_str()),
                        value: None,
                    });
                }
                if target != id && fits {
                    values.push(Edit::SetSlotValue {
                        id: self.node,
                        input: input_id(target.as_str()),
                        value: Some(value.clone()),
                    });
                }
            }
            [removed, added, values].concat()
        };
        let kind = placed_kind(ctx, &Placing::Scene(self.scene.clone()), into)?;
        ctx.apply(Edit::SetKind {
            id: self.node,
            kind,
        })?;
        for edit in edits {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.node(self.node).is_none() {
            return require_nodes(ctx, [&self.node]);
        }
        let archetype = match grouped_interface(ctx, self.node) {
            Ok((_, archetype)) => archetype,
            Err(error) => return Availability::from(&error),
        };
        if self.scene.is_pending(ctx) {
            return Availability::unavailable(format!(
                "{} is still being read: pick it in a moment",
                self.scene.name()
            ));
        }
        let Some(picked) = self.scene.scene_interface(ctx) else {
            return self.scene.require(ctx);
        };
        if grouped_archetype(picked) != Some(archetype) {
            return Availability::unavailable(format!(
                "{} is no {} of colours",
                self.scene.name(),
                archetype.label()
            ));
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        format!("Pick {}", self.scene.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for PickImplementation {
    const RISK: Risk = Risk::Undoable;
}

/// The interface of the scene `node` places, and the archetype of the group it implements; an
/// error for a node of no group.
fn grouped_interface(ctx: &CommandContext, node: NodeId) -> Result<(Interface, Archetype)> {
    let interface = (ctx.document.entry_interface(node))
        .with_context(|| format!("node {node} is still being read"))?;
    let archetype = grouped_archetype(interface).ok_or_else(|| {
        internal_error!("node {node} is neither a Blend nor a Transition of colours")
    })?;
    Ok((Interface::clone(interface), archetype))
}

/// The slot ids of `placed`'s main pins, each with the id of the slot of `picked` playing its part
/// of `archetype`.
struct MovedPins {
    inputs: BTreeMap<SlotId, SlotId>,
    outputs: BTreeMap<SlotId, SlotId>,
}

fn moved_pins(placed: &Interface, picked: &Interface, archetype: Archetype) -> MovedPins {
    let mut moved = MovedPins {
        inputs: BTreeMap::new(),
        outputs: BTreeMap::new(),
    };
    for part in archetype.parts() {
        match part.side() {
            Side::Input => {
                if let (Some(from), Some(to)) =
                    (placed.input_playing(*part), picked.input_playing(*part))
                {
                    moved
                        .inputs
                        .insert(from.contract.id.clone(), to.contract.id.clone());
                }
            }
            Side::Output => {
                if let (Some(from), Some(to)) =
                    (placed.output_playing(*part), picked.output_playing(*part))
                {
                    moved
                        .outputs
                        .insert(from.contract.id.clone(), to.contract.id.clone());
                }
            }
        }
    }
    moved
}

/// `wire`, touching `node`, moved onto the pin of the picked scene playing the part its pin
/// played; `None` where it stays where it is.
fn moved_wire(wire: Wire<NodeId>, node: NodeId, moved: &MovedPins) -> Option<Wire<NodeId>> {
    if wire.to.node == node {
        let (from, to) = (moved.inputs.iter())
            .find(|(from, _)| input_id(from.as_str()) == wire.to.input)?;
        return (from != to).then(|| Wire {
            to: InPin {
                node,
                input: input_id(to.as_str()),
            },
            ..wire
        });
    }
    let (from, to) = (moved.outputs.iter())
        .find(|(from, _)| output_id(from.as_str()) == wire.from.output)?;
    (from != to).then(|| Wire {
        from: OutPin {
            node,
            output: output_id(to.as_str()),
        },
        ..wire
    })
}
