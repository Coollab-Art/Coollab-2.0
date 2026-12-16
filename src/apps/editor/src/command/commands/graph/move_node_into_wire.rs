use super::{require_canvas_nodes, require_wire};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use egui_noodle::{InputId, OutputId, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Move a node that already exists into a wire - what dropping a node on a
/// wire does. Its `input` takes the wire's source, its `output` feeds the
/// wire's old target, and the nodes on either side slide apart to make room.
#[derive(Deserialize, JsonSchema)]
pub struct MoveNodeIntoWire {
    pub node: NodeId,
    #[schemars(with = "schema::Wire")]
    pub wire: Wire<NodeId>,
    #[schemars(with = "u64")]
    pub input: InputId,
    #[schemars(with = "u64")]
    pub output: OutputId,
}

impl Command for MoveNodeIntoWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // The UiNode has been drawn, so its rect is known.
        let layout = ctx.node_graph.canvas.layout().nodes.get(&self.node);
        let moves = match (layout, ctx.document.graph_of(self.node)) {
            (Some(layout), Some(graph)) => ctx.node_graph.canvas.make_room(
                graph,
                self.wire,
                layout.rect,
                &ctx.node_graph.style,
            ),
            _ => Vec::new(),
        };
        for node_move in moves {
            ctx.apply(Edit::MoveNode {
                id: node_move.id,
                to: node_move.to,
            })?;
        }
        for edit in
            super::into_wire_edits(ctx.document, self.wire, self.node, self.input, self.output)
        {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_canvas_nodes(ctx, [&self.node])
            .and_then(|| require_wire(ctx, self.wire))
            .and_then(|| {
                let fits = (ctx.document).verify_move_into_wire(
                    self.node,
                    self.wire,
                    self.input,
                    self.output,
                );
                Availability::from(&fits)
            })
    }

    fn display_name(&self) -> String {
        "Move the node into the wire".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MoveNodeIntoWire {
    const RISK: Risk = Risk::Undoable;
}
