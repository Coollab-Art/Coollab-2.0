use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::node_graph::{NodesMenuContext, NodesMenuRequest};
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Open the nodes menu. Its own command because opening it is its own user
/// action - what the picked node then does is `context`'s business, and is a
/// separate command the menu issues (`AddNode`, `AddNodeCompletingWire`,
/// `InsertNodeIntoWire`). Touches only view state, so it is not undoable,
/// which falls out of it producing no edits.
#[derive(Deserialize, JsonSchema)]
pub struct Open {
    /// What the picked node should do.
    pub context: NodesMenuContext,
    /// Graph space: where the picked node goes. `None` - the palette has no
    /// position - puts it at the centre of the view.
    #[schemars(with = "Option<schema::Xy>")]
    pub at: Option<Pos2>,
}

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        *ctx.nodes_menu_request = Some(NodesMenuRequest {
            context: self.context,
            at: self
                .at
                .unwrap_or_else(|| ctx.node_graph.canvas.layout().viewport.center()),
        });
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Add node...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for Open {
    const MUTATES: Mutates = Mutates::EditorState;
}
