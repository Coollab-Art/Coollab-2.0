use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::node_graph::NodesMenuRequest;
use crate::placeable::{PlaceAt, WireToFit};
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Open the nodes menu. Its own command because opening it is its own user
/// action - placing the picked node is a separate command the menu issues
/// (`graph.add_node`). Touches only view state, so it is not undoable,
/// which falls out of it producing no edits.
#[derive(Default, Deserialize, JsonSchema)]
pub struct Open {
    /// The wire the picked node is wired to; placed unwired without one.
    #[serde(default)]
    pub wire: Option<WireToFit>,
    /// Graph space: where the picked node goes - its top-left corner, its
    /// centre when it goes into a wire. `None` - a key or the palette has
    /// no position - puts it under the pointer if the pointer is over the
    /// canvas, and at the centre of the view otherwise.
    #[schemars(with = "Option<schema::Xy>")]
    #[serde(default)]
    pub at: Option<Pos2>,
}

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = ctx
            .node_graph
            .shown_scene(ctx.document)
            .internal_context("opening the nodes menu with no scene, which availability refuses")?;
        let at = self.at.unwrap_or_else(|| {
            let canvas = &ctx.node_graph.canvas;
            canvas
                .hovered()
                .pos
                .unwrap_or_else(|| canvas.layout().viewport.center())
        });
        *ctx.nodes_menu_request = Some(NodesMenuRequest::Canvas(PlaceAt::new(
            scene, at, self.wire,
        )));
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.node_graph.shown_scene(ctx.document) {
            Some(scene) if ctx.document.scene_graph(scene).is_some() => Availability::Available,
            Some(_) => Availability::unavailable(
                "the scene shown has no canvas: fill a cell of the Switcher with its \"+\"",
            ),
            None => Availability::unavailable("the project has no scene yet"),
        }
    }

    fn display_name(&self) -> String {
        "Add node...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Open {
    const RISK: Risk = Risk::NonDestructive;
}
