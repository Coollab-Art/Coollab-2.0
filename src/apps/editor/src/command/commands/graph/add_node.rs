use crate::command::commands::{missing_definition, placed_node, require_scene};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use compiler_frontend::scene_library::LibraryEntryId;
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Place a node from the library, unwired, and select it.
#[derive(Deserialize, JsonSchema)]
pub struct AddNode {
    pub definition: LibraryEntryId,
    /// The scene it goes in.
    pub scene: SceneId,
    /// Graph space, the node's top-left corner.
    #[schemars(with = "schema::Xy")]
    pub pos: Pos2,
}

impl Command for AddNode {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = ctx.node_ids.mint();
        let authored = placed_node(ctx, &self.definition)?;
        ctx.apply(Edit::AddNode {
            id,
            scene: self.scene,
            authored,
            pos: self.pos,
        })?;
        // What the user just made is what they want to see.
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let unavailable @ Availability::Unavailable { .. } = require_scene(ctx, self.scene) {
            return unavailable;
        }
        match ctx.library.find(&self.definition) {
            Some(_) => Availability::Available,
            None => missing_definition(&self.definition),
        }
    }

    fn display_name(&self) -> String {
        format!("Add node {}", self.definition.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddNode {
    const RISK: Risk = Risk::Undoable;
}
