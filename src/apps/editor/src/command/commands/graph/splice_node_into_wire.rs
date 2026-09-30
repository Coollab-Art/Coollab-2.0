use super::{connect_edits, require_nodes, require_wire};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::document::{Document, Edit, NodeId};
use egui_noodle::{InPin, InputId, OutPin, OutputId, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Splice a node that already exists into a wire - what dropping a node on a
/// wire does. Its `input` takes the wire's source, its `output` feeds the
/// wire's old target, and the nodes on either side slide apart to make room.
#[derive(Deserialize, JsonSchema)]
pub struct SpliceNodeIntoWire {
    pub node: NodeId,
    #[schemars(with = "schema::Wire")]
    pub wire: Wire<NodeId>,
    #[schemars(with = "u64")]
    pub input: InputId,
    #[schemars(with = "u64")]
    pub output: OutputId,
}

impl Command for SpliceNodeIntoWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // The node has been drawn, so its rect is known.
        let moves = match ctx.node_graph.canvas.layout().nodes.get(&self.node) {
            Some(layout) => {
                let rect = layout.rect;
                ctx.node_graph.canvas.make_room(
                    ctx.document.graph(),
                    self.wire,
                    rect,
                    &ctx.node_graph.style,
                )
            }
            None => Vec::new(),
        };
        for node_move in moves {
            ctx.apply(Edit::MoveNode {
                id: node_move.id,
                to: node_move.to,
            })?;
        }
        for edit in splice_edits(ctx.document, self.wire, self.node, self.input, self.output) {
            ctx.apply(edit)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match require_nodes(ctx, [&self.node]) {
            Availability::Available => require_wire(ctx, self.wire),
            unavailable => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Splice the node into the wire".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for SpliceNodeIntoWire {
    const MUTATES: Mutates = Mutates::Document;
}

/// The edits that splice `node` into `wire`: the wire goes, its source feeds
/// `input`, `output` feeds its old target.
pub(super) fn splice_edits(
    document: &Document,
    wire: Wire<NodeId>,
    node: NodeId,
    input: InputId,
    output: OutputId,
) -> Vec<Edit> {
    let mut edits = vec![Edit::RemoveWire(wire)];
    // `connect_edits` reads the document as it is *now*, before the removal
    // above has been applied, so the old wire must be kept out of what it
    // would displace: it is already in `edits`.
    let into_node = Wire {
        from: wire.from,
        to: InPin { node, input },
    };
    let out_of_node = Wire {
        from: OutPin { node, output },
        to: wire.to,
    };
    for connecting in [into_node, out_of_node] {
        edits.extend(
            connect_edits(document, connecting)
                .into_iter()
                .filter(|edit| !matches!(edit, Edit::RemoveWire(removed) if *removed == wire)),
        );
    }
    edits
}
