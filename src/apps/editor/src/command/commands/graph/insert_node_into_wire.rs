use super::{require_wire, splice_node_into_wire::splice_edits};
use crate::command::commands::{Placing, placed_kind};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    CommandQueue, Risk, StaticRisk,
};
use crate::document::{Edit, EntryInProject, NodeId, UiNode, input_id, output_id};
use crate::node_graph::{GraphContent, NodesMenuContext};
use crate::placeable::{Fit, fit};
use egui::{Pos2, Rect};
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use std::collections::BTreeMap;
use utils::{OptionExt, Result};

/// Place a new node in the middle of a wire: the wire's source feeds one of
/// its main inputs, its main output feeds the wire's old target
/// (`placeable::fit`), and the nodes on either side slide apart to make room.
/// One undo entry for all of it.
#[derive(Deserialize, JsonSchema)]
pub struct InsertNodeIntoWire {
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

impl InsertNodeIntoWire {
    /// The input and the output of the node to wire, if the entry fits the
    /// wire; why not otherwise.
    fn pins(&self, ctx: &CommandContext) -> Result<(SlotId, SlotId)> {
        let interface = (self.placing.interface(ctx))
            .with_context(|| format!("{} is gone", self.placing.name()))?;
        let context = NodesMenuContext::InsertIntoWire(self.wire);
        let (inputs, output) = match fit(ctx.document, &interface, &context) {
            Fit::Fits { inputs, output } => (inputs, output),
            Fit::DoesNotFit(error) => {
                return Err(error
                    .context(format!("{} cannot sit on the wire", self.placing.name()))
                    .fix("place it beside the wire instead"));
            }
        };
        let input = match &self.input {
            Some(input) => (inputs.contains(input))
                .then(|| input.clone())
                .with_context(|| format!("its input '{input}' does not accept the wire"))?,
            None => (inputs.into_iter().next())
                .internal_context("an entry fitting a wire with no input accepting it")?,
        };
        let output = output.internal_context("an entry fitting a wire with no output plugging")?;
        Ok((input, output))
    }
}

impl Command for InsertNodeIntoWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (input, output) = self.pins(ctx)?;
        let scene = ctx
            .document
            .scene_of(self.wire.to.node)
            .internal_context("inserting into a wire of no scene")?;
        let id = ctx.node_ids.mint();
        let kind = placed_kind(ctx, &self.placing, scene)?;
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
            );
            ctx.node_graph.canvas.measure_node(
                ctx.ui,
                &mut content,
                id,
                &payload,
                &ctx.node_graph.style,
            )
        };
        let rect = Rect::from_center_size(self.center, size);
        let graph = ctx
            .document
            .scene_graph(scene)
            .internal_context("inserting into a wire of no scene")?;
        let moves = ctx
            .node_graph
            .canvas
            .make_room(graph, self.wire, rect, &ctx.node_graph.style);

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
        for edit in splice_edits(ctx.document, self.wire, id, input, output) {
            ctx.apply(edit)?;
        }
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let unavailable @ Availability::Unavailable { .. } = self.placing.require(ctx) {
            return unavailable;
        }
        require_wire(ctx, self.wire).and_then(|| match self.pins(ctx) {
            Ok(_) => Availability::Available,
            Err(error) => Availability::Unavailable {
                reason: error.to_string(),
            },
        })
    }

    fn display_name(&self) -> String {
        format!("Insert node {} into the wire", self.placing.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for InsertNodeIntoWire {
    const RISK: Risk = Risk::Undoable;
}
