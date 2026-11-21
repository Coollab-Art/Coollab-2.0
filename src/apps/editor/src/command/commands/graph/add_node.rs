use crate::command::commands::{Placing, placed_kind, require_scene};
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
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
        let id = ctx.node_ids.mint();
        let kind = placed_kind(ctx, &self.placing, self.scene)?;
        ctx.apply(Edit::AddNode {
            id,
            scene: self.scene,
            kind,
            pos: self.pos,
        })?;
        ctx.resolve_particle_conflicts(&BTreeSet::from([id]))?;
        // What the user just made is what they want to set in the Inspector.
        ctx.node_graph.select_only(id);
        Ok(CommandOutput::Node(id).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if let unavailable @ Availability::Unavailable { .. } = require_scene(ctx, self.scene) {
            return unavailable;
        }
        self.placing.require(ctx)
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
