use crate::command::commands::project_folder;
use crate::command::commands::{ArchetypeParts, add_portable_nodes};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, PortableNodes};
use egui::{Pos2, Rect};
use egui_noodle::{InPin, Selection, Wire};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::{OptionExt, Result};

// Why, unlike a paste, incoming wires are kept: `207-Project Document and Sync.md`.
// Why the UiNodes default to the selection: `191-Command Buttons and Key Bindings.md`.
/// Copy nodes right below themselves and select the copies, leaving the
/// clipboard alone. A copy keeps the wires between the nodes, and is fed by
/// what fed its original from outside them: a duplicated branch is fed like
/// the original.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Duplicate {
    /// The selection when left out.
    #[serde(default)]
    pub nodes: Option<BTreeSet<NodeId>>,
}

/// Between the originals and their copies.
const GAP: f32 = 40.0;
/// What a UiNode not drawn yet is taken to measure.
const UNDRAWN_NODE_HEIGHT: f32 = 150.0;

impl Duplicate {
    fn nodes(&self, ctx: &CommandContext) -> BTreeSet<NodeId> {
        match &self.nodes {
            Some(nodes) => nodes.clone(),
            None => ctx.node_graph.canvas.selection().nodes.clone(),
        }
    }
}

impl Command for Duplicate {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let nodes = self.nodes(ctx);
        let scene = nodes
            .iter()
            .find_map(|node| ctx.document.scene_of(*node))
            .internal_context("duplicating nodes of no scene, which availability refuses")?;
        let portable = PortableNodes::of(ctx.document, &nodes, project_folder(ctx));
        let height = height(ctx, &portable);
        let added = add_portable_nodes(
            ctx,
            portable,
            scene,
            egui::vec2(0.0, height + GAP),
            ArchetypeParts::Strip,
        )?;

        // What fed the originals from outside them feeds their copies, converted as it was.
        let incoming: Vec<Edit> = ctx
            .document
            .scene_graph(scene)
            .internal_context("duplicated into a scene that is gone")?
            .wires()
            .iter()
            .filter(|wire| !added.contains_key(&wire.from.node))
            .filter_map(|wire| {
                let node = *added.get(&wire.to.node)?;
                Some(Edit::AddWire {
                    wire: Wire {
                        from: wire.from,
                        to: InPin { node, ..wire.to },
                    },
                    conversion: ctx.document.wire_conversion(wire.to).cloned(),
                })
            })
            .collect();
        for edit in incoming {
            ctx.apply(edit)?;
        }
        // The UiNodes they own are shown inside them, never selected.
        let shown = (added.into_values()).filter(|id| {
            (ctx.document.node(*id)).is_some_and(|node| node.payload.owner().is_none())
        });
        ctx.node_graph.set_selection(Selection::of_nodes(shown));
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_some_nodes(ctx, &self.nodes(ctx))
    }

    fn display_name(&self) -> String {
        "Duplicate".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// The height of the box around `portable`, from the rects the canvas drew
/// them with; guessed from their positions when one is not drawn - in a scene
/// not shown, or just added by a client.
fn height(ctx: &CommandContext, portable: &PortableNodes) -> f32 {
    let layout = &ctx.node_graph.canvas.layout().nodes;
    // Those another owns are drawn inside it.
    let shown = || (portable.nodes.iter()).filter(|node| node.owner.is_none());
    let drawn: Option<Vec<Rect>> = shown()
        .map(|node| layout.get(&node.id).map(|drawn| drawn.rect))
        .collect();
    match drawn.and_then(|rects| rects.into_iter().reduce(|a, b| a.union(b))) {
        Some(bounds) => bounds.height(),
        None => {
            let positions: Vec<Pos2> = shown().map(|node| node.pos).collect();
            Rect::from_points(&positions).height() + UNDRAWN_NODE_HEIGHT
        }
    }
}

impl StaticRisk for Duplicate {
    const RISK: Risk = Risk::Undoable;
}
