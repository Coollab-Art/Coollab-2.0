use super::connect_edits;
use crate::command::commands::placed_node;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, first_image_input, image_output_of};
use crate::node_graph::DanglingWire;
use compiler_frontend::scene_library::LibraryEntryId;
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Place a node on the loose end of a wire dropped in empty space, and wire
/// it in: outputs the wire came from feed the node's image input, inputs it
/// came from are fed by the node's image.
#[derive(Deserialize, JsonSchema)]
pub struct AddNodeCompletingWire {
    pub definition: LibraryEntryId,
    /// Graph space, the node's top-left corner.
    #[schemars(with = "schema::Xy")]
    pub pos: Pos2,
    pub dangling: DanglingWire,
}

impl Command for AddNodeCompletingWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = match &self.dangling {
            DanglingWire::FromOutputs(outputs) => outputs.first().map(|pin| pin.node),
            DanglingWire::ToInputs(inputs) => inputs.first().map(|pin| pin.node),
        }
        .and_then(|node| ctx.document.scene_of(node))
        .internal_context("completing a wire from no node of any scene")?;
        let id = ctx.node_ids.mint();
        let image_input = first_image_input(ctx.library, &self.definition);
        let image_output = image_output_of(ctx.library, &self.definition)
            .map(|output| OutPin { node: id, output });
        let authored = placed_node(ctx, &self.definition)?;
        ctx.apply(Edit::AddNode {
            id,
            scene,
            authored,
            pos: self.pos,
        })?;
        // A node completing a wire into an existing node's input is upstream
        // of it, so what is being previewed should not change. A node fed by
        // a dropped output is what the user just made, and wants to see.
        let feeds_an_existing_node = match self.dangling {
            DanglingWire::FromOutputs(outputs) => {
                // A node with no image input cannot take an image wire; it is
                // simply placed.
                if let Some(input) = image_input {
                    for from in outputs {
                        let wire = Wire {
                            from,
                            to: InPin { node: id, input },
                        };
                        for edit in connect_edits(ctx.document, wire) {
                            ctx.apply(edit)?;
                        }
                    }
                }
                false
            }
            DanglingWire::ToInputs(inputs) => {
                // A node producing no image has nothing to feed them with; it
                // is simply placed, as above.
                if let Some(from) = image_output {
                    for to in inputs {
                        let wire = Wire { from, to };
                        for edit in connect_edits(ctx.document, wire) {
                            ctx.apply(edit)?;
                        }
                    }
                }
                true
            }
        };
        if !feeds_an_existing_node {
            ctx.node_graph.select_only(id);
        }
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.library.find(&self.definition).is_none() {
            return Availability::Unavailable {
                reason: format!(
                    "no node named {} in the library - check the file exists under res/Nodes",
                    self.definition.name
                ),
            };
        }
        let ends: Vec<_> = match &self.dangling {
            DanglingWire::FromOutputs(outputs) => outputs.iter().map(|pin| pin.node).collect(),
            DanglingWire::ToInputs(inputs) => inputs.iter().map(|pin| pin.node).collect(),
        };
        super::require_nodes(ctx, ends.iter())
    }

    fn display_name(&self) -> String {
        format!("Add node {} on the wire", self.definition.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddNodeCompletingWire {
    const RISK: Risk = Risk::Undoable;
}
