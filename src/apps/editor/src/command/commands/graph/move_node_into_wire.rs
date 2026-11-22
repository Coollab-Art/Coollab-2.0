use super::{connect_edits, require_nodes, require_wire};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Document, Edit, NodeId};
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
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
        for edit in into_wire_edits(ctx.document, self.wire, self.node, self.input, self.output) {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_nodes(ctx, [&self.node])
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

/// The edits that put the UiNode `node` into `wire`: `output` feeds the
/// wire's target instead, and the wire's source feeds `input`.
pub(super) fn into_wire_edits(
    document: &Document,
    wire: Wire<NodeId>,
    node: NodeId,
    input: InputId,
    output: OutputId,
) -> Vec<Edit> {
    // The old wire's input is rewired from the UiNode, which takes the old
    // source in turn.
    let out_of_node = Wire {
        from: OutPin { node, output },
        to: wire.to,
    };
    let into_node = Wire {
        from: wire.from,
        to: InPin { node, input },
    };
    [out_of_node, into_node]
        .into_iter()
        .flat_map(|connecting| connect_edits(document, connecting))
        .collect()
}
