use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Open the nodes menu. Its own command because opening it is its own user
/// action - what the picked node then does is `context`'s business, and is a
/// separate command the menu issues (`AddNode`, `AddNodeCompletingWire`,
/// `InsertNodeIntoWire`). Touches only view state, so it is not undoable,
/// which falls out of it producing no edits.
#[derive(Deserialize, JsonSchema)]
pub struct Open {
    /// What the picked node should do.
    pub context: NodesMenuContext,
    /// Graph space: where the picked node goes. `None` - a key or the
    /// palette has no position - puts it under the pointer if the pointer is
    /// over the canvas, and at the centre of the view otherwise.
    #[schemars(with = "Option<schema::Xy>")]
    pub at: Option<Pos2>,
}

/// To place a UiNode, wherever the pointer is: what a key binding issues.
impl Default for Open {
    fn default() -> Self {
        Self {
            context: NodesMenuContext::Place,
            at: None,
        }
    }
}

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = ctx
            .node_graph
            .shown_scene(ctx.document)
            .internal_context("opening the nodes menu with no scene, which availability refuses")?;
        *ctx.nodes_menu_request = Some(NodesMenuRequest {
            context: self.context,
            scene,
            at: self.at.unwrap_or_else(|| {
                let canvas = &ctx.node_graph.canvas;
                canvas
                    .hovered()
                    .pos
                    .unwrap_or_else(|| canvas.layout().viewport.center())
            }),
        });
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.node_graph.shown_scene(ctx.document) {
            Some(_) => Availability::Available,
            None => Availability::Unavailable {
                reason: "the project has no scene yet".to_owned(),
            },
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
