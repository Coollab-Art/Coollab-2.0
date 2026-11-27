use crate::command::commands::{Placing, require_placeable_in, require_scene};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use crate::placeable::PlaceAt;
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Place a node - from the library, or a scene of the project - unwired,
/// and select it.
#[derive(Deserialize, JsonSchema)]
pub struct AddNode {
    pub placing: Placing,
    /// The scene it goes in.
    pub scene: SceneId,
    /// Graph space, the node's top-left corner.
    #[schemars(with = "schema::Xy")]
    pub pos: Pos2,
}

impl Command for AddNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let place_at = PlaceAt::Free {
            scene: self.scene,
            top_left: self.pos,
        };
        let id = super::place_node(ctx, &self.placing, place_at)?;
        // What the user just made is what they want to set in the Inspector.
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_scene(ctx, self.scene)
            .and_then(|| require_placeable_in(&self.placing, ctx, self.scene))
    }

    fn display_name(&self) -> String {
        format!("Add node {}", self.placing.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddNode {
    const RISK: Risk = Risk::Undoable;
}
