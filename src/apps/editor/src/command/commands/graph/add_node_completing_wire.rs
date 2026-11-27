use super::connect_edits;
use crate::command::commands::{Placing, placed_kind, require_placeable_in};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, input_id, output_id};
use crate::placeable::{DanglingWire, WireToFit, fit};
use egui::Pos2;
use egui_noodle::{InPin, OutPin, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::{OptionExt, Result, ResultExt, user_error};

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

impl Command for AddNodeCompletingWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = add_node_completing_wire(
            ctx,
            &self.placing,
            self.pos,
            self.dangling,
            self.input.as_ref(),
        )?;
        // What the user just made is what they want to set in the Inspector,
        // whichever end of the wire it landed on, as `AddNode` does.
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(scene) = ctx.document.scene_of(self.dangling.node()) else {
            return super::require_nodes(ctx, [self.dangling.node()].iter());
        };
        if let unavailable @ Availability::Unavailable { .. } =
            require_placeable_in(&self.placing, ctx, scene)
        {
            return unavailable;
        }
        super::require_nodes(ctx, [self.dangling.node()].iter()).and_then(|| {
            Availability::from(&pin(ctx, &self.placing, self.dangling, self.input.as_ref()))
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

/// Places a UiNode of `placing` at `pos`, on the loose end of `dangling`,
/// wired in through `input` ([`AddNodeCompletingWire::input`]).
pub(in crate::command) fn add_node_completing_wire(
    ctx: &mut CommandContext,
    placing: &Placing,
    pos: Pos2,
    dangling: DanglingWire,
    input: Option<&SlotId>,
) -> Result<NodeId> {
    let scene = (ctx.document.scene_of(dangling.node()))
        .internal_context("completing a wire from no node of any scene")?;
    let pin = pin(ctx, placing, dangling, input)?;
    let id = ctx.node_ids.mint();
    let kind = placed_kind(ctx, placing, scene)?;
    ctx.apply(Edit::AddNode {
        id,
        scene,
        kind,
        pos,
    })?;
    let wire = match dangling {
        DanglingWire::FromOutput(from) => Wire {
            from,
            to: InPin {
                node: id,
                input: input_id(pin.as_str()),
            },
        },
        DanglingWire::ToInput(to) => Wire {
            from: OutPin {
                node: id,
                output: output_id(pin.as_str()),
            },
            to,
        },
    };
    for edit in connect_edits(ctx.document, wire) {
        ctx.apply(edit)?;
    }
    Ok(id)
}

/// The pin of a UiNode of `placing` to wire: the input fed, for a wire
/// dropped from an output, the output feeding, for one dropped from an
/// input; why it can't complete the wire otherwise.
fn pin(
    ctx: &CommandContext,
    placing: &Placing,
    dangling: DanglingWire,
    input: Option<&SlotId>,
) -> Result<SlotId> {
    let interface =
        (placing.interface(ctx)).with_context(|| format!("{} is gone", placing.name()))?;
    let fits = fit(ctx.document, &interface, WireToFit::Dangling(dangling))
        .with_context(|| format!("{} cannot complete the wire", placing.name()))?;
    match (dangling, input) {
        (DanglingWire::FromOutput(_), chosen) => fits.input(chosen),
        (DanglingWire::ToInput(_), None) => fits.output(),
        (DanglingWire::ToInput(_), Some(_)) => Err(user_error!(
            "`input` names an input of the new node, which a wire dropped from an input does not feed"
        )
        .fix("leave `input` out")),
    }
}
