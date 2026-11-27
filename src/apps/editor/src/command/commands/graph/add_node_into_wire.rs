use super::{into_wire_edits, require_wire};
use crate::command::commands::{Placing, placed_kind, require_placeable_in};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    CommandQueue, Risk, StaticRisk,
};
use crate::document::{Edit, EntryInProject, NodeId, UiNode, input_id, output_id};
use crate::node_graph::GraphContent;
use crate::placeable::{WireToFit, fit};
use egui::{Pos2, Rect};
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt};

/// Place a new node in the middle of a wire: the wire's source feeds one of
/// its main inputs, its main output feeds the wire's old target
/// (`placeable::fit`), and the nodes on either side slide apart to make room.
/// One undo entry for all of it.
#[derive(Deserialize, JsonSchema)]
pub struct AddNodeIntoWire {
    pub placing: Placing,
    #[schemars(with = "schema::Wire")]
    pub wire: Wire<NodeId>,
    /// Graph space; the node is centred on it - the `+` that was clicked.
    #[schemars(with = "schema::Xy")]
    pub center: Pos2,
    /// The main input the wire's source feeds, of those accepting it (a
    /// transition's From or To); the first one when left out.
    #[serde(default)]
    pub input: Option<SlotId>,
}

impl Command for AddNodeIntoWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = add_node_into_wire(
            ctx,
            &self.placing,
            self.wire,
            self.center,
            self.input.as_ref(),
        )?;
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_wire(ctx, self.wire).and_then(|| {
            let Some(scene) = ctx.document.scene_of(self.wire.to.node) else {
                return Availability::Available;
            };
            require_placeable_in(&self.placing, ctx, scene).and_then(|| {
                Availability::from(&pins_to_wire(
                    ctx,
                    &self.placing,
                    self.wire,
                    self.input.as_ref(),
                ))
            })
        })
    }

    fn display_name(&self) -> String {
        format!("Insert node {} into the wire", self.placing.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddNodeIntoWire {
    const RISK: Risk = Risk::Undoable;
}

/// Places a UiNode of `placing` centred on `center`, in the middle of `wire`,
/// fed through `input` ([`AddNodeIntoWire::input`]), the nodes on either side
/// sliding apart to make room.
pub(in crate::command) fn add_node_into_wire(
    ctx: &mut CommandContext,
    placing: &Placing,
    wire: Wire<NodeId>,
    center: Pos2,
    input: Option<&SlotId>,
) -> Result<NodeId> {
    let (input, output) = pins_to_wire(ctx, placing, wire, input)?;
    let scene = ctx
        .document
        .scene_of(wire.to.node)
        .internal_context("inserting into a wire of no scene")?;
    let id = ctx.node_ids.mint();
    let kind = placed_kind(ctx, placing, scene)?;
    let placed_in = (ctx.document.scene(scene))
        .and_then(EntryInProject::authored_spec)
        .internal_context("inserting into a wire of a scene that holds no graph")?;
    let payload = UiNode::new(ctx.document.entries(), kind.clone(), id, placed_in);

    // Measured, not guessed: the slide-apart and the centring are only
    // right if the size is the one the UiNode is then drawn at.
    let size = {
        let mut scratch = CommandQueue::default();
        let no_updates = BTreeMap::new();
        let mut content = GraphContent::new(
            ctx.document,
            &no_updates,
            &mut scratch,
            Default::default(),
            Vec::new(),
            None,
            ctx.node_graph.theme,
        );
        ctx.node_graph.canvas.measure_node(
            ctx.ui,
            &mut content,
            id,
            &payload,
            &ctx.node_graph.style,
        )
    };
    let rect = Rect::from_center_size(center, size);
    let graph = ctx
        .document
        .scene_graph(scene)
        .internal_context("inserting into a wire of no scene")?;
    let moves = ctx
        .node_graph
        .canvas
        .make_room(graph, wire, rect, &ctx.node_graph.style);

    for node_move in moves {
        ctx.apply(Edit::MoveNode {
            id: node_move.id,
            to: node_move.to,
        })?;
    }
    ctx.apply(Edit::AddNode {
        id,
        scene,
        kind,
        pos: rect.min,
    })?;
    let (input, output) = (input_id(input.as_str()), output_id(output.as_str()));
    for edit in into_wire_edits(ctx.document, wire, id, input, output) {
        ctx.apply(edit)?;
    }
    Ok(id)
}

/// The input and the output of a UiNode of `placing` to wire; why it can't
/// sit on `wire` otherwise.
fn pins_to_wire(
    ctx: &CommandContext,
    placing: &Placing,
    wire: Wire<NodeId>,
    input: Option<&SlotId>,
) -> Result<(SlotId, SlotId)> {
    let interface =
        (placing.interface(ctx)).with_context(|| format!("{} is gone", placing.name()))?;
    let fits = fit(ctx.document, &interface, WireToFit::Between(wire))
        .with_context(|| format!("{} cannot sit on the wire", placing.name()))
        .map_err(|error| error.fix("place it beside the wire instead"))?;
    Ok((fits.input(input)?, fits.output()?))
}
