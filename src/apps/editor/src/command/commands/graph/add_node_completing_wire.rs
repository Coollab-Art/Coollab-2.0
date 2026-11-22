use super::connect_edits;
use crate::command::commands::{Placing, placed_kind};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, input_id, output_id};
use crate::node_graph::{DanglingWire, NodesMenuContext};
use crate::placeable::{Fit, fit};
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::{OptionExt, Result};

/// Place a node on the loose end of a wire dropped in empty space, and wire
/// it in: the output the wire came from feeds one of the node's main inputs,
/// the input it came from is fed by its main output (`placeable::fit`).
#[derive(Deserialize, JsonSchema)]
pub struct AddNodeCompletingWire {
    pub placing: Placing,
    /// Graph space, the node's top-left corner.
    #[schemars(with = "schema::Xy")]
    pub pos: Pos2,
    pub dangling: DanglingWire,
    /// The main input the dragged output feeds, of those accepting it (a
    /// transition's From or To); the first one when left out.
    #[serde(default)]
    pub input: Option<SlotId>,
}

impl AddNodeCompletingWire {
    /// The pin of the node to wire, if the entry fits the wire; why not
    /// otherwise.
    fn pin(&self, ctx: &CommandContext) -> Result<SlotId> {
        let interface = (self.placing.interface(ctx))
            .with_context(|| format!("{} is gone", self.placing.name()))?;
        let context = NodesMenuContext::CompleteWire(self.dangling);
        let (inputs, output) = match fit(ctx.document, &interface, &context) {
            Fit::Fits { inputs, output } => (inputs, output),
            Fit::DoesNotFit(error) => {
                return Err(
                    error.context(format!("{} cannot complete the wire", self.placing.name()))
                );
            }
        };
        match (self.dangling, &self.input) {
            (DanglingWire::FromOutput(_), Some(input)) => (inputs.contains(input))
                .then(|| input.clone())
                .with_context(|| format!("its input '{input}' does not accept the wire")),
            (DanglingWire::FromOutput(_), None) => (inputs.into_iter().next())
                .internal_context("an entry fitting a wire with no input accepting it"),
            (DanglingWire::ToInput(_), _) => {
                output.internal_context("an entry fitting a wire with no output plugging")
            }
        }
    }
}

impl Command for AddNodeCompletingWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = (ctx.document.scene_of(self.dangling.node()))
            .internal_context("completing a wire from no node of any scene")?;
        let pin = self.pin(ctx)?;
        let id: NodeId = ctx.node_ids.mint();
        let kind = placed_kind(ctx, &self.placing, scene)?;
        ctx.apply(Edit::AddNode {
            id,
            scene,
            kind,
            pos: self.pos,
        })?;
        // A UiNode completing a wire into an existing UiNode's input is
        // upstream of it, so what is being previewed should not change. A
        // UiNode fed by a dropped output is what the user just made, and wants
        // to see.
        let (wire, feeds_an_existing_node) = match self.dangling {
            DanglingWire::FromOutput(from) => {
                let to = InPin {
                    node: id,
                    input: input_id(pin.as_str()),
                };
                (Wire { from, to }, false)
            }
            DanglingWire::ToInput(to) => {
                let from = OutPin {
                    node: id,
                    output: output_id(pin.as_str()),
                };
                (Wire { from, to }, true)
            }
        };
        for edit in connect_edits(ctx.document, wire) {
            ctx.apply(edit)?;
        }
        if !feeds_an_existing_node {
            ctx.node_graph.select_only(id);
        }
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let unavailable @ Availability::Unavailable { .. } = self.placing.require(ctx) {
            return unavailable;
        }
        super::require_nodes(ctx, [self.dangling.node()].iter()).and_then(|| match self.pin(ctx) {
            Ok(_) => Availability::Available,
            Err(error) => Availability::Unavailable {
                reason: error.to_string(),
            },
        })
    }

    fn display_name(&self) -> String {
        format!("Add node {} on the wire", self.placing.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddNodeCompletingWire {
    const RISK: Risk = Risk::Undoable;
}
