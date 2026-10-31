use super::{require_wire, splice_node_into_wire::splice_edits};
use crate::command::commands::placed_node;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    CommandQueue, Risk, StaticRisk,
};
use crate::document::{Edit, GraphNode, NodeId, first_image_input, image_output_of};
use crate::node_graph::GraphContent;
use compiler_frontend::scene_library::LibraryEntryId;
use egui::{Pos2, Rect};
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Place a new node in the middle of a wire: the wire's source feeds its
/// image input, its image feeds the wire's old target, and the nodes on
/// either side slide apart to make room. One undo entry for all of it.
#[derive(Deserialize, JsonSchema)]
pub struct InsertNodeIntoWire {
    pub definition: LibraryEntryId,
    #[schemars(with = "schema::Wire")]
    pub wire: Wire<NodeId>,
    /// Graph space; the node is centred on it - the `+` that was clicked.
    #[schemars(with = "schema::Xy")]
    pub center: Pos2,
}

impl Command for InsertNodeIntoWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (Some(image_input), Some(image_output)) = (
            first_image_input(ctx.library, &self.definition),
            image_output_of(ctx.library, &self.definition),
        ) else {
            // `availability` refuses this; reaching it means it was skipped.
            return Err(utils::internal_error!(
                "splicing {} into a wire, but it has no image input or no image output",
                self.definition.name
            ));
        };
        let id = ctx.node_ids.mint();
        let authored = placed_node(ctx, &self.definition)?;
        let payload = GraphNode::new(&ctx.document.catalog(), authored.clone(), id);

        // Measured, not guessed: the slide-apart and the centring are only
        // right if the size is the one the node is then drawn at.
        let size = {
            let mut scratch = CommandQueue::default();
            let mut content = GraphContent::new(
                ctx.library,
                ctx.document.catalog(),
                Default::default(),
                &mut scratch,
                Default::default(),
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
        let (scene, graph) = ctx
            .document
            .scene_of(self.wire.to.node)
            .and_then(|scene| Some((scene, ctx.document.scene(scene)?.graph())))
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
            authored,
            pos: rect.min,
        })?;
        for edit in splice_edits(ctx.document, self.wire, id, image_input, image_output) {
            ctx.apply(edit)?;
        }
        ctx.node_graph.select_only(id);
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
        if first_image_input(ctx.library, &self.definition).is_none()
            || image_output_of(ctx.library, &self.definition).is_none()
        {
            return Availability::Unavailable {
                reason: format!(
                    "{} does not take an image and hand one on, so it cannot sit on a wire - place it beside the wire instead",
                    self.definition.name
                ),
            };
        }
        require_wire(ctx, self.wire)
    }

    fn display_name(&self) -> String {
        format!("Insert node {} into the wire", self.definition.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for InsertNodeIntoWire {
    const RISK: Risk = Risk::Undoable;
}
