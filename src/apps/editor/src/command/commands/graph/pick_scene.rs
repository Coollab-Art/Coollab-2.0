use crate::command::commands::{SceneToRun, require_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, input_id};
use crate::document::{nesting_edit, owned_node_id};
use crate::placeable::verify_placeable;
use coollab_formats::ui_graph::NestedToPlace;
use coollab_formats::{FedInput, output_feeding};
use egui_noodle::InPin;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, internal_error};

/// Pick the scene a node calls for one of its inputs taking a scene as a function, or places into
/// one of its inputs placing a function while nothing is wired into it (an
/// Outline's shape, a Disk until another is picked), from the library or
/// among the project's scenes: one whose inputs and outputs fit it. The node
/// recompiles.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickScene {
    pub node: NodeId,
    /// The input's id, as its scene declares it.
    pub slot: String,
    pub scene: SceneToRun,
}

impl Command for PickScene {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let slot = SlotId::new(&self.slot)?;
        let scene = self.scene.scene(ctx)?;
        let picked = owned_node_id(self.node, &slot, scene);
        let replaced = ctx.document.owned_at(self.node, &slot);
        if replaced == Some(picked) {
            return Ok(CommandOutput::Nothing.into());
        }
        let owner = (ctx.document.placement(self.node))
            .with_internal_context(|| format!("picking a scene for node {}", self.node))?;
        if owner.placed_entry().is_none() {
            return Err(internal_error!(
                "picking a scene for node {}, which places neither a scene nor a rule",
                self.node
            ));
        }
        let name = ctx
            .document
            .compilable_scenes()
            .get(scene)?
            .name()
            .to_owned();
        // It feeds the input from the output its scene says, none stored: refused where it cannot
        // say which, or does not fit an input calling it on each row.
        {
            let holder = (ctx.document.entry_interface(self.node))
                .with_internal_context(|| format!("node {} is not ready", self.node))?;
            let slot = (holder.positional_inputs())
                .find(|input| input.contract.id == slot)
                .with_internal_context(|| format!("node {} has no input '{slot}'", self.node))?;
            let candidate =
                (ctx.document.compilable_scenes().get(scene)?.interface()).ready_or_error()?;
            let into = FedInput::Slot { slot, holder };
            output_feeding(into, &name, candidate, None)?;
        }
        // The placement it replaces goes with those nested in it; the scene picked comes with its
        // own defaults.
        if let Some(replaced) = replaced {
            ctx.apply(Edit::RemoveNode(replaced))?;
        }
        // A wire the graph hides - from an output its source no longer has -
        // leaves the input free to the user, who picks in its place.
        let input = InPin {
            node: self.node,
            input: input_id(slot.as_str()),
        };
        if let Some(hidden) =
            (ctx.document.wire_into(input)).filter(|wire| !ctx.document.shows_wire(*wire))
        {
            ctx.apply(Edit::RemoveWire(hidden))?;
        }
        let nested = NestedToPlace {
            id: picked.of_its_placement(),
            name,
            scene,
            values_set_by_owner: BTreeMap::new(),
        };
        ctx.apply(nesting_edit(self.node.into(), slot, nested))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(into) = ctx.document.scene_of(self.node) else {
            return require_nodes(ctx, [&self.node]);
        };
        let Some(slot) = SlotId::new(&self.slot).ok() else {
            return Availability::unavailable(format!("\"{}\" is not an input's name", self.slot));
        };
        let Some(input) = ctx.document.function_input(self.node, &slot) else {
            return Availability::unavailable(format!(
                "node {} has no input taking or placing a function \"{}\" to pick a scene for",
                self.node, self.slot
            ));
        };
        // As its Inspector shows it: the wire, no dropdown.
        let to = InPin {
            node: self.node,
            input: input_id(slot.as_str()),
        };
        if ctx.document.shows_wire_into(to) {
            return Availability::unavailable(format!(
                "a node is wired into \"{}\": remove that wire first",
                self.slot
            ));
        }
        if self.scene.is_pending(ctx) {
            return Availability::unavailable(format!(
                "{} is still being read: pick it in a moment",
                self.scene.name()
            ));
        }
        let Some(interface) = self.scene.scene_interface(ctx) else {
            return self.scene.require(ctx);
        };
        // Refused as its dropdown greys it.
        let fits = (input.fit(ctx.document, ctx.library, &self.scene, interface))
            .and_then(|()| verify_placeable(ctx.document, ctx.library, into, &self.scene));
        Availability::from(&fits.fix("pick one of the scenes its dropdown lists"))
    }

    fn display_name(&self) -> String {
        format!("Pick {} for {}", self.scene.name(), self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for PickScene {
    const RISK: Risk = Risk::Undoable;
}
