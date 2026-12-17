use crate::command::commands::{Placing, SceneToRun, placed_kind, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, Edit, InputValues, NodeId, input_id, output_id};
use crate::placeable::verify_placeable;
use coollab_scenes::{Group, group_of};
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{Interface, Side};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, user_error};

/// Pick which scene implements a node of a group - a Blend of colours, a Transition between them
/// (Multiply for Screen): the node places it in place of the one it placed, the wires into and out
/// of its main pins kept, those of pins the scene picked lacks removed, and the values set on its
/// inputs kept where the scene picked has an input of that id and type. The node recompiles.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickImplementation {
    pub node: NodeId,
    pub scene: SceneToRun,
}

impl Command for PickImplementation {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let group = verify_pick(ctx, self.node, &self.scene)?;
        let scene = (ctx.document.scene_of(self.node))
            .with_internal_context(|| format!("node {} is not there", self.node))?;
        let kind = placed_kind(ctx, &Placing::Scene(self.scene.clone()), scene)?;
        let edits = {
            let placement = (ctx.document.placement(self.node))
                .with_internal_context(|| format!("node {} places no scene", self.node))?;
            if placement.placed_entry() == kind.placed_entry() {
                return Ok(CommandOutput::Nothing.into());
            }
            let placed = (ctx.document.entry_interface(self.node))
                .with_context(|| format!("node {} is still being read", self.node))?;
            let picked = (self.scene.scene_interface(ctx))
                .with_context(|| format!("{} does not load", self.scene.name()))?;
            let moved = moved_pins(placed, picked, group);
            [
                wire_edits(ctx.document, self.node, picked, &moved),
                owned_output_edit(ctx.document, self.node, &moved),
                value_edits(
                    (self.node, placement.input_values()),
                    (placed, picked),
                    &moved,
                ),
            ]
            .concat()
        };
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
        if ctx.document.placement(self.node).is_none() {
            return require_nodes(ctx, [&self.node]);
        }
        if self.scene.is_pending(ctx) {
            return Availability::unavailable(format!(
                "{} is still being read: pick it in a moment",
                self.scene.name()
            ));
        }
        if self.scene.scene_interface(ctx).is_none() {
            return self.scene.require(ctx);
        }
        Availability::from(&verify_pick(ctx, self.node, &self.scene))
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

/// The group `node` implements, which `scene` may implement in its place: an error, as its
/// dropdown greys it, where `scene` implements another or may not be placed there.
fn verify_pick(ctx: &CommandContext, node: NodeId, scene: &SceneToRun) -> Result<Group> {
    let into = (ctx.document.scene_of(node))
        .with_internal_context(|| format!("node {node} is not there"))?;
    let placed = (ctx.document.entry_interface(node))
        .with_context(|| format!("node {node} is still being read"))?;
    let group = group_of(placed)
        .with_context(|| format!("node {node} is neither a Blend nor a Transition of colours"))
        .fix("select a Blend or a Transition node")?;
    let picked =
        (scene.scene_interface(ctx)).with_context(|| format!("{} does not load", scene.name()))?;
    let fits = if group_of(picked) == Some(group) {
        verify_placeable(ctx.document, ctx.library, into, scene)
    } else {
        Err(user_error!(
            "{} is no {} of colours",
            scene.name(),
            group.label()
        ))
    };
    fits.fix("pick one of the scenes its dropdown lists")?;
    Ok(group)
}

/// For each main pin a pick moves: its slot id before, the id of the pin playing its part after.
struct MovedPins {
    inputs: BTreeMap<InputId, InputId>,
    outputs: BTreeMap<OutputId, OutputId>,
}

/// The main pins of `placed`, each with the pin of `picked` playing its part of `group`'s
/// archetype.
fn moved_pins(placed: &Interface, picked: &Interface, group: Group) -> MovedPins {
    let mut moved = MovedPins {
        inputs: BTreeMap::new(),
        outputs: BTreeMap::new(),
    };
    for part in group.archetype().parts() {
        match part.side() {
            Side::Input => {
                if let (Some(from), Some(to)) =
                    (placed.input_playing(*part), picked.input_playing(*part))
                {
                    moved.inputs.insert(
                        input_id(from.contract.id.as_str()),
                        input_id(to.contract.id.as_str()),
                    );
                }
            }
            Side::Output => {
                if let (Some(from), Some(to)) =
                    (placed.output_playing(*part), picked.output_playing(*part))
                {
                    moved.outputs.insert(
                        output_id(from.contract.id.as_str()),
                        output_id(to.contract.id.as_str()),
                    );
                }
            }
        }
    }
    moved
}

/// The wire edits picking `picked` for `node` makes: a main pin's wires moved onto the pin of
/// `picked` playing its part, the wires of a pin `picked` lacks removed. Every moved wire leaves
/// before any arrives, so none arrives on a pin another has not left yet.
fn wire_edits(
    document: &Document,
    node: NodeId,
    picked: &Interface,
    moved: &MovedPins,
) -> Vec<Edit> {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    // A function nested in an input stays under it: no wire to move.
    for wire in document.wires_of(node) {
        if let Some(moved_wire) = moved_wire(wire, node, moved) {
            removed.push(Edit::RemoveWire(wire));
            added.push(Edit::AddWire {
                wire: moved_wire,
                conversion: document.wire_conversion(wire.to).cloned(),
            });
        } else if !has_pin_of(wire, node, picked) {
            removed.push(Edit::RemoveWire(wire));
        }
    }
    [removed, added].concat()
}

/// Where `node` is nested in an input - a layer's transition or blend, the function of a UiNode's
/// input -, the edit moving what feeds that input onto the output of the picked scene playing the
/// part its output played, as [`wire_edits`] moves a wire out of it.
fn owned_output_edit(document: &Document, node: NodeId, moved: &MovedPins) -> Vec<Edit> {
    let Some(nested) = document.nested_at(node) else {
        return Vec::new();
    };
    match moved.outputs.get(&nested.output) {
        Some(&output) if output != nested.output => {
            vec![Edit::SetOwnedOutput { id: node, output }]
        }
        _ => Vec::new(),
    }
}

/// `wire`, touching `node`, moved onto the pin of the picked scene playing the part its pin
/// played; `None` where it stays where it is.
fn moved_wire(wire: Wire<NodeId>, node: NodeId, moved: &MovedPins) -> Option<Wire<NodeId>> {
    if wire.to.node == node {
        let input = *moved.inputs.get(&wire.to.input)?;
        return (input != wire.to.input).then_some(Wire {
            to: InPin { node, input },
            ..wire
        });
    }
    let output = *moved.outputs.get(&wire.from.output)?;
    (output != wire.from.output).then_some(Wire {
        from: OutPin { node, output },
        ..wire
    })
}

/// Whether `picked` has the pin of `node` that `wire` touches.
fn has_pin_of(wire: Wire<NodeId>, node: NodeId, picked: &Interface) -> bool {
    if wire.to.node == node {
        (picked.inputs.iter()).any(|input| input_id(input.contract.id.as_str()) == wire.to.input)
    } else {
        (picked.outputs.iter())
            .any(|output| output_id(output.contract.id.as_str()) == wire.from.output)
    }
}

/// The value edits picking `picked` for the UiNode `id`, `node`, placing `placed`, makes: a main
/// pin's value follows it, any other stays on the input of its id, each cleared where `picked` has
/// no input of its type to take it. Every moved value leaves before any arrives, so none is
/// cleared once another arrived on its input.
fn value_edits(
    (id, values): (NodeId, InputValues<'_>),
    (placed, picked): (&Interface, &Interface),
    moved: &MovedPins,
) -> Vec<Edit> {
    let mut cleared = Vec::new();
    let mut set = Vec::new();
    for input in &placed.inputs {
        let source = input_id(input.contract.id.as_str());
        let Some(value) = values.slot_value(source) else {
            continue;
        };
        let target = moved.inputs.get(&source).copied().unwrap_or(source);
        let fits = (picked.inputs.iter()).any(|kept| {
            input_id(kept.contract.id.as_str()) == target
                && kept.contract.slot_type() == input.contract.slot_type()
        });
        // Kept on its input, which the picked scene has, of its type.
        if target == source && fits {
            continue;
        }
        // Gone from its input: moved, or the picked scene has no input of its type to take it.
        cleared.push(Edit::SetSlotValue {
            id: id.into(),
            input: source,
            value: None,
        });
        // Moved onto the pin playing its main pin's part.
        if fits {
            set.push(Edit::SetSlotValue {
                id: id.into(),
                input: target,
                value: Some(value.clone()),
            });
        }
    }
    [cleared, set].concat()
}
