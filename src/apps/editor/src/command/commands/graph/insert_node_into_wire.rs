use super::{require_wire, splice_node_into_wire::splice_edits};
use crate::command::commands::{Placing, placed_kind};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput,
    CommandQueue, Risk, StaticRisk,
};
use crate::document::{
    Edit, EntryInProject, NodeId, UiNode, image_output_of, primary_image_input_of,
};
use crate::node_graph::GraphContent;
use egui::{Pos2, Rect};
use egui_noodle::Wire;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use utils::{OptionExt, Result};

/// Place a new node in the middle of a wire: the wire's source feeds its
/// image input, its image feeds the wire's old target, and the nodes on
/// either side slide apart to make room. One undo entry for all of it.
#[derive(Deserialize, JsonSchema)]
pub struct InsertNodeIntoWire {
    pub placing: Placing,
    #[schemars(with = "schema::Wire")]
    pub wire: Wire<NodeId>,
    /// Graph space; the node is centred on it - the `+` that was clicked.
    #[schemars(with = "schema::Xy")]
    pub center: Pos2,
}

impl Command for InsertNodeIntoWire {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let pins = self.placing.interface(ctx).map(|interface| {
            (
                primary_image_input_of(&interface),
                image_output_of(&interface),
            )
        });
        let Some((Some(image_input), Some(image_output))) = pins else {
            // `availability` refuses this; reaching it means it was skipped.
            return Err(utils::internal_error!(
                "splicing {} into a wire, but it is gone or has no image input or no image output",
                self.placing.name()
            ));
        };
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
        ctx.resolve_particle_conflicts(&BTreeSet::from([id]))?;
        for edit in splice_edits(ctx.document, self.wire, id, image_input, image_output) {
            ctx.apply(edit)?;
        }
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(interface) = self.placing.interface(ctx) else {
            return self.placing.require(ctx);
        };
        if primary_image_input_of(&interface).is_none() || image_output_of(&interface).is_none() {
            return Availability::Unavailable {
                reason: format!(
                    "{} does not take an image and hand one on, so it cannot sit on a wire - place it beside the wire instead",
                    self.placing.name()
                ),
            };
        }
        require_wire(ctx, self.wire)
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
